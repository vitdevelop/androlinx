//! The windows of AndroLinx: a popup for incoming calls, calls in progress,
//! arrived messages and pairing requests, and the phone panel.
//!
//! A layer-shell surface in the top right corner. The daemon starts the popup
//! when there is something to show and it exits when there is nothing left.
//! `androlinx-ui tray` is the launcher entry: tray icon, daemon, phone helper.
//! `androlinx-ui phone` is the phone panel: search, recent calls and messages,
//! contacts, clipboard history, keypad, and every call in progress, including
//! ones being taken on the phone itself. Running it again closes the panel
//! that is open.

mod cards;
mod icons;
mod messages;
mod numbers;
mod phone;
mod replies;
mod style;
mod tray;
mod widgets;

use std::{
    cell::Cell,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
    thread,
};

use gtk::prelude::*;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use serde_json::{json, Value};

/// How wide the popup and the panel are.
const WIDTH: i32 = 384;

pub(crate) fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ANDROLINX_SOCK") {
        return p.into();
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("androlinx.sock")
}

/// Sends a command and waits for the daemon's answer.
fn send_now(cmd: &Value) -> Option<Value> {
    let mut s = UnixStream::connect(socket_path()).ok()?;
    writeln!(s, "{cmd}").ok()?;
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply).ok()?;
    serde_json::from_str(&reply).ok()
}

/// What the thread that sends commands is told.
enum Order {
    /// A command, and who wants to know the answer.
    Command(Value, Option<glib::Sender<Value>>),
    /// Everything before this has been sent.
    Done(std::sync::mpsc::Sender<()>),
}

fn orders() -> &'static std::sync::mpsc::Sender<Order> {
    static ORDERS: std::sync::OnceLock<std::sync::mpsc::Sender<Order>> = std::sync::OnceLock::new();
    ORDERS.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for order in rx {
                match order {
                    Order::Command(cmd, tell) => {
                        let answer = send_now(&cmd);
                        if let Some(tx) = tell {
                            let _ = tx.send(answer.unwrap_or_else(no_answer));
                        }
                    }
                    Order::Done(tx) => drop(tx.send(())),
                }
            }
        });
        tx
    })
}

/// Sends a command, one after the other in the order they were given.
pub(crate) fn send(cmd: Value) {
    let _ = orders().send(Order::Command(cmd, None));
}

fn no_answer() -> Value {
    json!({"ok": false, "error": "the daemon did not answer"})
}

/// Like `send`; `done` gets the answer, in the main loop.
pub(crate) fn send_and(cmd: Value, done: impl FnOnce(Value) + 'static) {
    let _ = orders().send(Order::Command(cmd, Some(once(done))));
}

/// A way to call `done` in the main loop from another thread, once.
#[allow(deprecated)]
fn once(done: impl FnOnce(Value) + 'static) -> glib::Sender<Value> {
    let (tx, rx) = glib::MainContext::channel::<Value>(glib::Priority::DEFAULT);
    let mut done = Some(done);
    rx.attach(None, move |r| {
        if let Some(f) = done.take() {
            f(r);
        }
        glib::ControlFlow::Break
    });
    tx
}

/// Waits until the commands are sent, for example before the process ends.
pub(crate) fn finish_sending() {
    let (tx, rx) = std::sync::mpsc::channel();
    if orders().send(Order::Done(tx)).is_ok() {
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
    }
}

/// Sends a command; `done` gets the answer, in the main loop.
pub(crate) fn ask(cmd: Value, done: impl FnOnce(Value) + 'static) {
    let tx = once(done);
    thread::spawn(move || {
        let _ = tx.send(send_now(&cmd).unwrap_or_else(no_answer));
    });
}

/// Why a command failed, for people.
pub(crate) fn why(reply: &Value) -> String {
    match reply["error"].as_str().unwrap_or("failed") {
        "unknown command" => "restart the AndroLinx daemon to use this".to_string(),
        e => e.to_string(),
    }
}

