//! The hub: a single task that owns all daemon state and reacts to events from
//! connections, the clipboard, the IPC socket and the audio processes.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    path::PathBuf,
    process::{Child, Command},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot, Notify};

use crate::{
    audio::AudioIo,
    clipboard::Clipboard,
    net,
    proto::{pairing_code, Call, Frame, Msg, MAX_CLIP, PROTO_VERSION},
    tls::Identity,
};

pub enum Dial {
    Go,
    Wait,
    Stop,
}

pub enum Ev {
    Up { conn: u64, peer: [u8; 32], addr: String, dialed: bool, tx: mpsc::Sender<Frame>, kill: Arc<Notify> },
    Frame { conn: u64, frame: Frame },
    Down { conn: u64 },
    ClipLocal(String),
    Ipc { cmd: Value, reply: oneshot::Sender<Value> },
    /// `ui` marks a subscriber that shows calls and pairing requests itself.
    Subscribe { tx: mpsc::UnboundedSender<String>, ui: bool },
    Discovered { id: String, name: String, addr: String },
    Mic(Vec<u8>),
    ShouldDial { addr: String, reply: oneshot::Sender<Dial> },
    Tick,
    /// The daemon is stopping: hand the call audio back to the phone first.
    Shutdown(oneshot::Sender<()>),
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct TrustedPeer {
    name: String,
    #[serde(default)]
    kind: String,
    /// Last address this peer was reached at or discovered on.
    #[serde(default)]
    addr: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    #[serde(default)]
    trusted: BTreeMap<String, TrustedPeer>,
    /// Addresses added by hand (`androlinx connect`).
    #[serde(default)]
    addresses: Vec<String>,
    /// Loudness of the caller's voice here; 1.0 is as received.
    #[serde(default)]
    volume: Option<f32>,
}

struct Conn {
    peer: String,
    peer_raw: [u8; 32],
    addr: String,
    dialed: bool,
    tx: mpsc::Sender<Frame>,
    kill: Arc<Notify>,
    name: String,
    kind: String,
    caps: Vec<String>,
    got_hello: bool,
    local_accept: bool,
    remote_accept: bool,
    ready: bool,
    last_rx: Instant,
    /// When the connection was set up.
    since: Instant,
}

/// How often the daemon looks after its connections.
const TICK: Duration = Duration::from_secs(2);

/// Connections set up this close together are two devices dialing each other.
const DIAL_RACE: Duration = Duration::from_secs(10);

/// How long the call audio waits for a phone that lost its connection.
const AUDIO_GRACE: Duration = Duration::from_secs(20);

struct AudioSession {
    peer: String,
    io: Option<AudioIo>,
    reason: Option<String>,
    /// Audio frames received from and sent to the phone, for diagnostics.
    rx_frames: u64,
    tx_frames: u64,
    /// The phone only sends the caller's voice; our microphone is not used.
    listen_only: bool,
}

pub struct Options {
    pub name: String,
    pub port: u16,
    pub dir: PathBuf,
    pub ui: bool,
    pub clipboard: bool,
}

/// How many copied texts are remembered.
const HISTORY: usize = 50;

struct Clip {
    id: u64,
    time: u64,
    from: String,
    text: String,
}

pub struct Hub {
    me: Arc<Identity>,
    my_id: String,
    opts: Options,
    store: Store,
    conns: HashMap<u64, Conn>,
    by_peer: HashMap<String, u64>,
    /// Which peer answered at each dialed address.
    addr_peer: HashMap<String, String>,
    dialing: HashSet<String>,
    discovered: BTreeMap<String, (String, String)>,
    calls: BTreeMap<String, (Vec<Call>, String, bool)>,
    clip: Option<Clipboard>,
    last_clip: Option<[u8; 32]>,
    /// What was copied here and on the paired devices, newest first. Kept in
    /// memory only: it is gone when the daemon stops.
    history: std::collections::VecDeque<Clip>,
    /// Text messages that arrived on a phone and were not dismissed here.
    inbox: Vec<Value>,
    next_clip: u64,
    subs: Vec<mpsc::UnboundedSender<String>>,
    audio: Option<AudioSession>,
    /// The phone carrying our call audio lost its connection at this moment
    /// (often a switch between Wi-Fi access points): the call and its audio
    /// are kept for [`AUDIO_GRACE`], since the phone usually comes back.
    audio_lost: Option<(String, Instant)>,
    ticks: u64,
    /// Calls whose popup the user put away, by "peer/id". `true`: put away
    /// while it rang ("Ignore"), which only covers the ringing; `false`: put
    /// away during the call ("Hide"), until it ends or the tray brings it back.
    hidden: HashMap<String, bool>,
    /// Calls seen at the last update, by "peer/id": a call not among them is new.
    seen_calls: HashSet<String>,
    muted: bool,
    /// Phones whose current call was answered, dialed or taken over from here.
    /// Calls handled on the phone itself are not worth a popup.
    engaged: HashSet<String>,
    ui: Option<Child>,
    needs_ui: bool,
    /// Subscribers that are windows showing calls; while one is open the
    /// popup is not started.
    ui_subs: Vec<mpsc::UnboundedSender<String>>,
    /// Requests waiting for a phone's answer: what, phone, reply, asked at.
    pending: Vec<(String, String, oneshot::Sender<Value>, Instant)>,
    /// Tone chunks to send in place of microphone audio.
    dtmf: VecDeque<Vec<u8>>,
    /// When a call (phone, call id) was first seen connected, in Unix ms.
    since: HashMap<(String, String), u64>,
    tx: mpsc::Sender<Ev>,
}

fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

impl Hub {
    pub fn new(me: Arc<Identity>, opts: Options, tx: mpsc::Sender<Ev>) -> Self {
        let store = fs::read(opts.dir.join("peers.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let clip = if opts.clipboard {
            let tx2 = tx.clone();
            match Clipboard::spawn(move |text| {
                let _ = tx2.blocking_send(Ev::ClipLocal(text));
            }) {
                Ok(c) => Some(c),
                Err(e) => {
                    log::warn!("clipboard sync disabled: {e:#}");
                    None
                }
            }
        } else {
            None
        };
        Self {
            my_id: hex::encode(me.id),
            me,
            opts,
            store,
            conns: HashMap::new(),
            by_peer: HashMap::new(),
            addr_peer: HashMap::new(),
            dialing: HashSet::new(),
            discovered: BTreeMap::new(),
            calls: BTreeMap::new(),
            clip,
            last_clip: None,
            history: Default::default(),
            inbox: Vec::new(),
            next_clip: 1,
            subs: Vec::new(),
            audio: None,
            audio_lost: None,
            ticks: 0,
            hidden: HashMap::new(),
            seen_calls: HashSet::new(),
            muted: false,
            engaged: HashSet::new(),
            ui: None,
            needs_ui: false,
            ui_subs: Vec::new(),
            pending: Vec::new(),
            dtmf: VecDeque::new(),
            since: HashMap::new(),
            tx,
        }
    }

    pub async fn run(mut self, mut rx: mpsc::Receiver<Ev>) {
        let addrs: Vec<String> =
            self.store.addresses.iter().cloned().chain(self.store.trusted.values().filter_map(|p| p.addr.clone())).collect();
        for a in addrs {
            self.ensure_dial(&a);
        }
        while let Some(ev) = rx.recv().await {
            let quiet = matches!(ev, Ev::Mic(_) | Ev::Frame { frame: Frame::Audio(_), .. } | Ev::ShouldDial { .. });
            let changed = self.handle(ev);
            if changed && !quiet {
                self.publish();
            }
        }
    }

    fn save(&self) {
        let path = self.opts.dir.join("peers.json");
        if let Ok(b) = serde_json::to_vec_pretty(&self.store) {
            if let Err(e) = fs::write(&path, b) {
                log::warn!("cannot write {}: {e}", path.display());
            }
        }
    }

    fn ensure_dial(&mut self, addr: &str) {
        if self.dialing.insert(addr.to_string()) {
            tokio::spawn(net::dial_loop(addr.to_string(), self.me.clone(), self.tx.clone()));
        }
    }

    /// After a pairing was declined (by either side) the address is no longer
    /// dialed; otherwise the request would pop up again every few seconds.
    fn stop_dialing(&mut self, conn: u64) {
        let Some(c) = self.conns.get(&conn) else { return };
        if c.dialed {
            let addr = c.addr.clone();
            self.store.addresses.retain(|a| *a != addr);
        }
    }

    fn wanted_addr(&self, addr: &str) -> bool {
        self.store.addresses.iter().any(|a| a == addr) || self.store.trusted.values().any(|p| p.addr.as_deref() == Some(addr))
    }

    fn send(&mut self, conn: u64, msg: Msg) {
        if let Some(c) = self.conns.get(&conn) {
            if c.tx.try_send(Frame::Json(msg)).is_err() {
                log::warn!("peer {} is not reading, dropping connection", short(&c.peer));
                c.kill.notify_one();
            }
        }
    }

    fn send_peer(&mut self, peer: &str, msg: Msg) -> bool {
        match self.by_peer.get(peer).copied() {
            Some(conn) if self.conns.get(&conn).is_some_and(|c| c.ready) => {
                self.send(conn, msg);
                true
            }
            _ => false,
        }
    }

    /// Returns whether subscribers should get a new snapshot.
    fn handle(&mut self, ev: Ev) -> bool {
        match ev {
            Ev::Up { conn, peer, addr, dialed, tx, kill } => self.on_up(conn, peer, addr, dialed, tx, kill),
            Ev::Frame { conn, frame } => self.on_frame(conn, frame),
            Ev::Down { conn } => self.on_down(conn),
            Ev::ClipLocal(text) => {
                let before = self.next_clip;
                self.on_local_clip(text);
                self.next_clip != before
            }
            Ev::Ipc { cmd, reply } if matches!(cmd["cmd"].as_str(), Some("contacts" | "call_log" | "sms_threads" | "sms_thread" | "sms_send")) => {
                let what = cmd["cmd"].as_str().unwrap_or_default().to_string();
                let fail = |m: &str| json!({"ok": false, "error": m});
                let text = |k: &str| cmd[k].as_str().unwrap_or_default().to_string();
                let sms = what.starts_with("sms_");
                let phone = if sms {
                    self.conns.values().find(|c| c.ready && c.caps.iter().any(|x| x == "sms")).map(|c| c.peer.clone())
                } else {
                    self.provider_for("query", cmd["peer"].as_str())
                };
                let msg = match what.as_str() {
                    "sms_send" => Msg::SmsSend { to: text("to"), text: text("text") },
                    "sms_thread" => Msg::Query { what: what.clone(), arg: Some(text("arg")) },
                    _ => Msg::Query { what: what.clone(), arg: None },
                };
                match phone {
                    Some(peer) if self.send_peer(&peer, msg) => {
                        self.pending.push((what, peer, reply, Instant::now()));
                    }
                    _ => {
                        let _ = reply.send(fail(if sms { "no connected phone shares its text messages" } else { "no phone is connected" }));
                    }
                }
                false
            }
            Ev::Ipc { cmd, reply } => {
                let (out, changed) = self.on_ipc(cmd);
                let _ = reply.send(out);
                changed
            }
            Ev::Subscribe { tx, ui } => {
                let _ = tx.send(self.snapshot().to_string());
                if ui {
                    self.ui_subs.push(tx.clone());
                }
                self.subs.push(tx);
                false
            }
            Ev::Discovered { id, name, addr } => {
                if let Some(p) = self.store.trusted.get_mut(&id) {
                    if p.addr.as_deref() != Some(&addr) {
                        p.addr = Some(addr.clone());
                        self.save();
                    }
                    self.ensure_dial(&addr);
                }
                self.discovered.insert(id, (name, addr)).is_none()
            }
            Ev::Mic(pcm) => {
                // A key tone goes out even while muted.
                let tone = self.dtmf.pop_front();
                let pcm = tone.clone().unwrap_or(pcm);
                if !self.muted || tone.is_some() {
                    if let Some(a) = self.audio.as_mut().filter(|a| a.io.is_some() && !a.listen_only) {
                        if let Some(c) = self.by_peer.get(&a.peer).and_then(|conn| self.conns.get(conn)) {
                            if c.tx.try_send(Frame::Audio(pcm)).is_ok() {
                                a.tx_frames += 1;
                            }
                        }
                    }
                }
                false
            }
            Ev::ShouldDial { addr, reply } => {
                let d = if !self.wanted_addr(&addr) {
                    self.dialing.remove(&addr);
                    Dial::Stop
                } else if self.addr_peer.get(&addr).is_some_and(|p| self.by_peer.contains_key(p)) {
                    Dial::Wait
                } else {
                    Dial::Go
                };
                let _ = reply.send(d);
                false
            }
            Ev::Tick => {
                self.ticks += 1;
                // The phone carrying the call audio is pinged more often, so
                // it notices a dead connection within seconds as well.
                let audio_peer = self.audio.as_ref().filter(|a| a.io.is_some()).map(|a| a.peer.clone());
                let all = self.ticks.is_multiple_of(4);
                for c in self.conns.values() {
                    if all || audio_peer.as_ref() == Some(&c.peer) {
                        let _ = c.tx.try_send(Frame::Json(Msg::Ping));
                    }
                }
                // During a call the phone sends audio all the time: a few
                // seconds without anything means the connection is dead (the
                // phone moved to another access point), long before the read
                // timeout would tell. Closing it lets the phone's new
                // connection take over the call audio.
                if let Some(a) = self.audio.as_ref().filter(|a| a.io.is_some()) {
                    if let Some(c) = self.by_peer.get(&a.peer).and_then(|conn| self.conns.get(conn)) {
                        if c.ready && c.last_rx.elapsed() > Duration::from_secs(5) {
                            log::warn!("nothing from phone {} for 5 s during the call; closing the connection", short(&c.peer));
                            c.kill.notify_one();
                        }
                    }
                }
                let mut changed = false;
                if let Some((peer, _)) = self.audio_lost.take_if(|(_, t)| t.elapsed() > AUDIO_GRACE) {
                    // Only while that phone is still away and its session is
                    // still the one here (a newer one is not this wait's business).
                    if !self.by_peer.contains_key(&peer) && self.audio.as_ref().is_some_and(|a| a.peer == peer) {
                        log::info!("phone {} did not come back; the call audio is no longer here", short(&peer));
                        self.audio = None;
                        self.calls.remove(&peer);
                        self.engaged.remove(&peer);
                        changed = true;
                    }
                }
                if let Some(ui) = &mut self.ui {
                    if !matches!(ui.try_wait(), Ok(None)) {
                        self.ui = None;
                    }
                }
                // A phone that never answers must not leave a client waiting.
                let (late, waiting): (Vec<_>, Vec<_>) =
                    std::mem::take(&mut self.pending).into_iter().partition(|p| p.3.elapsed() > Duration::from_secs(if p.0 == "sms_send" { 70 } else { 10 }));
                self.pending = waiting;
                for (_, _, reply, _) in late {
                    let _ = reply.send(json!({"ok": false, "error": "the phone did not answer"}));
                }
                // The window that was showing a call may have been closed.
                self.maybe_spawn_ui();
                changed
            }
            Ev::Shutdown(done) => {
                if let Some(a) = self.audio.take() {
                    log::info!("stopping: the call audio goes back to the phone");
                    self.send_peer(&a.peer, Msg::Audio { on: false, resume: false });
                }
                let _ = done.send(());
                false
            }
        }
    }

    fn on_up(&mut self, conn: u64, peer_raw: [u8; 32], addr: String, dialed: bool, tx: mpsc::Sender<Frame>, kill: Arc<Notify>) -> bool {
        let peer = hex::encode(peer_raw);
        if peer == self.my_id {
            kill.notify_one();
            return false;
        }
        if dialed {
            self.addr_peer.insert(addr.clone(), peer.clone());
        }
        // Two devices may dial each other at once. Keep the connection dialed
        // by the device with the smaller id, unless the old one is not that.
        // That race only happens between connections a few seconds apart: a
        // device connecting again later has lost the old connection (it moved
        // to another Wi-Fi access point), which may still look open here, so
        // the new one wins.
        let preferred_dialer_is_me = self.my_id < peer;
        if let Some(old) = self.by_peer.get(&peer).copied() {
            let old_preferred = self.conns.get(&old).is_some_and(|c| c.dialed == preferred_dialer_is_me && c.since.elapsed() < DIAL_RACE);
            let new_preferred = dialed == preferred_dialer_is_me;
            if old_preferred && !new_preferred {
                kill.notify_one();
                return false;
            }
            if let Some(c) = self.conns.remove(&old) {
                c.kill.notify_one();
            }
        }
        let trusted = self.store.trusted.contains_key(&peer);
        if !trusted && self.conns.values().filter(|c| !c.ready).count() >= 4 {
            log::warn!("too many unpaired connections, refusing {addr}");
            kill.notify_one();
            return false;
        }
        log::info!("connected: {} at {addr}{}", short(&peer), if trusted { "" } else { " (not paired)" });
        self.by_peer.insert(peer.clone(), conn);
        self.conns.insert(
            conn,
            Conn {
                peer,
                peer_raw,
                addr,
                dialed,
                tx,
                kill,
                name: String::new(),
                kind: String::new(),
                caps: Vec::new(),
                got_hello: false,
                local_accept: trusted,
                remote_accept: false,
                ready: false,
                last_rx: Instant::now(),
                since: Instant::now(),
            },
        );
        let hello = Msg::Hello {
            v: PROTO_VERSION,
            name: self.opts.name.clone(),
            kind: "linux".into(),
            caps: vec!["clipboard".into(), "telephony_client".into(), "audio".into(), "sms_client".into()],
            trusted,
        };
        self.send(conn, hello);
        true
    }

    fn on_down(&mut self, conn: u64) -> bool {
        let Some(c) = self.conns.remove(&conn) else { return false };
        c.kill.notify_one();
        if self.by_peer.get(&c.peer) == Some(&conn) {
            self.by_peer.remove(&c.peer);
            if self.audio.as_ref().is_some_and(|a| a.peer == c.peer && a.io.is_some()) {
                // Talking here: keep the call, the audio devices and the
                // session; the phone keeps the call's audio for us as well.
                log::info!("phone {} lost its connection during the call; waiting for it", short(&c.peer));
                self.audio_lost = Some((c.peer.clone(), Instant::now()));
            } else {
                self.calls.remove(&c.peer);
                self.engaged.remove(&c.peer);
                if self.audio.as_ref().is_some_and(|a| a.peer == c.peer) {
                    self.audio = None;
                }
            }
            // Dropping the reply channels makes the waiting clients fail.
            self.pending.retain(|p| p.1 != c.peer);
        }
        log::info!("disconnected: {}", short(&c.peer));
        true
    }

    /// Closes a connection on purpose (unpairing): the call audio it
    /// carried goes back to the phone at once, without waiting for it.
    fn drop_conn(&mut self, conn: u64) {
        if let Some(c) = self.conns.get(&conn) {
            if self.audio.as_ref().is_some_and(|a| a.peer == c.peer) {
                let _ = c.tx.try_send(Frame::Json(Msg::Audio { on: false, resume: false }));
                self.audio = None;
                self.audio_lost = None;
            }
            c.kill.notify_one();
        }
        self.on_down(conn);
    }

    fn check_ready(&mut self, conn: u64) {
        let Some(c) = self.conns.get_mut(&conn) else { return };
        if c.ready || !c.got_hello || !c.local_accept || !c.remote_accept {
            return;
        }
        c.ready = true;
        log::info!("paired and ready: {} ({})", c.name, short(&c.peer));
        let (peer, name, kind) = (c.peer.clone(), c.name.clone(), c.kind.clone());
        let addr = c.dialed.then(|| c.addr.clone());
        let entry = self.store.trusted.entry(peer.clone()).or_default();
        entry.name = name;
        entry.kind = kind;
        if addr.is_some() {
            entry.addr = addr;
        }
        self.save();
        // Back after losing the connection while carrying its call: ask for
        // the audio again. The phone confirms at once if it kept it for us,
        // or starts it again if it had given up.
        let waited = self.audio_lost.take_if(|(p, _)| *p == peer).is_some();
        if self.audio.as_ref().is_some_and(|a| a.peer == peer && a.io.is_some()) {
            if waited {
                log::info!("phone {} is back; the call audio continues here", short(&peer));
            }
            self.send(conn, Msg::Audio { on: true, resume: true });
        }
    }

    fn on_frame(&mut self, conn: u64, frame: Frame) -> bool {
        let Some(c) = self.conns.get_mut(&conn) else { return false };
        c.last_rx = Instant::now();
        let peer = c.peer.clone();
        let ready = c.ready;
        match frame {
            Frame::Audio(mut pcm) => {
                if ready {
                    crate::audio::gain(&mut pcm, self.store.volume.unwrap_or(1.0));
                    if let Some(a) = self.audio.as_mut().filter(|a| a.peer == peer) {
                        if let Some(io) = &a.io {
                            io.play(pcm);
                            a.rx_frames += 1;
                        }
                    }
                }
                false
            }
            Frame::Json(Msg::Ping) => {
                self.send(conn, Msg::Pong);
                false
            }
            Frame::Json(Msg::Pong) => false,
            Frame::Json(Msg::Hello { name, kind, caps, trusted, .. }) => {
                c.name = name.chars().take(64).collect();
                c.kind = kind;
                c.caps = caps;
                c.got_hello = true;
                c.remote_accept = trusted;
                let tell = c.local_accept && !trusted;
                if tell {
                    self.send(conn, Msg::Pair { accept: true });
                }
                self.check_ready(conn);
                true
            }
            Frame::Json(Msg::Pair { accept: true }) => {
                c.remote_accept = true;
                self.check_ready(conn);
                true
            }
            Frame::Json(Msg::Pair { accept: false }) => {
                log::info!("{} declined pairing", short(&peer));
                self.store.trusted.remove(&peer);
                self.stop_dialing(conn);
                self.save();
                self.drop_conn(conn);
                true
            }
            Frame::Json(_) if !ready => false,
            Frame::Json(Msg::Clip { mime, text }) => {
                let before = self.next_clip;
                if mime == "text/plain" && !text.is_empty() && text.len() <= MAX_CLIP {
                    let hash: [u8; 32] = Sha256::digest(text.as_bytes()).into();
                    if self.last_clip != Some(hash) {
                        self.last_clip = Some(hash);
                        log::debug!("clipboard from {}: {} bytes", short(&peer), text.len());
                        let from = self.conns.get(&conn).map(|c| c.name.clone()).unwrap_or_default();
                        self.remember(&text, &from);
                        if let Some(clip) = &self.clip {
                            clip.set(text);
                        }
                    }
                }
                self.next_clip != before
            }
            Frame::Json(Msg::Calls { calls, audio, control }) => {
                // The call ended: stop carrying its audio.
                if calls.is_empty() {
                    self.engaged.remove(&peer);
                    if self.audio.as_ref().is_some_and(|a| a.peer == peer) {
                        self.audio = None;
                    }
                }
                // Remember when each call was first seen connected, for the timers.
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                self.since.retain(|(p, id), _| *p != peer || calls.iter().any(|c| &c.id == id));
                for c in calls.iter().filter(|c| c.state == "active" || c.state == "held") {
                    self.since.entry((peer.clone(), c.id.clone())).or_insert(now);
                }
                self.calls.insert(peer, (calls, audio, control));
                true
            }
            Frame::Json(Msg::Data { what, list, error }) => {
                let (hit, rest): (Vec<_>, Vec<_>) =
                    std::mem::take(&mut self.pending).into_iter().partition(|p| p.0 == what && p.1 == peer);
                self.pending = rest;
                let out = match error {
                    Some(e) => json!({"ok": false, "error": e}),
                    None => json!({"ok": true, "list": list}),
                };
                for (_, _, reply, _) in hit {
                    let _ = reply.send(out.clone());
                }
                false
            }
            Frame::Json(Msg::Sms { address, name, text, time }) => {
                let via = self.conns.get(&conn).map(|c| c.name.clone()).unwrap_or_default();
                self.inbox.push(json!({"id": self.next_clip, "peer": peer, "via": via, "address": address, "name": name, "text": text, "time": time}));
                self.next_clip += 1;
                if self.inbox.len() > 20 {
                    self.inbox.remove(0);
                }
                true
            }
            Frame::Json(Msg::AudioState { on, reason, mode }) => {
                let Some(a) = self.audio.as_mut().filter(|a| a.peer == peer) else {
                    // The phone carries the call audio to us, but nothing here
                    // wants it any more (it was handed back or given up while
                    // the phone was away): stop it, or nobody hears the call.
                    if on {
                        log::info!("phone {} sends call audio that is not wanted here; handing it back", short(&peer));
                        self.send_peer(&peer, Msg::Audio { on: false, resume: false });
                    }
                    return false;
                };
                if on {
                    a.listen_only = mode.as_deref() == Some("listen");
                    a.reason = None;
                    if a.io.is_none() {
                        match AudioIo::start(self.tx.clone()) {
                            Ok(io) => a.io = Some(io),
                            Err(e) => {
                                log::error!("call audio: {e:#}");
                                a.reason = Some(e.to_string());
                                // Nothing can play it here: leave the audio on the phone.
                                self.send_peer(&peer, Msg::Audio { on: false, resume: false });
                            }
                        }
                    }
                } else {
                    log::info!("call audio unavailable: {}", reason.as_deref().unwrap_or("stopped"));
                    a.io = None;
                    a.reason = Some(reason.unwrap_or_else(|| "stopped".into()));
                }
                true
            }
            Frame::Json(_) => false,
        }
    }

    /// Puts a copied text on top of the history; a repeat moves up instead.
    fn remember(&mut self, text: &str, from: &str) {
        self.history.retain(|c| c.text != text);
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        self.history.push_front(Clip { id: self.next_clip, time, from: from.to_string(), text: text.to_string() });
        self.next_clip += 1;
        self.history.truncate(HISTORY);
    }

    fn on_local_clip(&mut self, text: String) {
        if text.is_empty() || text.len() > MAX_CLIP {
            return;
        }
        let hash: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        if self.last_clip == Some(hash) {
            return;
        }
        self.last_clip = Some(hash);
        self.remember(&text, "");
        let targets: Vec<u64> = self.conns.iter().filter(|(_, c)| c.ready && c.caps.iter().any(|x| x == "clipboard")).map(|(id, _)| *id).collect();
        log::debug!("local clipboard: {} bytes to {} peer(s)", text.len(), targets.len());
        for conn in targets {
            self.send(conn, Msg::Clip { mime: "text/plain".into(), text: text.clone() });
        }
    }

    /// Resolves a full id, id prefix or device name to a connected peer.
    fn find_conn(&self, key: &str) -> Option<u64> {
        let mut hits = self.conns.iter().filter(|(_, c)| c.peer.starts_with(key) || c.name == key);
        let first = hits.next()?;
        hits.next().is_none().then_some(*first.0)
    }

    fn provider_for(&self, action: &str, wanted: Option<&str>) -> Option<String> {
        if let Some(w) = wanted {
            return self.find_conn(w).map(|c| self.conns[&c].peer.clone());
        }
        let state = match action {
            "answer" | "reject" => Some("ringing"),
            "hangup" | "hold" | "unhold" | "merge" => None,
            _ => return self.conns.values().find(|c| c.ready && c.caps.iter().any(|x| x == "telephony")).map(|c| c.peer.clone()),
        };
        self.calls
            .iter()
            .find(|(_, (calls, _, _))| calls.iter().any(|c| state.is_none_or(|s| c.state == s)))
            .map(|(p, _)| p.clone())
    }

    fn on_ipc(&mut self, cmd: Value) -> (Value, bool) {
        let ok = |changed: bool| (json!({"ok": true}), changed);
        let err = |m: &str| (json!({"ok": false, "error": m}), false);
        let s = |k: &str| cmd.get(k).and_then(Value::as_str);
        match s("cmd").unwrap_or("") {
            "status" => (self.snapshot(), false),
            "popup_hide" => {
                // One call ("Ignore" on a ringing one), or every call in progress
                // ("Hide"); a ringing call is only put away on its own.
                let one = s("peer").zip(s("id")).map(|(p, i)| format!("{p}/{i}"));
                for (peer, (list, _, _)) in &self.calls {
                    for c in list {
                        let key = format!("{peer}/{}", c.id);
                        let wanted = match &one {
                            Some(k) => *k == key,
                            None => c.state != "ringing",
                        };
                        if wanted {
                            self.hidden.insert(key, c.state == "ringing");
                        }
                    }
                }
                ok(true)
            }
            "popup_show" => {
                self.hidden.clear();
                ok(true)
            }
            "connect" => {
                let Some(addr) = s("addr") else { return err("missing addr") };
                let addr = if addr.contains(':') { addr.to_string() } else { format!("{addr}:{}", crate::proto::DEFAULT_PORT) };
                if !self.store.addresses.contains(&addr) {
                    self.store.addresses.push(addr.clone());
                    self.save();
                }
                self.ensure_dial(&addr);
                ok(false)
            }
            "pair" => {
                let Some(conn) = s("id").and_then(|k| self.find_conn(k)) else { return err("no such connected device") };
                let accept = cmd.get("accept").and_then(Value::as_bool).unwrap_or(true);
                if accept {
                    let c = self.conns.get_mut(&conn).expect("found above");
                    if !c.local_accept {
                        c.local_accept = true;
                        self.send(conn, Msg::Pair { accept: true });
                        self.check_ready(conn);
                    }
                } else {
                    self.send(conn, Msg::Pair { accept: false });
                    let peer = self.conns[&conn].peer.clone();
                    self.store.trusted.remove(&peer);
                    self.stop_dialing(conn);
                    self.save();
                    self.drop_conn(conn);
                }
                ok(true)
            }
            "forget" => {
                let Some(key) = s("id") else { return err("missing id") };
                let ids: Vec<String> =
                    self.store.trusted.iter().filter(|(id, p)| id.starts_with(key) || p.name == key).map(|(id, _)| id.clone()).collect();
                if ids.len() != 1 {
                    return err("no single paired device matches");
                }
                let id = &ids[0];
                if let Some(conn) = self.by_peer.get(id).copied() {
                    self.send(conn, Msg::Pair { accept: false });
                    self.drop_conn(conn);
                }
                if let Some(p) = self.store.trusted.remove(id) {
                    self.store.addresses.retain(|a| Some(a) != p.addr.as_ref());
                }
                self.save();
                ok(true)
            }
            "call" => {
                let Some(action) = s("action") else { return err("missing action") };
                if !["answer", "reject", "hangup", "dial", "hold", "unhold", "merge"].contains(&action) {
                    return err("unknown action");
                }
                let number = s("number").map(str::to_string);
                if action == "dial" && number.as_deref().is_none_or(str::is_empty) {
                    return err("missing number");
                }
                let Some(peer) = self.provider_for(action, s("peer")) else { return err("no connected phone for this") };
                if matches!(action, "hold" | "unhold" | "merge") && !self.calls.get(&peer).is_some_and(|c| c.2) {
                    return err("the phone does not offer this (start its helper once to enable it)");
                }
                let id = s("id").map(str::to_string);
                if !self.send_peer(&peer, Msg::Call { action: action.into(), number, id, key: None }) {
                    return err("phone is not connected");
                }
                let want_audio = cmd.get("audio").and_then(Value::as_bool).unwrap_or(true);
                if matches!(action, "answer" | "dial") {
                    self.engaged.insert(peer.clone());
                    if want_audio {
                        self.audio_request(&peer);
                    }
                }
                ok(true)
            }
            "audio" => {
                let on = cmd.get("on").and_then(Value::as_bool).unwrap_or(true);
                if on {
                    let Some(peer) = self.provider_for("hangup", s("peer")) else { return err("no call in progress") };
                    self.audio_request(&peer);
                } else if let Some(a) = self.audio.take() {
                    self.audio_lost = None;
                    self.send_peer(&a.peer, Msg::Audio { on: false, resume: false });
                }
                ok(true)
            }
            "dtmf" => {
                let digits = s("digits").unwrap_or("").to_string();
                // A phone with call control plays real key tones, which also
                // work while the call audio is not on this computer.
                let control = self.calls.iter().find(|(_, c)| c.2 && c.0.iter().any(|x| x.state == "active")).map(|(p, _)| p.clone());
                if let Some(peer) = control {
                    for key in digits.chars().filter(|k| "0123456789*#".contains(*k)) {
                        self.send_peer(&peer, Msg::Call { action: "dtmf".into(), number: None, id: None, key: Some(key.to_string()) });
                    }
                    return ok(false);
                }
                let on_here = self.audio.as_ref().is_some_and(|a| a.io.is_some() && !a.listen_only);
                if !on_here {
                    return err("key tones need the call audio on this computer");
                }
                for key in digits.chars() {
                    if let Some(chunks) = crate::audio::dtmf(key) {
                        self.dtmf.extend(chunks);
                    }
                }
                ok(false)
            }
            "volume" => {
                let Some(v) = cmd.get("value").and_then(Value::as_f64) else { return err("missing value") };
                self.store.volume = Some((v as f32).clamp(0.1, 8.0));
                self.save();
                // No new snapshot: it would rebuild the slider being dragged.
                ok(false)
            }
            "mute" => {
                self.muted = cmd.get("on").and_then(Value::as_bool).unwrap_or(!self.muted);
                ok(true)
            }
            "clip" => {
                let Some(text) = s("text") else { return err("missing text") };
                self.on_local_clip(text.to_string());
                ok(true)
            }
            "history" => {
                let list: Vec<Value> = self.history.iter().map(|c| json!({"id": c.id, "time": c.time, "from": c.from, "text": c.text})).collect();
                (json!({"ok": true, "list": list}), false)
            }
            // Copies an earlier entry again, here and on the paired devices.
            "history_use" => {
                let id = cmd.get("id").and_then(Value::as_u64).unwrap_or(0);
                let Some(text) = self.history.iter().find(|c| c.id == id).map(|c| c.text.clone()) else { return err("no such entry") };
                if let Some(clip) = &self.clip {
                    clip.set(text.clone());
                }
                self.last_clip = None;
                self.on_local_clip(text);
                ok(true)
            }
            // Takes an arrived text message off the screen: one by `id`, or all.
            "sms_dismiss" => {
                match (cmd.get("id").and_then(Value::as_u64), s("address")) {
                    (Some(id), _) => self.inbox.retain(|m| m["id"] != id),
                    (None, Some(address)) => self.inbox.retain(|m| m["address"] != address),
                    (None, None) => self.inbox.clear(),
                }
                ok(true)
            }
            "history_clear" => {
                self.history.clear();
                ok(true)
            }
            _ => err("unknown command"),
        }
    }

    fn audio_request(&mut self, peer: &str) {
        if let Some(old) = self.audio.take() {
            if old.peer != peer {
                self.send_peer(&old.peer, Msg::Audio { on: false, resume: false });
            } else if old.io.is_some() {
                // Already carrying this call here.
                self.audio = Some(old);
                return;
            }
            // Otherwise the audio was here and has moved to another device
            // (or could not start): ask for it again.
        }
        self.audio_lost = None;
        self.muted = false;
        self.dtmf.clear();
        self.engaged.insert(peer.to_string());
        self.audio = Some(AudioSession { peer: peer.to_string(), io: None, reason: None, rx_frames: 0, tx_frames: 0, listen_only: false });
        self.send_peer(peer, Msg::Audio { on: true, resume: false });
    }

    fn snapshot(&self) -> Value {
        // Only the beginning of each entry: enough for a menu.
        let clips: Vec<Value> = self
            .history
            .iter()
            .take(10)
            .map(|c| json!({"id": c.id, "from": c.from, "preview": c.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(48).collect::<String>()}))
            .collect();
        let mut peers = Vec::new();
        let mut pairing = Vec::new();
        for c in self.conns.values() {
            if c.ready {
                peers.push(json!({"id": c.peer, "name": c.name, "kind": c.kind, "caps": c.caps, "connected": true, "addr": c.addr}));
            } else if c.got_hello {
                pairing.push(json!({
                    "id": c.peer, "name": c.name, "kind": c.kind, "addr": c.addr,
                    "code": pairing_code(&self.me.id, &c.peer_raw),
                    "accepted": c.local_accept,
                }));
            }
        }
        for (id, p) in &self.store.trusted {
            if !self.by_peer.get(id).is_some_and(|c| self.conns[c].ready) {
                peers.push(json!({"id": id, "name": p.name, "kind": p.kind, "connected": false, "addr": p.addr}));
            }
        }
        let discovered: Vec<Value> = self
            .discovered
            .iter()
            .filter(|(id, _)| !self.store.trusted.contains_key(*id))
            .map(|(id, (name, addr))| json!({"id": id, "name": name, "addr": addr}))
            .collect();
        let mut calls = Vec::new();
        for (peer, (list, audio_cap, control)) in &self.calls {
            let peer_name = self.by_peer.get(peer).map(|c| self.conns[c].name.clone()).unwrap_or_default();
            for c in list {
                let hidden = self.hidden.get(&format!("{peer}/{}", c.id)).is_some_and(|&while_ringing| !while_ringing || c.state == "ringing");
                calls.push(json!({
                    "peer": peer, "peer_name": peer_name, "id": c.id, "state": c.state, "hidden": hidden,
                    "number": c.number, "name": c.name, "incoming": c.incoming, "audio_cap": audio_cap,
                    "mine": self.engaged.contains(peer), "conference": c.conference, "can": c.can, "control": control,
                    "since": self.since.get(&(peer.clone(), c.id.clone())),
                }));
            }
        }
        let audio = self.audio.as_ref().map(|a| json!({
            "peer": a.peer, "on": a.io.is_some(), "muted": self.muted, "reason": a.reason,
            "rx_frames": a.rx_frames, "tx_frames": a.tx_frames, "listen_only": a.listen_only,
            "volume": self.store.volume.unwrap_or(1.0),
        }));
        json!({
            "ev": "state",
            "me": {"id": self.my_id, "name": self.opts.name, "port": self.opts.port},
            // False when the desktop does not let a background program follow
            // the clipboard (GNOME, X11 sessions) or it was switched off.
            "clipboard_sync": self.clip.is_some(),
            "peers": peers, "pairing": pairing, "discovered": discovered, "calls": calls, "audio": audio,
            "clips": clips,
            "messages": self.inbox,
            "sms": self.conns.values().any(|c| c.ready && c.caps.iter().any(|x| x == "sms")),
        })
    }

    fn publish(&mut self) {
        let now: HashSet<String> = self.calls.iter().flat_map(|(peer, (list, _, _))| list.iter().map(move |c| format!("{peer}/{}", c.id))).collect();
        // A new call (ringing, or dialed) brings back a popup put away with
        // "Hide", with every call on it; calls that ended need no memory of it.
        if now.iter().any(|k| !self.seen_calls.contains(k)) {
            self.hidden.retain(|_, while_ringing| *while_ringing);
        }
        self.hidden.retain(|key, _| now.contains(key));
        self.seen_calls = now;
        let snap = self.snapshot();
        let line = snap.to_string();
        self.subs.retain(|s| s.send(line.clone()).is_ok());

        self.needs_ui = !self.inbox.is_empty()
            || snap["calls"].as_array().is_some_and(|a| a.iter().any(|c| c["hidden"] != true && (c["state"] == "ringing" || c["mine"] == true)))
            || snap["pairing"].as_array().is_some_and(|a| a.iter().any(|p| p["accepted"] == false));
        self.maybe_spawn_ui();
    }

    /// Starts the popup when there is something to show and no window of ours
    /// is already showing it.
    fn maybe_spawn_ui(&mut self) {
        self.ui_subs.retain(|s| !s.is_closed());
        if self.needs_ui && self.opts.ui && self.ui.is_none() && self.ui_subs.is_empty() {
            self.ui = spawn_ui();
        }
    }
}

fn spawn_ui() -> Option<Child> {
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("androlinx-ui")));
    let exe = beside.filter(|p| p.exists()).unwrap_or_else(|| PathBuf::from("androlinx-ui"));
    match Command::new(&exe).spawn() {
        Ok(c) => Some(c),
        Err(e) => {
            log::warn!("cannot start {}: {e}", exe.display());
            None
        }
    }
}

pub async fn ticker(tx: mpsc::Sender<Ev>) -> Result<()> {
    let mut t = tokio::time::interval(TICK);
    loop {
        t.tick().await;
        tx.send(Ev::Tick).await?;
    }
}
