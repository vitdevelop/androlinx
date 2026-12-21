//! Call audio on the Linux side: two processes, one playing the caller's
//! voice and one capturing the microphone, both raw 16 kHz mono PCM. They are
//! PipeWire's `pw-cat`, or PulseAudio's `pacat` where PipeWire is not running.

use std::process::Stdio;

use anyhow::{Context, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::mpsc,
    task::JoinHandle,
};

use crate::{
    daemon::Ev,
    proto::{AUDIO_CHUNK, AUDIO_RATE},
};

pub struct AudioIo {
    play_tx: mpsc::Sender<Vec<u8>>,
    task: JoinHandle<()>,
}

const EC_SOURCE: &str = "androlinx-ec-source";
const EC_SINK: &str = "androlinx-ec-sink";

/// Arguments of PipeWire's echo-cancel module with the WebRTC processor: it
/// removes the caller's voice coming back through the speakers, suppresses
/// background noise and evens out the microphone level.
const EC_MODULE: &str = "load-module libpipewire-module-echo-cancel { library.name = aec/libspa-aec-webrtc monitor.mode = false \
aec.args = { webrtc.gain_control = true webrtc.noise_suppression = true webrtc.high_pass_filter = true } \
capture.props = { node.name = androlinx-ec-capture node.passive = true } \
source.props = { node.name = androlinx-ec-source node.description = \"AndroLinx call microphone\" } \
sink.props = { node.name = androlinx-ec-sink node.description = \"AndroLinx call speaker\" } \
playback.props = { node.name = androlinx-ec-playback node.passive = true } }\n";

/// The sound server the call audio goes through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backend {
    PipeWire,
    Pulse,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Backend::PipeWire => "PipeWire (pw-cat)",
            Backend::Pulse => "PulseAudio (pacat)",
        }
    }
}

