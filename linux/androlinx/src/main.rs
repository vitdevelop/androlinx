mod audio;
mod clipboard;
mod clipboard_x11;
mod daemon;
mod discovery;
mod helper;
mod ipc;
mod net;
mod proto;
mod questions;
mod tls;

use std::{path::PathBuf, process::ExitCode, sync::Arc};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::mpsc};

#[derive(Parser)]
#[command(version, about = "Clipboard and phone call sync between Linux and Android")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the background daemon.
    Daemon {
        #[arg(long, default_value_t = proto::DEFAULT_PORT)]
        port: u16,
        /// Name shown on other devices (default: hostname).
        #[arg(long)]
        name: Option<String>,
        /// Where the identity and paired devices are stored.
        #[arg(long)]
        data_dir: Option<PathBuf>,
        /// Do not open the popup for calls and pairing requests.
        #[arg(long)]
        no_ui: bool,
        #[arg(long)]
        no_clipboard: bool,
        #[arg(long)]
        no_mdns: bool,
    },
    /// Show devices, pairing requests and calls.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Print state changes as JSON lines.
    Watch,
    /// Connect to a device by address (host or host:port) and keep it.
    Connect { addr: String },
    /// Accept (or reject) a pairing request. DEVICE is a name or id prefix.
    Pair {
        device: String,
        #[arg(long)]
        reject: bool,
    },
    /// Unpair a device.
    Forget { device: String },
    /// Place a call through the phone.
    Dial {
        number: String,
        /// Leave the audio on the phone.
        #[arg(long)]
        no_audio: bool,
    },
    /// Answer the ringing call and talk from this computer.
    Answer {
        #[arg(long)]
        no_audio: bool,
    },
    /// Decline the ringing call.
    Reject,
    /// End the current call.
    Hangup,
    /// Put the current call on hold.
    Hold,
    /// Take the held call back (with two calls: swap them).
    Resume,
    /// Join the current call and the held one into a conference.
    Merge,
    /// Move call audio to this computer (on) or back to the phone (off).
    Audio { state: OnOff },
    /// Mute or unmute this computer's microphone during a call.
    Mute { state: OnOff },
    /// Loudness of the caller's voice on this computer, in percent (100 = as received).
    Volume { percent: u32 },
    /// Send key tones into the current call (menus like "press 1").
    Dtmf { digits: String },
    /// List the phone's contacts, optionally only those matching a text.
    Contacts { filter: Option<String> },
    /// Show the phone's recent calls.
    Log,
    /// Text messages through the phone: the conversations; with a number,
    /// that conversation; with a number and a text, send it.
    Sms {
        /// Phone number or contact name of the other side.
        to: Option<String>,
        /// The message to send.
        text: Vec<String>,
    },
    /// Start the helper on a phone attached over adb (needed after each phone reboot).
    Helper {
        /// adb serial; all attached devices by default.
        serial: Option<String>,
        /// Restart it even if it is already running.
        #[arg(long)]
        restart: bool,
    },
    /// Send text to all devices as if it had been copied here.
    Clip { text: String },
    /// Put the call popup away until the call ends (hide), or bring it back (show).
    Popup { state: ShowHide },
    /// Check that call audio can play and record here (plays silence for a few seconds).
    SoundCheck {
        #[arg(long, default_value_t = 3)]
        seconds: u64,
    },
    /// What was copied here and on the paired devices, newest first.
    History {
        /// Copy this entry again (its number in the list), here and on the paired devices.
        #[arg(long, value_name = "NUMBER")]
        r#use: Option<usize>,
        /// Forget everything.
        #[arg(long)]
        clear: bool,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ShowHide {
    Show,
    Hide,
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).format_timestamp_secs().init();
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("androlinx: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let call = |action: &str, number: Option<String>, audio: bool| simple(json!({"cmd": "call", "action": action, "number": number, "audio": audio}));
    match cli.cmd {
        Cmd::Daemon { port, name, data_dir, no_ui, no_clipboard, no_mdns } => {
            let name = name.unwrap_or_else(|| gethostname::gethostname().to_string_lossy().into_owned());
            let dir = match data_dir {
                Some(d) => d,
                None => data_home()?.join("androlinx"),
            };
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            let opts = daemon::Options { name, port, dir, ui: !no_ui, clipboard: !no_clipboard };
            tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(run_daemon(opts, !no_mdns))
        }
        Cmd::Status { json } => {
            let st = ipc::request(json!({"cmd": "status"}))?;
            if json {
                println!("{st}");
            } else {
                print_status(&st);
            }
            Ok(())
        }
        Cmd::Watch => ipc::watch(),
        Cmd::Connect { addr } => simple(json!({"cmd": "connect", "addr": addr})),
        Cmd::Pair { device, reject } => simple(json!({"cmd": "pair", "id": device, "accept": !reject})),
        Cmd::Forget { device } => simple(json!({"cmd": "forget", "id": device})),
        Cmd::Dial { number, no_audio } => call("dial", Some(number), !no_audio),
        Cmd::Answer { no_audio } => call("answer", None, !no_audio),
        Cmd::Reject => call("reject", None, false),
        Cmd::Hangup => call("hangup", None, false),
        Cmd::Hold => call("hold", None, false),
        Cmd::Resume => call("unhold", None, false),
        Cmd::Merge => call("merge", None, false),
        Cmd::Audio { state } => simple(json!({"cmd": "audio", "on": matches!(state, OnOff::On)})),
        Cmd::Popup { state } => simple(json!({"cmd": if matches!(state, ShowHide::Hide) { "popup_hide" } else { "popup_show" }})),
        Cmd::Mute { state } => simple(json!({"cmd": "mute", "on": matches!(state, OnOff::On)})),
        Cmd::Volume { percent } => simple(json!({"cmd": "volume", "value": percent as f64 / 100.0})),
        Cmd::Dtmf { digits } => simple(json!({"cmd": "dtmf", "digits": digits})),
        Cmd::Contacts { filter } => {
            quiet_pipe();
            let needle = filter.unwrap_or_default().to_lowercase();
            for c in listing("contacts")? {
                let name = c["name"].as_str().unwrap_or("");
                for n in c["numbers"].as_array().into_iter().flatten() {
                    let number = n["n"].as_str().unwrap_or("");
                    if name.to_lowercase().contains(&needle) || number.contains(&needle) {
                        println!("{name:<30} {number:<18} {}", n["type"].as_str().unwrap_or(""));
                    }
                }
            }
            Ok(())
        }
        Cmd::Log => {
            quiet_pipe();
            for c in listing("call_log")? {
                let who = c["name"].as_str().filter(|n| !n.is_empty()).or(c["number"].as_str()).unwrap_or("");
                let when = when(c["time"].as_i64().unwrap_or(0));
                println!("{when}  {:<9} {who:<30} {}s", c["type"].as_str().unwrap_or(""), c["duration"].as_i64().unwrap_or(0));
            }
            Ok(())
        }
        Cmd::Helper { serial, restart } => helper::run(serial, restart),
        Cmd::SoundCheck { seconds } => tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(sound_check(seconds)),
        Cmd::Sms { to: None, .. } => {
            quiet_pipe();
            let list = listing("sms_threads")?;
            if list.is_empty() {
                println!("No text messages on the phone.");
            }
            for t in list {
                let who = t["name"].as_str().filter(|n| !n.is_empty()).or(t["address"].as_str()).unwrap_or("");
                let mark = if t["unread"].as_u64().unwrap_or(0) > 0 { "*" } else { " " };
                let dir = if t["out"] == true { "> " } else { "" };
                println!("{mark} {}  {:<22} {dir}{}", when(t["time"].as_i64().unwrap_or(0)), clip(who, 22), clip(&one_line(t["text"].as_str().unwrap_or("")), 60));
            }
            Ok(())
        }
        Cmd::Sms { to: Some(to), text } => {
            quiet_pipe();
            // The other side by number, or by the name of a conversation or contact.
            let threads = listing("sms_threads")?;
            let tail = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
            let wanted = tail(&to);
            let hit = threads.iter().find(|t| {
                let a = t["address"].as_str().unwrap_or("");
                a == to || t["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&to)) || (wanted.len() >= 6 && tail(a).ends_with(&wanted))
            });
            if text.is_empty() {
                let Some(t) = hit else { bail!("no conversation with {to}") };
                let r = ipc::request(json!({"cmd": "sms_thread", "arg": t["thread"]}))?;
                if r["ok"] != true {
                    bail!("{}", r["error"].as_str().unwrap_or("request failed"));
                }
                for m in r["list"].as_array().into_iter().flatten() {
                    let who = if m["out"] == true { "me" } else { "them" };
                    let failed = if m["failed"] == true { " (not sent)" } else { "" };
                    println!("{}  {who:<4} {}{failed}", when(m["time"].as_i64().unwrap_or(0)), m["text"].as_str().unwrap_or(""));
                }
                return Ok(());
            }
            let number = match hit {
                Some(t) => t["address"].as_str().unwrap_or(&to).to_string(),
                None if to.chars().any(|c| c.is_ascii_digit()) => to.clone(),
                None => bail!("no conversation with {to}; give a phone number"),
            };
            simple(json!({"cmd": "sms_send", "to": number, "text": text.join(" ")}))?;
            println!("Sent to {number}.");
            Ok(())
        }
        Cmd::Clip { text } => simple(json!({"cmd": "clip", "text": text})),
        Cmd::History { clear: true, .. } => simple(json!({"cmd": "history_clear"})),
        Cmd::History { r#use, .. } => {
            quiet_pipe();
            let list = listing("history")?;
            if let Some(n) = r#use {
                let Some(c) = n.checked_sub(1).and_then(|i| list.get(i)) else { bail!("no entry {n}") };
                return simple(json!({"cmd": "history_use", "id": c["id"]}));
            }
            if list.is_empty() {
                println!("Nothing copied yet.");
            }
            for (i, c) in list.iter().enumerate() {
                let text = c["text"].as_str().unwrap_or("");
                let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let short: String = line.chars().take(70).collect();
                let more = if line.chars().count() > 70 { "…" } else { "" };
                let from = c["from"].as_str().filter(|f| !f.is_empty()).unwrap_or("this computer");
                println!("{:>2}  {:<16} {short}{more}", i + 1, from.chars().take(16).collect::<String>());
            }
            Ok(())
        }
    }
}

fn data_home() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        return Ok(d.into());
    }
    let home = std::env::var_os("HOME").context("HOME is not set")?;
    Ok(PathBuf::from(home).join(".local/share"))
}