fn main() {
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("tray") {
        tray::run();
    }
    // `dial` and `calls` were separate popups once; both are the panel now.
    let panel_mode = matches!(arg.as_deref(), Some("phone" | "dial" | "calls"));
    // One panel at a time; asking for it again closes the one that is open.
    // Asked for a certain conversation, it takes the place of that one.
    let _lock = panel_mode.then(|| panel_lock(std::env::args().nth(3).is_some()));
    if gtk::init().is_err() {
        if through_x11() {
            // No Xwayland after all: an ordinary Wayland window then.
            restart(false);
        }
        eprintln!("androlinx-ui: cannot open display");
        std::process::exit(1);
    }
    // Layered (always on top, in a corner, no title bar) where the desktop
    // offers wlr-layer-shell: wlroots-based compositors, KDE, COSMIC. GNOME and
    // X11 sessions do not. There the panel is an ordinary window, and the popup
    // an X11 one, on GNOME through Xwayland: a Wayland window could not appear
    // without taking the keyboard from what is being typed.
    let layered = gtk_layer_shell::is_supported();
    let on_wayland = gtk::gdk::Display::default().is_some_and(|d| d.backend().is_wayland());
    if !panel_mode && !layered && on_wayland && std::env::var_os("DISPLAY").is_some() && std::env::var_os(X11).is_none() {
        restart(true);
    }
    let corner = !panel_mode && !layered && !on_wayland;

    let stream = match UnixStream::connect(socket_path()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("androlinx-ui: daemon is not running: {e}");
            std::process::exit(1);
        }
    };
    let mut w = stream.try_clone().expect("clone socket");
    let _ = writeln!(w, "{}", json!({"cmd": "subscribe", "ui": !panel_mode || layered, "panel": panel_mode && layered}));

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

    style::install();

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    if layered {
        window.init_layer_shell();
        window.set_namespace("androlinx");
        // Above ordinary windows, but under the menus of a bar or tray; raised
        // over everything only while something needs an answer (see `cards::urgent`).
        window.set_layer(Layer::Top);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_layer_shell_margin(Edge::Top, 12);
        window.set_layer_shell_margin(Edge::Right, 12);
        // The panel takes the keyboard when it opens, so a number can be typed
        // at once. A compositor may leave the keyboard with such a surface for as
        // long as it exists, so when the pointer leaves, the surface is replaced
        // by one that only gets the keyboard when clicked: the window that had
        // the focus before has it again.
        window.set_keyboard_mode(if panel_mode { KeyboardMode::Exclusive } else { KeyboardMode::None });
        if panel_mode {
            let debug = std::env::var_os("ANDROLINX_DEBUG").is_some();
            let grabbing = Rc::new(Cell::new(true));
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
        window.set_resizable(false);
        if corner {
            // Like the notifications of the desktop: on top, on every
            // workspace, in no window list, and the keyboard stays where it is
            // until the popup is clicked.
            window.set_type_hint(gtk::gdk::WindowTypeHint::Notification);
            window.set_decorated(false);
            window.set_skip_taskbar_hint(true);
            window.set_skip_pager_hint(true);
            window.set_focus_on_map(false);
            window.stick();
            window.connect_size_allocate(|w, size| {
                let Some(monitor) = w.display().primary_monitor().or_else(|| w.display().monitor(0)) else { return };
                let area = monitor.workarea();
                w.move_(area.x() + area.width() - size.width() - 12, area.y() + 12);
            });
        } else {
            window.set_position(gtk::WindowPosition::Center);
            if !panel_mode {
                // A ringing call or a pairing request should come to the front.
                window.set_type_hint(gtk::gdk::WindowTypeHint::Dialog);
            }
        }
    }
    if layered || corner {
        window.style_context().add_class("al-clear");
        window.set_app_paintable(true);
        if let Some(visual) = gtk::prelude::WidgetExt::screen(&window).and_then(|s| s.rgba_visual()) {
            window.set_visual(Some(&visual));
        }
    } else {
        window.style_context().add_class("al-plain");
    }
    window.set_width_request(WIDTH);

    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.style_context().add_class("al");
    if std::env::var_os("ANDROLINX_UI_BACKDROP").is_some() {
        root.style_context().add_class("backdrop");
    }
    window.add(&root);

    // From the popup, a conversation opens in the panel; the popup then makes
    // way for it (see "panel" below).
    // Without layers the popup is there beside the panel, with its own ways to
    // put the call away.
    let cards = cards::Cards::new(panel_mode, !panel_mode || layered, |address: &str, peer: &str| {
        if let Ok(me) = std::env::current_exe() {
            let mut c = std::process::Command::new(me);
            if through_x11() {
                // Only the popup needs that.
                c.env_remove("GDK_BACKEND").env_remove(X11);
            }
            // Also without an address it is given: a panel that is open already
            // is then replaced, not closed.
            c.args(["phone", "messages", address, peer]);
            let _ = c.spawn();
        }
    });
    // Calls come first: with a call up, its controls are what is reached for.
    root.add(&cards.list);
    let panel = panel_mode.then(|| phone::Panel::new(cards.clone(), layered));
    if let Some(p) = &panel {
        root.add(&p.root);
        let p = p.clone();
        let q = p.clone();
        window.connect_is_active_notify(move |_| q.read_here());
        let q = p.clone();
        gtk::gdk::Event::set_handler(Some(move |e: &mut gtk::gdk::Event| {
            use gtk::gdk::EventType::{ButtonPress, KeyPress, MotionNotify, Scroll, TouchBegin};
            if matches!(e.event_type(), ButtonPress | KeyPress | MotionNotify | Scroll | TouchBegin) {
                q.attend();
            }
            gtk::main_do_event(e);
        }));
        window.connect_key_press_event(move |_, key| if p.key_pressed(key) { glib::Propagation::Stop } else { glib::Propagation::Proceed });
    }

    // The popup never takes the keyboard by itself, so that a message that
    // arrives does not catch what is typed elsewhere, also when it appears
    // under the pointer. It asks for it when the pointer is moved in the reply
    // field, so that a click there gives it the keyboard. KDE gives it at once
    // when it is asked, without a click: there the click itself has to ask.
    // (Tried on Sway, Hyprland, niri, labwc, river, Wayfire, KDE and COSMIC.)
    let on_click = layered && is_kde();
    let clicked = Rc::new(Cell::new(false));
    let keyboard: Rc<dyn Fn()> = {
        let (window, cards, clicked, asked) = (window.clone(), Rc::downgrade(&cards), clicked.clone(), Cell::new(false));
        Rc::new(move || {
            let Some(cards) = cards.upgrade().filter(|_| layered && !panel_mode) else { return };
            let (field, typing) = cards.reply_field();
            let want = field && (typing || clicked.get() || (!on_click && cards.in_field()));
            if asked.replace(want) != want {
                window.set_keyboard_mode(if want { KeyboardMode::OnDemand } else { KeyboardMode::None });
            }
        })
    };
    {
        let (k, clicked) = (keyboard.clone(), clicked.clone());
        cards.connect_pressed(move |click| {
            if click {
                clicked.set(true);
            }
            k();
        });
    }
    if layered && !panel_mode {
        window.add_events(gtk::gdk::EventMask::LEAVE_NOTIFY_MASK);
        let k = keyboard.clone();
        window.connect_leave_notify_event(move |_, ev| {
            if ev.detail() != gtk::gdk::NotifyType::Inferior {
                clicked.set(false);
                k();
            }
            glib::Propagation::Proceed
        });
    }

    {
        let (window, cards_state) = (window.clone(), Rc::downgrade(&cards));
        let layer = Cell::new(Layer::Top);
        let resized = panel.clone();
        let content = root.clone();
        cards.connect_changed(move |shown| {
            keyboard();
            // A ringing call or a pairing request must be seen, also over a
            // full-screen window. Anything else (a call in progress, a
            // message, the panel) stays a layer lower, so that it does not
            // cover the tray's menu.
            let now_urgent = cards_state.upgrade().is_some_and(|c| cards::urgent(&c.state()));
            let want = if now_urgent { Layer::Overlay } else { Layer::Top };
            if layer.replace(want) != want {
                if layered {
                    window.set_layer(want);
                } else if corner {
                    // On top already.
                } else if now_urgent {
                    // As near to "on top" as an ordinary window gets.
                    window.present();
                    window.set_urgency_hint(true);
                } else {
                    window.set_urgency_hint(false);
                }
            }
            if shown == 0 && !panel_mode {
                gtk::main_quit();
            }
            if let Some(p) = &resized {
                p.fit();
            }
            // As high as the cards need, also lower than before.
            window.resize(WIDTH, content.preferred_height_for_width(WIDTH).1.max(1));
            if shown > 0 && !window.is_visible() {
                window.show();
            }
        });
    }

    if !layered {
        // An ordinary window has a close button. Closing the panel ends it;
        // closing the popup puts away what it shows, as "Hide", "Ignore" and
        // "Dismiss" do, or the daemon would open it again.
        let cards = cards.clone();
        window.connect_delete_event(move |_, _| {
            if !panel_mode {
                for cmd in cards.dismissals() {
                    send_now(&cmd);
                }
            }
            gtk::main_quit();
            glib::Propagation::Proceed
        });
    }
    {
        let panel = panel.clone();
        rx.attach(None, move |msg| {
            let Some(line) = msg else {
                gtk::main_quit();
                return glib::ControlFlow::Break;
            };
            let Ok(st) = serde_json::from_str::<Value>(&line) else { return glib::ControlFlow::Continue };
            if st["ev"] != "state" {
                return glib::ControlFlow::Continue;
            }
            if !panel_mode && st["panel"] == true {
                // The panel sits in the same corner and shows the calls and
                // messages too. When it is closed the daemon starts the popup
                // again; what was typed here is with the daemon.
                gtk::main_quit();
                return glib::ControlFlow::Break;
            }
            cards.update(st.clone());
            if let Some(p) = &panel {
                p.on_state(&st);
            }
            glib::ControlFlow::Continue
        });
    }

    // The popup appears with its first card. An empty window that is painted
    // before that is never painted again: the compositor does not ask for the
    // next picture of a window without content, and GTK waits for that. The
    // controls of a call would stay invisible.
    root.show_all();
    if panel_mode {
        window.show();
    }
    if let Some(p) = &panel {
        if let Some(page) = std::env::args().nth(2) {
            p.show_page(&page);
            // `phone messages <number> [<phone>]` opens that conversation.
            if let (true, Some(address)) = (page == "messages", std::env::args().nth(3)) {
                p.open_messages(&address, std::env::args().nth(4).filter(|p| !p.is_empty()).as_deref());
            }
        }
        p.focus();
    }
    // The tray and a second start of the panel close it this way.
    glib::unix_signal_add_local(libc::SIGTERM, || {
        gtk::main_quit();
        glib::ControlFlow::Break
    });
    gtk::main();
    finish_sending();
}