fn runs(program: &str) -> bool {
    std::process::Command::new(program).arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Whether a PulseAudio server answers and it is PulseAudio itself, not
/// PipeWire's PulseAudio service (`pactl info` names it).
fn real_pulseaudio() -> bool {
    let Ok(out) = std::process::Command::new("pactl").arg("info").env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output() else {
        return false;
    };
    let info = String::from_utf8_lossy(&out.stdout);
    out.status.success() && info.lines().any(|l| l.starts_with("Server Name:") && !l.contains("PipeWire"))
}

/// The sound server that drives the speakers: PulseAudio when it is the real
/// one (PipeWire may run beside it only for screen sharing, as on Ubuntu
/// 22.04), else PipeWire when it runs, else whatever is installed.
/// `ANDROLINX_AUDIO=pipewire|pulse` chooses.
pub fn backend() -> Option<Backend> {
    match std::env::var("ANDROLINX_AUDIO").ok().as_deref() {
        Some("pulse") => return runs("pacat").then_some(Backend::Pulse),
        Some("pipewire") => return runs("pw-cat").then_some(Backend::PipeWire),
        _ => {}
    }
    if runs("pacat") && real_pulseaudio() {
        return Some(Backend::Pulse);
    }
    // A socket file can be left behind by a stopped PipeWire: connect to it.
    let pipewire_running = std::env::var_os("XDG_RUNTIME_DIR")
        .is_some_and(|d| std::os::unix::net::UnixStream::connect(std::path::Path::new(&d).join("pipewire-0")).is_ok());
    if pipewire_running && runs("pw-cat") {
        Some(Backend::PipeWire)
    } else if runs("pacat") {
        Some(Backend::Pulse)
    } else if runs("pw-cat") {
        Some(Backend::PipeWire)
    } else {
        None
    }
}

fn pacat(mode: &str, name: &str, device: Option<&str>) -> Command {
    let mut c = Command::new("pacat");
    c.arg(mode)
        .args(["--raw", "--format=s16le", "--channels=1", "--latency-msec=20"])
        .arg(format!("--rate={AUDIO_RATE}"))
        .args(["--client-name=AndroLinx", "--stream-name=Phone call", "--property=media.role=phone"])
        .arg(format!("--property=application.id={name}"));
    if let Some(d) = device {
        c.arg(format!("--device={d}"));
    }
    c.kill_on_drop(true).stderr(Stdio::null());
    c
}

/// PulseAudio's echo cancelling module, unloaded when this is dropped.
struct PulseModule(String);

impl Drop for PulseModule {
    fn drop(&mut self) {
        let _ = std::process::Command::new("pactl").args(["unload-module", &self.0]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// Echo cancelling and noise suppression through PulseAudio (or PipeWire's
/// PulseAudio service). `None` when it is unavailable.
async fn pulse_voice_processing() -> Option<PulseModule> {
    if std::env::var_os("ANDROLINX_NO_EC").is_some() {
        return None;
    }
    // The module lives in the sound server: one left by a daemon that was
    // killed during a call would still be there, under the same names.
    if let Ok(list) = Command::new("pactl").args(["list", "modules", "short"]).stdin(Stdio::null()).output().await {
        for line in String::from_utf8_lossy(&list.stdout).lines() {
            if line.contains(&format!("source_name={EC_SOURCE}")) {
                if let Some(id) = line.split_whitespace().next() {
                    let _ = Command::new("pactl").args(["unload-module", id]).stdin(Stdio::null()).status().await;
                }
            }
        }
    }
    let out = Command::new("pactl")
        .args(["load-module", "module-echo-cancel", "aec_method=webrtc"])
        .arg(format!("source_name={EC_SOURCE}"))
        .arg(format!("sink_name={EC_SINK}"))
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || id.is_empty() {
        log::warn!("voice processing (echo cancelling, noise suppression) is not available; using the plain microphone");
        return None;
    }
    Some(PulseModule(id))
}

fn pw_cat(mode: &str, name: &str, target: Option<&str>) -> Command {
    let mut c = Command::new("pw-cat");
    c.arg(mode)
        .args(["--raw", "--format", "s16", "--channels", "1", "--latency", "20ms"])
        .args(["--rate", &AUDIO_RATE.to_string()])
        .args(["-P", &format!("{{ media.role = Communication node.name = {name} node.description = \"Phone call\" }}")]);
    if let Some(t) = target {
        c.args(["--target", t]);
    }
    c.arg("-").kill_on_drop(true).stderr(Stdio::null());
    c
}

/// Loads the voice processing module for as long as the returned process
/// lives. `None` when it is unavailable; the call then uses the plain devices.
async fn voice_processing() -> Option<Child> {
    if std::env::var_os("ANDROLINX_NO_EC").is_some() {
        return None;
    }
    // The module stays loaded while this pw-cli session is open.
    let mut cli = Command::new("pw-cli").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn().ok()?;
    cli.stdin.as_mut()?.write_all(EC_MODULE.as_bytes()).await.ok()?;
    for _ in 0..10 {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let nodes = Command::new("pw-cli").args(["ls", "Node"]).stdin(Stdio::null()).output().await.ok()?;
        let nodes = String::from_utf8_lossy(&nodes.stdout);
        if nodes.contains(EC_SOURCE) && nodes.contains(EC_SINK) {
            return Some(cli);
        }
    }
    log::warn!("voice processing (echo cancelling, noise suppression) is not available; using the plain microphone");
    None
}

impl AudioIo {
    pub fn start(hub: mpsc::Sender<Ev>) -> Result<Self> {
        // Fail early, in the caller, when no sound server's tools are there.
        let backend = backend().context("call audio needs PipeWire (pw-cat) or PulseAudio (pacat); neither is installed")?;
        log::info!("call audio through {}", backend.name());
        // Small queue: when playback stalls, old audio is dropped, not delayed.
        let (play_tx, mut play_rx) = mpsc::channel::<Vec<u8>>(16);
        let task = tokio::spawn(async move {
            // Kept alive (and so loaded) for as long as the call audio runs.
            let mut pw_ec = None;
            let mut pulse_ec = None;
            let (play, rec) = match backend {
                Backend::PipeWire => {
                    pw_ec = voice_processing().await;
                    let (sink, source) = if pw_ec.is_some() { (Some(EC_SINK), Some(EC_SOURCE)) } else { (None, None) };
                    (pw_cat("--playback", "androlinx-call-out", sink), pw_cat("--record", "androlinx-call-mic", source))
                }
                Backend::Pulse => {
                    pulse_ec = pulse_voice_processing().await;
                    let (sink, source) = if pulse_ec.is_some() { (Some(EC_SINK), Some(EC_SOURCE)) } else { (None, None) };
                    (pacat("--playback", "androlinx-call-out", sink), pacat("--record", "androlinx-call-mic", source))
                }
            };
            let (mut play, mut rec) = (play, rec);
            let play = play.stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
            let rec = rec.stdin(Stdio::null()).stdout(Stdio::piped()).spawn();
            let (Ok(mut play), Ok(mut rec)) = (play, rec) else {
                log::error!("call audio: cannot start {}", backend.name());
                return;
            };
            let mut stdin = play.stdin.take().expect("piped");
            let mut stdout = rec.stdout.take().expect("piped");
            let playback = async {
                while let Some(pcm) = play_rx.recv().await {
                    if stdin.write_all(&pcm).await.is_err() {
                        break;
                    }
                }
            };
            let capture = async {
                let mut buf = vec![0u8; AUDIO_CHUNK];
                while stdout.read_exact(&mut buf).await.is_ok() {
                    if hub.send(Ev::Mic(buf.clone())).await.is_err() {
                        break;
                    }
                }
            };
            // Dropping this task (see Drop) ends the processes and unloads the modules.
            tokio::join!(playback, capture);
            drop(pw_ec);
            drop(pulse_ec);
        });
        Ok(Self { play_tx, task })
    }

    pub fn play(&self, pcm: Vec<u8>) {
        let _ = self.play_tx.try_send(pcm);
    }
}

impl Drop for AudioIo {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Scales 16-bit samples, clipping instead of wrapping.
pub fn gain(pcm: &mut [u8], factor: f32) {
    if (factor - 1.0).abs() < 0.01 {
        return;
    }
    for s in pcm.as_chunks_mut::<2>().0 {
        let v = (i16::from_le_bytes([s[0], s[1]]) as f32 * factor).clamp(-32768.0, 32767.0) as i16;
        s.copy_from_slice(&v.to_le_bytes());
    }
}

/// In-band DTMF for one key: 160 ms of the two tones and 80 ms of silence, in
/// 20 ms chunks that take the place of microphone audio.
pub fn dtmf(key: char) -> Option<Vec<Vec<u8>>> {
    const ROWS: [f32; 4] = [697.0, 770.0, 852.0, 941.0];
    const COLS: [f32; 3] = [1209.0, 1336.0, 1477.0];
    let i = "123456789*0#".find(key)?;
    let (lo, hi) = (ROWS[i / 3], COLS[i % 3]);
    let samples = AUDIO_CHUNK / 2;
    let tone_len = 8 * samples;
    let mut pcm = Vec::with_capacity(12 * AUDIO_CHUNK);
    for n in 0..12 * samples {
        let v = if n < tone_len {
            let t = n as f32 / AUDIO_RATE as f32;
            // Short ramps at both ends avoid clicks.
            let edge = (n.min(tone_len - 1 - n) as f32 / 80.0).min(1.0);
            let tau = std::f32::consts::TAU;
            edge * 0.3 * ((tau * lo * t).sin() + (tau * hi * t).sin())
        } else {
            0.0
        };
        pcm.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
    }
    Some(pcm.chunks(AUDIO_CHUNK).map(<[u8]>::to_vec).collect())
}