/// A time in milliseconds since 1970 as local `YYYY-MM-DD HH:MM`.
fn when(ms: i64) -> String {
    let secs = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// At most `n` characters, with a mark when something was cut.
fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}

fn simple(cmd: Value) -> Result<()> {
    let r = ipc::request(cmd)?;
    if r["ok"] != true {
        bail!("{}", r["error"].as_str().unwrap_or("request failed"));
    }
    Ok(())
}

fn print_status(st: &Value) {
    let short = |v: &Value| v.as_str().unwrap_or("").chars().take(8).collect::<String>();
    let list = |k: &str| st[k].as_array().cloned().unwrap_or_default();
    println!("This device: {} ({}), port {}", st["me"]["name"].as_str().unwrap_or("?"), short(&st["me"]["id"]), st["me"]["port"]);
    if st["clipboard_sync"] == false {
        println!("Clipboard sync: unavailable ({})", st["clipboard_problem"].as_str().unwrap_or("switched off"));
    }
    println!("\nPaired devices:");
    for p in list("peers") {
        let state = if p["connected"] == true { "connected" } else { "offline" };
        println!("  {:<24} {}  {:<9} {}", p["name"].as_str().unwrap_or("?"), short(&p["id"]), state, p["addr"].as_str().unwrap_or(""));
    }
    for p in list("pairing") {
        let hint = if p["accepted"] == true { "waiting for the other device" } else { "run `androlinx pair` to accept" };
        println!("\nPairing request: {} ({}) code {} — {hint}", p["name"].as_str().unwrap_or("?"), short(&p["id"]), p["code"].as_str().unwrap_or("?"));
    }
    let found = list("discovered");
    if !found.is_empty() {
        println!("\nOn this network (not paired):");
        for p in found {
            println!("  {:<24} {}  {}", p["name"].as_str().unwrap_or("?"), short(&p["id"]), p["addr"].as_str().unwrap_or(""));
        }
    }
    for c in list("calls") {
        let who = [&c["name"], &c["number"]].iter().filter_map(|v| v.as_str()).find(|s| !s.is_empty()).unwrap_or("unknown number");
        println!("\nCall on {}: {who} — {}", c["peer_name"].as_str().unwrap_or("?"), c["state"].as_str().unwrap_or("?"));
    }
    if let Some(a) = st["audio"].as_object() {
        let state = if a["on"] == true && a["listen_only"] == true {
            "on this computer, listen only (speak into the phone)".to_string()
        } else if a["on"] == true {
            "on this computer".to_string()
        } else { format!("not here ({})", a["reason"].as_str().unwrap_or("waiting for the phone")) };
        println!("Call audio: {state}{}", if a["muted"] == true { ", microphone muted" } else { "" });
    }
}

