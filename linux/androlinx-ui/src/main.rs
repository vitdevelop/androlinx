//! Popup for incoming calls, calls in progress and pairing requests.
//!
//! A layer-shell surface in the top right corner. The daemon starts it when
//! there is something to show and it exits when there is nothing left.
//! `androlinx-ui tray` is the launcher entry: tray icon, daemon, phone helper.
//! `androlinx-ui phone` is the phone panel: keypad, contacts, recent calls and
//! every call in progress, including ones being taken on the phone itself.
//! Running it again closes the panel that is open.

mod messages;
mod phone;
mod tray;

use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
    thread,
};

use gtk::prelude::*;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use serde_json::{json, Value};

const CSS: &str = r#"
window { background: transparent; }
window.plain { background: #14171c; }
.card {
    background: #1d2128;
    color: #e8eaed;
    border: 1px solid #39404b;
    border-radius: 10px;
    padding: 14px 16px;
}
.title { font-size: 11px; color: #9aa3b0; }
.who { font-size: 18px; font-weight: bold; }
.sub { font-size: 12px; color: #9aa3b0; }
.code { font-size: 22px; font-weight: bold; letter-spacing: 4px; }
button { border-radius: 8px; padding: 6px 14px; border: none; background-image: none;
         background-color: #343b46; color: #e8eaed; box-shadow: none; text-shadow: none; }
button { transition: background-color 90ms ease-out; }
button:hover { background-color: #424a57; }
button.good { background-color: #1f8a4c; }
button.good:hover { background-color: #25a45b; }
button.bad { background-color: #c0392b; }
button.bad:hover { background-color: #d9463a; }
button.on { background-color: #b7791f; }
button.on:hover { background-color: #cf8c2a; }
button.small { padding: 1px 8px; min-height: 0; margin: -3px -6px -3px 0; font-size: 11px;
               background-color: transparent; color: #9aa3b0; }
button.small:hover { background-color: #2a3038; color: #e8eaed; }
.banner { background: #3a2f16; color: #f0d48a; border-radius: 8px; padding: 8px 10px; font-size: 12px; }
.rowtitle { font-size: 14px; }
.star { color: #e0b341; }
.in { color: #9aa3b0; }
.out { color: #25a45b; }
.missed { color: #d9463a; }
button.key { font-size: 18px; padding: 10px 0; }
list { background: transparent; }
list row { padding: 6px 4px; border-bottom: 1px solid #2a3038; color: #e8eaed; }
list row:hover { background-color: #2a3038; }
stackswitcher button { padding: 6px 8px; border-radius: 8px; margin-right: 6px; }
scale { padding: 2px 0; }
scale trough { background-color: #343b46; min-height: 4px; border-radius: 2px; }
scale highlight { background-color: #25a45b; border-radius: 2px; }
scale slider { background-color: #e8eaed; min-width: 14px; min-height: 14px; border-radius: 7px; border: none; box-shadow: none; }
stackswitcher button:checked { background-color: #4a5464; }
scrolledwindow, viewport { background: transparent; border: none; }
.msg { font-size: 13px; color: #e6e9ee; }
.msgtime { font-size: 10px; color: #9aa3b0; }
.bubble-in { background-color: #2a3038; border-radius: 12px; padding: 6px 10px; margin-right: 40px; }
.bubble-out { background-color: #1f6b3f; border-radius: 12px; padding: 6px 10px; margin-left: 40px; }
/* Pressed states come last: a pressed button is also hovered. */
button:active { background-color: #232830; color: #ffffff; }
button.good:active { background-color: #16683a; }
button.bad:active { background-color: #8f2a20; }
button.on:active { background-color: #8a5b17; }
button.small:active { background-color: #232830; }
list row:active { background-color: #39404b; }
stackswitcher button:active { background-color: #232830; }
entry { border-radius: 8px; padding: 6px 10px; background: #12151a; color: #e8eaed;
        border: 1px solid #39404b; font-size: 16px; }
"#;

pub(crate) fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ANDROLINX_SOCK") {
        return p.into();
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("androlinx.sock")
}

pub(crate) fn send(cmd: Value) {
    thread::spawn(move || {
        if let Ok(mut s) = UnixStream::connect(socket_path()) {
            let _ = writeln!(s, "{cmd}");
            let mut reply = String::new();
            let _ = BufReader::new(s).read_line(&mut reply);
        }
    });
}

/// Sends a command and waits for the daemon's answer: for the moment
/// before this process exits, when a thread would not get to send it.
fn send_now(cmd: &Value) {
    if let Ok(mut s) = UnixStream::connect(socket_path()) {
        let _ = writeln!(s, "{cmd}");
        let mut reply = String::new();
        let _ = BufReader::new(s).read_line(&mut reply);
    }
}

pub(crate) fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_halign(gtk::Align::Start);
    l.set_xalign(0.0);
    l.set_line_wrap(true);
    l.set_max_width_chars(34);
    l.style_context().add_class(class);
    l
}

fn button(text: &str, class: Option<&str>, cmd: Value) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    if let Some(c) = class {
        b.style_context().add_class(c);
    }
    b.set_can_focus(false);
    b.connect_clicked(move |_| send(cmd.clone()));
    b
}

/// A card: text rows, then rows of buttons (each row shares the width evenly).
fn card(rows: &[&gtk::Widget], buttons: Vec<Vec<gtk::Button>>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.style_context().add_class("card");
    for r in rows {
        b.add(*r);
    }
    for (i, line) in buttons.into_iter().filter(|l| !l.is_empty()).enumerate() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_margin_top(if i == 0 { 12 } else { 2 });
        row.set_homogeneous(true);
        for btn in line {
            row.add(&btn);
        }
        b.add(&row);
    }
    b
}

/// `2:05` or `1:02:05` since a Unix time in milliseconds.
fn elapsed(since_ms: i64) -> String {
    let secs = ((glib::real_time() / 1000 - since_ms) / 1000).max(0);
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// Labels that show a running call time, refreshed every second.
type Timers = Rc<RefCell<Vec<(gtk::Label, String, i64)>>>;

fn who(call: &Value) -> String {
    let name = call["name"].as_str().unwrap_or("");
    let number = call["number"].as_str().unwrap_or("");
    match (name.is_empty(), number.is_empty()) {
        (false, _) => name.to_string(),
        (true, false) => number.to_string(),
        (true, true) => "Unknown number".to_string(),
    }
}

/// Slider for how loud the caller is on this computer.
fn volume_row(current: f64) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_top(6);
    let l = label("Volume", "sub");
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.5, 5.0, 0.25);
    scale.set_value(current);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.set_can_focus(false);
    scale.connect_value_changed(|s| send(json!({"cmd": "volume", "value": s.value()})));
    row.add(&l);
    row.add(&scale);
    row
}

type Redraw = Rc<dyn Fn()>;

/// Whether something waits for an answer: a call that rings or a device
/// that asks to be paired.
fn urgent(st: &Value) -> bool {
    let any = |key: &str, f: &dyn Fn(&Value) -> bool| st[key].as_array().is_some_and(|a| a.iter().any(f));
    any("calls", &|c| c["state"] == "ringing") || any("pairing", &|p| p["accepted"] != true)
}

/// What the window shows besides pairing requests.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Ringing calls and calls handled from this computer.
    Auto,
    /// Every call, including ones being taken on the phone (`androlinx-ui calls`).
    AllCalls,
}

/// Fills `list` from a state snapshot and returns the number of cards.
fn rebuild(list: &gtk::Box, st: &Value, mode: Mode, timers: &Timers, open: &Rc<dyn Fn(String)>) -> usize {
    for child in list.children() {
        list.remove(&child);
    }
    timers.borrow_mut().clear();
    let mut n = 0;
    let empty = Vec::new();

    for p in st["pairing"].as_array().unwrap_or(&empty) {
        if p["accepted"] == true {
            continue;
        }
        let id = p["id"].as_str().unwrap_or("").to_string();
        let title = label("PAIRING REQUEST", "title");
        let name = label(p["name"].as_str().unwrap_or("Unknown device"), "who");
        let code = label(p["code"].as_str().unwrap_or(""), "code");
        let hint = label("Accept only if the other device shows the same code.", "sub");
        list.add(&card(
            &[title.upcast_ref(), name.upcast_ref(), code.upcast_ref(), hint.upcast_ref()],
            vec![vec![
                button("Accept", Some("good"), json!({"cmd": "pair", "id": id, "accept": true})),
                button("Reject", None, json!({"cmd": "pair", "id": id, "accept": false})),
            ]],
        ));
        n += 1;
    }

    for m in st["messages"].as_array().unwrap_or(&empty) {
        let address = m["address"].as_str().unwrap_or("").to_string();
        let who = m["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&address).to_string();
        let title = label("MESSAGE", "title");
        let name = label(&who, "who");
        let via = label(&format!("via {}", m["via"].as_str().unwrap_or("phone")), "sub");
        let body = label(m["text"].as_str().unwrap_or(""), "msg");
        let reply = gtk::Button::with_label("Reply");
        reply.style_context().add_class("good");
        reply.set_can_focus(false);
        {
            let open = open.clone();
            let address = address.clone();
            reply.connect_clicked(move |_| open(address.clone()));
        }
        list.add(&card(
            &[title.upcast_ref(), name.upcast_ref(), via.upcast_ref(), body.upcast_ref()],
            vec![vec![reply, button("Dismiss", None, json!({"cmd": "sms_dismiss", "id": m["id"]}))]],
        ));
        n += 1;
    }

    let audio = &st["audio"];
    // The call that needs a decision first, then the one being talked on.
    let mut calls: Vec<&Value> = st["calls"].as_array().unwrap_or(&empty).iter().collect();
    calls.sort_by_key(|c| match c["state"].as_str() {
        Some("ringing") => 0,
        Some("held") => 2,
        _ => 1,
    });
    let talking = calls.iter().any(|c| c["state"] == "active");
    // One "Hide" for the popup, on the first call in progress.
    let mut hide_offered = false;
    for c in calls {
        let peer = c["peer"].as_str().unwrap_or("").to_string();
        // Put away from the popup ("Ignore", "Hide"); the panel shows every call.
        if mode == Mode::Auto && (c["hidden"] == true || (c["state"] != "ringing" && c["mine"] != true)) {
            continue;
        }
        let via = format!("via {}", c["peer_name"].as_str().unwrap_or("phone"));
        let name = label(&who(c), "who");
        let state = c["state"].as_str().unwrap_or("");
        let id = c["id"].as_str().unwrap_or("").to_string();
        let can = |what: &str| c["can"].as_array().is_some_and(|a| a.iter().any(|x| x == what));
        // On a phone with call control every action names its call.
        let act = |action: &str| {
            if c["control"] == true {
                json!({"cmd": "call", "action": action, "peer": peer, "id": id})
            } else {
                json!({"cmd": "call", "action": action, "peer": peer})
            }
        };
        let hangup = |text: &str| button(text, Some("bad"), act("hangup"));
        let (title, mut sub, buttons): (String, String, Vec<Vec<gtk::Button>>) = match state {
            "ringing" => {
                let mut b = vec![
                    button("Answer", Some("good"), json!({"cmd": "call", "action": "answer", "peer": peer})),
                    button("Decline", Some("bad"), json!({"cmd": "call", "action": "reject", "peer": peer})),
                ];
                if mode == Mode::Auto {
                    // Keeps ringing on the phone; only this popup goes away.
                    // (The panel was opened on purpose and shows every call.)
                    b.push(button("Ignore", None, json!({"cmd": "popup_hide", "peer": peer, "id": id})));
                }
                ("INCOMING CALL".into(), via, vec![b])
            }
            "dialing" => ("CALLING…".into(), via, vec![vec![hangup("Hang up")]]),
            "held" => {
                let mut b = Vec::new();
                if can("unhold") {
                    // With another call up, taking this one back puts that one on hold.
                    b.push(button(if talking { "Swap" } else { "Resume" }, Some("good"), act("unhold")));
                }
                b.push(hangup("End"));
                ("ON HOLD".into(), via, vec![b])
            }
            _ => {
                let here = audio["peer"] == c["peer"];
                let on = here && audio["on"] == true;
                let muted = audio["muted"] == true;
                let mut b = Vec::new();
                let listen_only = audio["listen_only"] == true;
                if on && !listen_only {
                    b.push(button(if muted { "Unmute" } else { "Mute" }, muted.then_some("on"), json!({"cmd": "mute", "on": !muted})));
                }
                if can("hold") {
                    b.push(button("Hold", None, act("hold")));
                }
                if can("merge") {
                    b.push(button("Merge", None, act("merge")));
                }
                if on {
                    b.push(button("To phone", None, json!({"cmd": "audio", "on": false})));
                } else if c["audio_cap"] != "none" {
                    b.push(button("Talk here", Some("good"), json!({"cmd": "audio", "on": true, "peer": peer})));
                }
                let sub = if on && listen_only {
                    format!("{via} · listening here, speak into the phone")
                } else if on {
                    format!("{via} · audio on this computer{}", if muted { " (muted)" } else { "" })
                } else if here {
                    match audio["reason"].as_str() {
                        Some(r) => format!("{via} · audio stays on the phone: {r}"),
                        None => format!("{via} · connecting audio…"),
                    }
                } else {
                    format!("{via} · audio on the phone")
                };
                let title = if c["conference"] == true { "CONFERENCE" } else { "CALL" };
                (title.into(), sub, vec![b, vec![hangup("Hang up")]])
            }
        };
        if state != "active" && state != "held" && c["audio_cap"] == "none" {
            sub.push_str(" · audio will stay on the phone");
        }
        let title_label = label(&title, "title");
        if let Some(since) = c["since"].as_i64().filter(|_| state == "active" || state == "held") {
            title_label.set_text(&format!("{title} · {}", elapsed(since)));
            timers.borrow_mut().push((title_label.clone(), title.clone(), since));
        }
        let head: gtk::Widget = if mode == Mode::Auto && state != "ringing" && !hide_offered {
            // Out of the way until the call ends; the tray icon brings it back.
            hide_offered = true;
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            title_label.set_hexpand(true);
            row.add(&title_label);
            let hide = button("Hide", Some("small"), json!({"cmd": "popup_hide"}));
            hide.set_tooltip_text(Some("Hide until the call ends. The tray icon brings it back."));
            hide.set_valign(gtk::Align::Center);
            row.add(&hide);
            row.upcast()
        } else {
            title_label.upcast()
        };
        let sub = label(&sub, "sub");
        let mut rows: Vec<gtk::Widget> = vec![head, name.upcast(), sub.upcast()];
        if state == "active" && audio["peer"] == c["peer"] && audio["on"] == true {
            rows.push(volume_row(audio["volume"].as_f64().unwrap_or(1.0)).upcast());
        }
        let refs: Vec<&gtk::Widget> = rows.iter().collect();
        list.add(&card(&refs, buttons));
        n += 1;
    }
    list.show_all();
    n
}

fn main() {
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("tray") {
        tray::run();
    }
    // `dial` and `calls` were separate popups once; both are the panel now.
    let panel_mode = matches!(arg.as_deref(), Some("phone" | "dial" | "calls"));
    let mode = if panel_mode { Mode::AllCalls } else { Mode::Auto };
    // One panel at a time; asking for it again closes the one that is open.
    let _lock = panel_mode.then(panel_lock);
    if gtk::init().is_err() {
        eprintln!("androlinx-ui: cannot open display");
        std::process::exit(1);
    }

    let stream = match UnixStream::connect(socket_path()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("androlinx-ui: daemon is not running: {e}");
            std::process::exit(1);
        }
    };
    let mut w = stream.try_clone().expect("clone socket");
    let _ = writeln!(w, "{}", json!({"cmd": "subscribe", "ui": true}));

    #[allow(deprecated)]
    let (tx, rx) = glib::MainContext::channel::<Option<String>>(glib::Priority::DEFAULT);
    thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            match line {
                Ok(l) => {
                    if tx.send(Some(l)).is_err() {
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(None);
    });

    let provider = gtk::CssProvider::new();
    // A plain colour behind the cards instead of the desktop showing through
    // (for taking pictures of the window).
    let css = match std::env::var("ANDROLINX_UI_BACKDROP") {
        Ok(colour) => format!("{CSS}\n.backdrop {{ background: {colour}; padding: 14px; }}"),
        Err(_) => CSS.to_string(),
    };
    provider.load_from_data(css.as_bytes()).expect("css");
    if let Some(screen) = gtk::gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    // Layered (always on top, in a corner, no title bar) where the desktop
    // offers wlr-layer-shell: wlroots-based compositors, KDE, COSMIC. GNOME and
    // X11 sessions do not; there it is an ordinary window that the desktop places.
    let layered = gtk_layer_shell::is_supported();
    if layered {
        window.init_layer_shell();
        window.set_namespace("androlinx");
        // Above ordinary windows, but under the menus of a bar or tray; raised
        // over everything only while something needs an answer (see `urgent`).
        window.set_layer(Layer::Top);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_layer_shell_margin(Edge::Top, 16);
        window.set_layer_shell_margin(Edge::Right, 16);
        // The panel takes the keyboard when it opens, so a number can be typed
        // at once. A compositor may leave the keyboard with such a surface for as
        // long as it exists, so when the pointer leaves, the surface is replaced
        // by one that only gets the keyboard when clicked: the window that had
        // the focus before has it again.
        window.set_keyboard_mode(if panel_mode { KeyboardMode::Exclusive } else { KeyboardMode::None });
        if panel_mode {
            let debug = std::env::var_os("ANDROLINX_DEBUG").is_some();
            let grabbing = Rc::new(std::cell::Cell::new(true));
            window.add_events(gtk::gdk::EventMask::LEAVE_NOTIFY_MASK | gtk::gdk::EventMask::ENTER_NOTIFY_MASK);
            window.connect_leave_notify_event(move |w, ev| {
                if debug {
                    eprintln!("leave detail={:?} active={}", ev.detail(), w.is_active());
                }
                if ev.detail() != gtk::gdk::NotifyType::Inferior && (grabbing.replace(false) || w.is_active()) {
                    let w = w.clone();
                    // Not from inside the event of the surface being destroyed.
                    glib::idle_add_local_once(move || {
                        w.hide();
                        w.set_keyboard_mode(KeyboardMode::OnDemand);
                        w.show();
                    });
                }
                glib::Propagation::Proceed
            });
            if debug {
                let w = window.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
                    eprintln!("active={}", w.is_active());
                    glib::ControlFlow::Continue
                });
            }
        }
    } else {
        window.set_title(if panel_mode { "AndroLinx: phone" } else { "AndroLinx" });
        window.set_icon_name(Some("phone"));
        window.set_keep_above(true);
        window.set_position(gtk::WindowPosition::Center);
        window.set_resizable(false);
        if !panel_mode {
            // A ringing call or a pairing request should come to the front.
            window.set_type_hint(gtk::gdk::WindowTypeHint::Dialog);
        }
    }
    if layered {
        window.set_app_paintable(true);
        if let Some(visual) = gtk::prelude::WidgetExt::screen(&window).and_then(|s| s.rgba_visual()) {
            window.set_visual(Some(&visual));
        }
    } else {
        window.style_context().add_class("plain");
    }
    window.set_width_request(340);

    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
    if std::env::var_os("ANDROLINX_UI_BACKDROP").is_some() {
        root.style_context().add_class("backdrop");
    }
    window.add(&root);

    // Calls come first: with a call up, its controls are what is reached for.
    root.add(&list);
    let panel = panel_mode.then(phone::Panel::new);
    if let Some(p) = &panel {
        root.add(&p.root);
        let p = p.clone();
        window.connect_key_press_event(move |_, key| {
            if key.keyval() == gtk::gdk::keys::constants::Escape {
                gtk::main_quit();
            } else if let Some(c) = key.keyval().to_unicode() {
                p.typed(c);
            }
            glib::Propagation::Proceed
        });
    }

    {
        let last: Rc<RefCell<Value>> = Rc::new(RefCell::new(Value::Null));
        let timers: Timers = Rc::new(RefCell::new(Vec::new()));
        {
            let timers = timers.clone();
            glib::timeout_add_seconds_local(1, move || {
                for (l, title, since) in timers.borrow().iter() {
                    l.set_text(&format!("{title} · {}", elapsed(*since)));
                }
                glib::ControlFlow::Continue
            });
        }
        // Redraws from the last snapshot; quits when nothing is left to show.
        // "Reply" on a message card: the conversation in the panel, which
        // is this window or a new one.
        let open: Rc<dyn Fn(String)> = match &panel {
            Some(p) => {
                let p = p.clone();
                Rc::new(move |address: String| p.open_messages(&address))
            }
            None => Rc::new(|address: String| {
                if let Ok(me) = std::env::current_exe() {
                    let _ = std::process::Command::new(me).args(["phone", "messages", &address]).spawn();
                }
            }),
        };
        let layer = std::cell::Cell::new(Layer::Top);
        let draw: Redraw = {
            let (list, window, last) = (list.clone(), window.clone(), last.clone());
            Rc::new(move || {
                let cards = rebuild(&list, &last.borrow(), mode, &timers, &open);
                // A ringing call or a pairing request must be seen, also over a
                // full-screen window. Anything else (a call in progress, a
                // message, the panel) stays a layer lower, so that it does not
                // cover the tray's menu.
                let now_urgent = urgent(&last.borrow());
                let want = if now_urgent { Layer::Overlay } else { Layer::Top };
                if layer.replace(want) != want {
                    if layered {
                        window.set_layer(want);
                    } else if now_urgent {
                        // As near to "on top" as an ordinary window gets.
                        window.present();
                        window.set_urgency_hint(true);
                    } else {
                        window.set_urgency_hint(false);
                    }
                }
                if cards == 0 && !panel_mode {
                    gtk::main_quit();
                }
                // Shrink back after cards disappear.
                window.resize(340, 1);
            })
        };

        if !layered {
            // An ordinary window has a close button. Closing the panel ends
            // it; closing the popup puts away what it shows, as "Hide",
            // "Ignore" and "Dismiss" do, or the daemon would open it again.
            let last = last.clone();
            window.connect_delete_event(move |_, _| {
                if mode == Mode::Auto {
                    let st = last.borrow();
                    for c in st["calls"].as_array().into_iter().flatten().filter(|c| c["hidden"] != true) {
                        send_now(&json!({"cmd": "popup_hide", "peer": c["peer"], "id": c["id"]}));
                    }
                    for m in st["messages"].as_array().into_iter().flatten() {
                        send_now(&json!({"cmd": "sms_dismiss", "id": m["id"]}));
                    }
                }
                gtk::main_quit();
                glib::Propagation::Proceed
            });
        }
        let panel_for_state = panel.clone();
        rx.attach(None, move |msg| {
            let Some(line) = msg else {
                gtk::main_quit();
                return glib::ControlFlow::Break;
            };
            let Ok(st) = serde_json::from_str::<Value>(&line) else { return glib::ControlFlow::Continue };
            if st["ev"] != "state" {
                return glib::ControlFlow::Continue;
            }
            if let Some(p) = &panel_for_state {
                p.on_state(&st);
            }
            *last.borrow_mut() = st;
            draw();
            glib::ControlFlow::Continue
        });
    }

    window.show_all();
    if let Some(p) = &panel {
        if let Some(page) = std::env::args().nth(2) {
            p.show_page(&page);
            // `phone messages <number>` opens that conversation.
            if let (true, Some(address)) = (page == "messages", std::env::args().nth(3)) {
                p.open_messages(&address);
            }
        }
        p.focus();
    }
    gtk::main();
}

/// Takes the panel's lock. If a panel is already open it is closed instead
/// and this process exits, so the same command toggles the panel.
fn panel_lock() -> std::fs::File {
    use std::os::fd::AsRawFd;
    let path = socket_path().with_file_name("androlinx-phone.lock");
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).expect("open lock file");
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        if let Some(pid) = std::fs::read_to_string(&path).ok().and_then(|s| s.trim().parse::<i32>().ok()) {
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        std::process::exit(0);
    }
    let _ = file.set_len(0);
    let _ = (&file).write_all(std::process::id().to_string().as_bytes());
    file
}