/// Whether KDE's compositor shows this window. It is asked itself: the
/// environment does not always tell, for example a daemon started by systemd.
fn is_kde() -> bool {
    use glib::translate::ToGlibPtr;
    extern "C" {
        fn gdk_wayland_display_query_registry(display: *mut gtk::gdk::ffi::GdkDisplay, global: *const std::ffi::c_char) -> glib::ffi::gboolean;
    }
    let Some(display) = gtk::gdk::Display::default().filter(|d| d.backend().is_wayland()) else { return false };
    // Safety: a Wayland display, as the function wants it, and a C string.
    unsafe { gdk_wayland_display_query_registry(display.to_glib_none().0, c"org_kde_plasma_shell".as_ptr()) != glib::ffi::GFALSE }
}

/// Set in the popup's environment once it was decided whether it goes through
/// Xwayland: "yes" or "no".
const X11: &str = "ANDROLINX_UI_X11";

fn through_x11() -> bool {
    std::env::var_os(X11).is_some_and(|v| v == "yes")
}

/// Starts this program anew in the same process, on X11 or not: GTK chooses
/// only once. Returns when that is not possible.
fn restart(x11: bool) {
    use std::os::unix::process::CommandExt;
    let Ok(me) = std::env::current_exe() else { return };
    let mut c = std::process::Command::new(me);
    c.args(std::env::args_os().skip(1)).env(X11, if x11 { "yes" } else { "no" });
    if x11 {
        c.env("GDK_BACKEND", "x11");
    } else {
        c.env_remove("GDK_BACKEND");
    }
    eprintln!("androlinx-ui: {}", c.exec());
}

/// Takes the panel's lock. If a panel is already open it is closed instead
/// and this process exits, so the same command toggles the panel.
fn panel_lock(replace: bool) -> std::fs::File {
    use std::os::fd::AsRawFd;
    let path = socket_path().with_file_name("androlinx-phone.lock");
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).expect("open lock file");
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        if let Some(pid) = std::fs::read_to_string(&path).ok().and_then(|s| s.trim().parse::<i32>().ok()) {
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        if !replace {
            std::process::exit(0);
        }
        // Waits for the other one to end.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            if std::time::Instant::now() > until {
                std::process::exit(1);
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    let _ = file.set_len(0);
    let _ = (&file).write_all(std::process::id().to_string().as_bytes());
    file
}