async fn run_daemon(opts: daemon::Options, mdns: bool) -> Result<()> {
    let me = Arc::new(tls::Identity::load_or_create(&opts.dir)?);
    let id_hex = hex::encode(me.id);
    let listener = TcpListener::bind(("0.0.0.0", opts.port)).await.with_context(|| format!("listening on port {}", opts.port))?;
    log::info!("androlinx {} \"{}\" listening on port {}", &id_hex[..8], opts.name, opts.port);

    let (tx, rx) = mpsc::channel(1024);
    let _mdns = if mdns {
        match discovery::start(&id_hex, &opts.name, opts.port, tx.clone()) {
            Ok(d) => Some(d),
            Err(e) => {
                log::warn!("mDNS discovery disabled: {e:#}");
                None
            }
        }
    } else {
        None
    };

    let hub = daemon::Hub::new(me.clone(), opts, tx.clone());
    // On Ctrl-C or SIGTERM: hand the call audio back to the phone and unload
    // the voice processing before the connections close. This runs while the
    // other branches below (the hub among them) still run.
    let stop_tx = tx.clone();
    let stopping = async move {
        let r = stop_signal().await;
        let (done, finished) = tokio::sync::oneshot::channel();
        if stop_tx.send(daemon::Ev::Shutdown(done)).await.is_ok() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(1), finished).await;
        }
        // Lets the connections write that message.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        r
    };
    tokio::select! {
        _ = hub.run(rx) => Ok(()),
        r = net::listen(listener, me, tx.clone()) => r,
        r = ipc::serve(tx.clone()) => r,
        r = daemon::ticker(tx.clone()) => r,
        r = stopping => r,
    }
}

