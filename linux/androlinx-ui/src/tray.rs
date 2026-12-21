//! `androlinx-ui tray`: the one thing to launch. Puts an icon in the system
//! tray, starts the daemon if it is not running, and starts the helper on a
//! phone that is reachable over adb.

use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use ksni::blocking::TrayMethods;
use serde_json::{json, Value};

use crate::socket_path;

/// Finds a program installed next to this one, falling back to PATH.
fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn spawn(program: &str, args: &[&str]) -> Option<Child> {
    Command::new(sibling(program)).args(args).stdin(Stdio::null()).spawn().ok()
}

/// Runs a short-lived program without leaving a zombie behind.
fn run_detached(program: &'static str, args: &'static [&'static str]) {
    thread::spawn(move || {
        if let Some(mut c) = spawn(program, args) {
            let _ = c.wait();
        }
    });
}

#[derive(Default)]
struct Tray {
    connected: bool,
    devices: Vec<(String, bool)>,
    calls: usize,
    /// The daemon follows the clipboard of this desktop.
    clipboard_sync: bool,
    ringing: bool,
    /// The call in progress, for the tooltip: "Call with Alice since 14:05 · talking here".
    call_text: Option<String>,
    /// The popup of a call in progress was put away ("Hide").
    call_hidden: bool,
    /// Recently copied texts: id and the beginning of each.
    clips: Vec<(u64, String)>,
    /// The daemon, when this process started it.
    daemon: Arc<Mutex<Option<Child>>>,
    /// Process id of the phone panel opened from here, while it is open.
    panel: Arc<Mutex<Option<u32>>>,
}

impl Tray {
    /// Opens the phone panel, unless the one opened from here is still open.
    fn open_panel(&self) {
        if self.panel.lock().unwrap().is_some() {
            return;
        }
        let Some(mut child) = spawn("androlinx-ui", &["phone"]) else { return };
        *self.panel.lock().unwrap() = Some(child.id());
        let panel = self.panel.clone();
        thread::spawn(move || {
            let _ = child.wait();
            *panel.lock().unwrap() = None;
        });
    }

    /// Closes the phone panel opened from here; says whether there was one.
    fn close_panel(&self) -> bool {
        match *self.panel.lock().unwrap() {
            Some(pid) => {
                unsafe { libc::kill(pid as i32, libc::SIGTERM) };
                true
            }
            None => false,
        }
    }

    fn apply(&mut self, st: &Value) {
        let empty = Vec::new();
        self.connected = true;
        self.clipboard_sync = st["clipboard_sync"] != false;
        self.devices = st["peers"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .map(|p| (p["name"].as_str().unwrap_or("?").to_string(), p["connected"] == true))
            .collect();
        let calls = st["calls"].as_array().unwrap_or(&empty);
        self.clips = st["clips"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .map(|c| (c["id"].as_u64().unwrap_or(0), c["preview"].as_str().unwrap_or("").to_string()))
            .collect();
        self.calls = calls.len();
        self.ringing = calls.iter().any(|c| c["state"] == "ringing");
        self.call_hidden = calls.iter().any(|c| c["hidden"] == true && c["state"] != "ringing");
        let current = calls.iter().find(|c| c["state"] == "active").or_else(|| calls.iter().find(|c| c["state"] != "ringing"));
        self.call_text = current.map(|c| {
            let who = [&c["name"], &c["number"]].iter().filter_map(|v| v.as_str()).find(|s| !s.is_empty()).unwrap_or("unknown number").to_string();
            let since = c["since"]
                .as_i64()
                .and_then(|ms| glib::DateTime::from_unix_local(ms / 1000).ok())
                .and_then(|t| t.format("%H:%M").ok())
                .map(|t| format!(" since {t}"))
                .unwrap_or_default();
            let audio = &st["audio"];
            let here = audio["on"] == true && audio["peer"] == c["peer"];
            format!("Call with {who}{since} · {}", if here { "talking here" } else { "audio on the phone" })
        });
    }

    fn quit(&mut self) {
        if let Some(mut d) = self.daemon.lock().unwrap().take() {
            unsafe { libc::kill(d.id() as i32, libc::SIGINT) };
            let _ = d.wait();
        }
        std::process::exit(0);
    }
}

/// A filled circle with a white handset-like bar; colour shows the state.
fn icon(rgb: (u8, u8, u8)) -> ksni::Icon {
    const N: i32 = 32;
    let mut data = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
            let d = (dx * dx + dy * dy).sqrt();
            let alpha = ((15.5 - d).clamp(0.0, 1.0) * 255.0) as u8;
            // Two small devices side by side.
            let glyph = ((8..=14).contains(&x) && (9..=22).contains(&y)) || ((17..=23).contains(&x) && (13..=22).contains(&y));
            let (r, g, b) = if glyph { (255, 255, 255) } else { rgb };
            data.extend_from_slice(&[alpha, r, g, b]);
        }
    }
    ksni::Icon { width: N, height: N, data }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "androlinx".into()
    }

    fn title(&self) -> String {
        "AndroLinx".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let online = self.devices.iter().any(|d| d.1);
        vec![icon(if self.ringing {
            (0xc0, 0x39, 0x2b)
        } else if self.call_text.is_some() {
            // A call in progress, also when its popup is put away.
            (0xb7, 0x79, 0x1f)
        } else if online {
            (0x1f, 0x8a, 0x4c)
        } else {
            (0x6b, 0x72, 0x80)
        })]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let n = self.devices.iter().filter(|d| d.1).count();
        let description = if !self.connected {
            "Daemon is not running".to_string()
        } else if let Some(call) = &self.call_text {
            if self.call_hidden {
                format!("{call}\nClick to show the call")
            } else {
                call.clone()
            }
        } else if self.calls > 0 {
            "Incoming call".to_string()
        } else if !self.clipboard_sync {
            format!("{n} device(s) connected · clipboard sync is not available on this desktop")
        } else {
            format!("{n} device(s) connected")
        };
        ksni::ToolTip { title: "AndroLinx".into(), description, ..Default::default() }
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        eprintln!("androlinx-ui: no system tray on this desktop yet; the icon appears when there is one (on GNOME: the AppIndicator extension)");
        true
    }

    /// Left click: brings back the popup of a call that was put away;
    /// otherwise opens the phone panel, or closes it when it is open.
    fn activate(&mut self, _x: i32, _y: i32) {
        if self.call_hidden {
            crate::send(json!({"cmd": "popup_show"}));
        } else if !self.close_panel() {
            self.open_panel();
        }
    }

    /// The panel sits right under the tray, where the menu opens, and a
    /// compositor may draw it over the menu: it makes way.
    fn menu_about_to_show(&mut self) {
        self.close_panel();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let mut items: Vec<ksni::MenuItem<Self>> = Vec::new();
        if self.call_hidden {
            items.push(
                StandardItem {
                    label: "Show call".into(),
                    icon_name: "call-start".into(),
                    activate: Box::new(|_| crate::send(json!({"cmd": "popup_show"}))),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(StandardItem {
            label: "Keypad, contacts, recent calls".into(),
            icon_name: "call-start".into(),
            activate: Box::new(|t: &mut Self| t.open_panel()),
            ..Default::default()
        }
        .into());
        if self.calls > 0 {
            items.push(
                StandardItem {
                    label: "Hang up".into(),
                    icon_name: "call-stop".into(),
                    activate: Box::new(|_| run_detached("androlinx", &["hangup"])),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(MenuItem::Separator);
        if !self.connected {
            items.push(StandardItem { label: "Daemon is not running".into(), enabled: false, ..Default::default() }.into());
        } else if self.devices.is_empty() {
            items.push(StandardItem { label: "No paired devices".into(), enabled: false, ..Default::default() }.into());
        }
        for (name, online) in &self.devices {
            let label = format!("{name}: {}", if *online { "connected" } else { "offline" });
            items.push(StandardItem { label, enabled: false, ..Default::default() }.into());
        }
        items.push(MenuItem::Separator);
        // Choosing an entry copies it again, here and on the paired devices.
        let mut clips: Vec<ksni::MenuItem<Self>> = self
            .clips
            .iter()
            .map(|(id, preview)| {
                let id = *id;
                StandardItem {
                    // An underscore would be taken as a keyboard shortcut mark.
                    label: preview.replace('_', "__"),
                    activate: Box::new(move |_| {
                        crate::send(serde_json::json!({"cmd": "history_use", "id": id}));
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect();
        if clips.is_empty() {
            clips.push(StandardItem { label: "Nothing copied yet".into(), enabled: false, ..Default::default() }.into());
        } else {
            clips.push(MenuItem::Separator);
            clips.push(
                StandardItem {
                    label: "Clear".into(),
                    activate: Box::new(|_| {
                        crate::send(serde_json::json!({"cmd": "history_clear"}));
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(SubMenu { label: "Clipboard history".into(), icon_name: "edit-paste".into(), submenu: clips, ..Default::default() }.into());
        items.push(
            StandardItem {
                label: "Restart phone helper (adb)".into(),
                activate: Box::new(|_| run_detached("androlinx", &["helper", "--restart"])),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|this: &mut Self| this.quit()),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

fn daemon_running() -> bool {
    UnixStream::connect(socket_path()).is_ok()
}

pub fn run() -> ! {
    // One tray per session. Launching it again opens the phone panel instead,
    // so the same launcher entry doubles as "place a call".
    let lock_path = socket_path().with_file_name("androlinx-tray.lock");
    let lock = File::create(&lock_path).expect("create lock file");
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let err = Command::new(sibling("androlinx-ui")).arg("phone").status();
        std::process::exit(if err.is_ok() { 0 } else { 1 });
    }

    let daemon = Arc::new(Mutex::new(None));
    if !daemon_running() {
        *daemon.lock().unwrap() = spawn("androlinx", &["daemon"]);
        for _ in 0..50 {
            if daemon_running() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    // Starts the helper on a phone that is reachable over adb; quiet otherwise.
    run_detached("androlinx", &["helper"]);

    // Start with the real state: a change signalled right after registration
    // can reach the bar before it listens, leaving the first icon stale.
    let mut tray = Tray { daemon, ..Default::default() };
    if let Ok(mut s) = UnixStream::connect(socket_path()) {
        let _ = writeln!(s, "{}", json!({"cmd": "status"}));
        let mut line = String::new();
        if BufReader::new(s).read_line(&mut line).is_ok() {
            if let Ok(st) = serde_json::from_str::<Value>(&line) {
                tray.apply(&st);
            }
        }
    }
    // Without a tray host (GNOME without the AppIndicator extension) the tray
    // keeps running anyway: the daemon it started stays up, calls still open
    // the popup, and the icon appears once a host does.
    let handle = match tray.assume_sni_available(true).spawn() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("androlinx-ui: no system tray available: {e}");
            std::process::exit(1);
        }
    };

    // Follow the daemon's state for as long as the session lasts.
    loop {
        if let Ok(mut s) = UnixStream::connect(socket_path()) {
            let _ = writeln!(s, "{}", json!({"cmd": "subscribe"}));
            for line in BufReader::new(s).lines() {
                let Ok(line) = line else { break };
                if let Ok(st) = serde_json::from_str::<Value>(&line) {
                    handle.update(|t: &mut Tray| t.apply(&st));
                }
            }
        }
        handle.update(|t: &mut Tray| {
            t.connected = false;
            t.devices.clear();
            t.calls = 0;
            t.ringing = false;
            t.call_text = None;
            t.call_hidden = false;
        });
        thread::sleep(Duration::from_secs(3));
    }
}