/// Ctrl-C, or SIGTERM from `systemctl --user stop` and session logout.
async fn stop_signal() -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    tokio::select! {
        r = tokio::signal::ctrl_c() => r?,
        _ = term.recv() => {}
    }
    Ok(())
}

/// Asks the daemon for a list kept on the phone.
fn listing(what: &str) -> Result<Vec<serde_json::Value>> {
    let r = ipc::request(json!({"cmd": what}))?;
    if r["ok"] != true {
        anyhow::bail!("{}", r["error"].as_str().unwrap_or("request failed"));
    }
    Ok(r["list"].as_array().cloned().unwrap_or_default())
}

/// Lets a listing piped into `head` end quietly instead of panicking.
fn quiet_pipe() {
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
}

/// Opens the call audio the way a call does, plays silence and counts what
/// the microphone delivers. Nothing recorded is kept.
async fn sound_check(seconds: u64) -> Result<()> {
    let backend = audio::backend().context("neither PipeWire (pw-cat) nor PulseAudio (pacat) is installed")?;
    println!("Sound server: {}", backend.name());
    let (tx, mut rx) = mpsc::channel::<daemon::Ev>(64);
    let io = audio::AudioIo::start(tx)?;
    let chunk = vec![0u8; proto::AUDIO_CHUNK];
    let frame = std::time::Duration::from_millis((proto::AUDIO_CHUNK as u64 * 1000) / (proto::AUDIO_RATE as u64 * 2));
    let end = tokio::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let mut tick = tokio::time::interval(frame);
    let (mut played, mut recorded) = (0u64, 0u64);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if tokio::time::Instant::now() >= end { break; }
                io.play(chunk.clone());
                played += 1;
            }
            Some(ev) = rx.recv() => if let daemon::Ev::Mic(pcm) = ev { recorded += pcm.len() as u64 },
        }
    }
    drop(io);
    let expected = seconds * proto::AUDIO_RATE as u64 * 2;
    println!("Played: {played} chunks of silence");
    println!("Recorded: {recorded} bytes ({}% of {seconds} s)", recorded * 100 / expected.max(1));
    if recorded == 0 {
        bail!("nothing was recorded: no microphone, or the sound server refused the stream");
    }
    println!("Call audio works here.");
    Ok(())
}
