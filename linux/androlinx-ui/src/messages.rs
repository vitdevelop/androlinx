//! The "Messages" page of the phone panel: the phone's text message
//! conversations, one conversation, and a field to answer through the phone.

use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    rc::Rc,
    thread,
};

use gtk::prelude::*;
use serde_json::{json, Value};

use crate::{label, socket_path};

enum Reply {
    Threads(Value),
    Thread(String, Value),
    Sent(Value),
}

struct Thread {
    id: String,
    address: String,
    name: String,
    haystack: String,
}

struct Inner {
    pages: gtk::Stack,
    list: gtk::ListBox,
    note: gtk::Label,
    rows: RefCell<Vec<Thread>>,
    needle: RefCell<String>,
    title: gtk::Label,
    bubbles: gtk::Box,
    scroll: gtk::ScrolledWindow,
    compose: gtk::Entry,
    send: gtk::Button,
    status: gtk::Label,
    /// The open conversation: thread id (empty for a new one), number, name.
    open: RefCell<Option<(String, String, String)>>,
    loaded: Cell<bool>,
    #[allow(deprecated)]
    results: glib::Sender<Reply>,
}

#[derive(Clone)]
pub struct Messages {
    pub root: gtk::Box,
    inner: Rc<Inner>,
}

fn ask(cmd: Value) -> Value {
    UnixStream::connect(socket_path())
        .ok()
        .and_then(|mut s| {
            writeln!(s, "{cmd}").ok()?;
            let mut line = String::new();
            BufReader::new(s).read_line(&mut line).ok()?;
            serde_json::from_str::<Value>(&line).ok()
        })
        .unwrap_or_else(|| json!({"ok": false, "error": "the daemon did not answer"}))
}

fn digits(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

fn when(ms: i64) -> String {
    let (Ok(t), Ok(now)) = (glib::DateTime::from_unix_local(ms / 1000), glib::DateTime::now_local()) else { return String::new() };
    let same_day = t.year() == now.year() && t.day_of_year() == now.day_of_year();
    t.format(if same_day { "%H:%M" } else { "%e %b %H:%M" }).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn why(reply: &Value) -> String {
    match reply["error"].as_str().unwrap_or("failed") {
        "unknown command" => "Restart the AndroLinx daemon to use this.".to_string(),
        e => e.to_string(),
    }
}

impl Inner {
    fn request(&self, cmd: Value, wrap: impl FnOnce(Value) -> Reply + Send + 'static) {
        let tx = self.results.clone();
        thread::spawn(move || {
            let _ = tx.send(wrap(ask(cmd)));
        });
    }

    fn load(&self) {
        self.request(json!({"cmd": "sms_threads"}), Reply::Threads);
    }

    fn load_thread(&self) {
        let Some((id, _, _)) = self.open.borrow().clone() else { return };
        if id.is_empty() {
            return;
        }
        let tag = id.clone();
        self.request(json!({"cmd": "sms_thread", "arg": id}), move |r| Reply::Thread(tag, r));
    }

    fn show_threads(&self, reply: &Value) {
        if reply["ok"] != true {
            // Keep what is already listed; only say why it is not fresh.
            self.note.set_text(&format!("Not loaded: {}", why(reply)));
            self.note.show();
            return;
        }
        self.loaded.set(true);
        for child in self.list.children() {
            self.list.remove(&child);
        }
        let empty = Vec::new();
        let items = reply["list"].as_array().unwrap_or(&empty);
        let mut rows = Vec::new();
        for t in items {
            let address = t["address"].as_str().unwrap_or("").to_string();
            let name = t["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&address).to_string();
            let text = t["text"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
            let unread = t["unread"].as_u64().unwrap_or(0) > 0;
            // The time first: a long text is cut off at the end of the line.
            let sub = format!("{} · {}{}", when(t["time"].as_i64().unwrap_or(0)), if t["out"] == true { "You: " } else { "" }, text);
            let r = crate::phone::row(&name, &sub, unread.then_some(("●", "in")));
            self.list.add(&r);
            rows.push(Thread { id: t["thread"].as_str().unwrap_or("").to_string(), haystack: format!("{} {}", name.to_lowercase(), address), address, name });
        }
        if rows.is_empty() {
            self.note.set_text("No text messages on the phone.");
            self.note.show();
        } else {
            self.note.hide();
        }
        *self.rows.borrow_mut() = rows;
        self.list.show_all();
        self.list.invalidate_filter();
        // A conversation opened by number may have got its thread by now.
        let pending = self.open.borrow().clone().filter(|o| o.0.is_empty());
        if let Some((_, address, _)) = pending {
            if let Some((id, name)) = self.find(&address) {
                self.title.set_text(&if name == address { address.clone() } else { format!("{name} · {address}") });
                *self.open.borrow_mut() = Some((id, address, name));
                self.load_thread();
            }
        }
    }

    /// The conversation with a number, if the phone has one.
    fn find(&self, address: &str) -> Option<(String, String)> {
        let want = digits(address);
        self.rows
            .borrow()
            .iter()
            .find(|t| t.address == address || (want.len() >= 6 && digits(&t.address).ends_with(&want)))
            .map(|t| (t.id.clone(), t.name.clone()))
    }

    fn show_thread(&self, reply: &Value) {
        for child in self.bubbles.children() {
            self.bubbles.remove(&child);
        }
        if reply["ok"] != true {
            self.bubbles.add(&label(&format!("Not loaded: {}", why(reply)), "sub"));
            self.bubbles.show_all();
            return;
        }
        let empty = Vec::new();
        for m in reply["list"].as_array().unwrap_or(&empty) {
            let out = m["out"] == true;
            let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
            b.style_context().add_class(if out { "bubble-out" } else { "bubble-in" });
            let text = label(m["text"].as_str().unwrap_or(""), "msg");
            text.set_selectable(true);
            text.set_can_focus(false);
            text.set_max_width_chars(30);
            let failed = if m["failed"] == true { "Not sent · " } else { "" };
            let time = label(&format!("{failed}{}", when(m["time"].as_i64().unwrap_or(0))), "msgtime");
            b.add(&text);
            b.add(&time);
            b.set_halign(if out { gtk::Align::End } else { gtk::Align::Start });
            self.bubbles.add(&b);
        }
        self.bubbles.show_all();
        // To the newest message, once the list has its new height.
        let scroll = self.scroll.clone();
        glib::idle_add_local_once(move || {
            let a = scroll.vadjustment();
            a.set_value(a.upper() - a.page_size());
        });
    }

    fn open(&self, id: &str, address: &str, name: &str) {
        *self.open.borrow_mut() = Some((id.to_string(), address.to_string(), name.to_string()));
        self.title.set_text(&if name == address || name.is_empty() { address.to_string() } else { format!("{name} · {address}") });
        for child in self.bubbles.children() {
            self.bubbles.remove(&child);
        }
        self.status.set_text("");
        self.pages.set_visible_child_name("thread");
        self.compose.grab_focus();
        if id.is_empty() {
            self.bubbles.add(&label("No messages with this number yet.", "sub"));
            self.bubbles.show_all();
        } else {
            self.load_thread();
        }
        // Reading it here is reading it: the popup card can go.
        crate::send(json!({"cmd": "sms_dismiss", "address": address}));
    }

    fn submit(&self) {
        let text = self.compose.text().trim().to_string();
        let Some((_, address, _)) = self.open.borrow().clone() else { return };
        if text.is_empty() {
            return;
        }
        self.compose.set_sensitive(false);
        self.send.set_sensitive(false);
        self.status.set_text("Sending…");
        self.request(json!({"cmd": "sms_send", "to": address, "text": text}), Reply::Sent);
    }
}

impl Messages {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let pages = gtk::Stack::new();
        pages.set_vhomogeneous(false);

        // The conversations.
        let first = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let note = label("Loading…", "sub");
        let (sw, list) = crate::phone::list();
        first.add(&note);
        first.add(&sw);
        pages.add_named(&first, "list");

        // One conversation.
        let second = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let back = gtk::Button::with_label("‹ Back");
        back.set_can_focus(false);
        let title = label("", "rowtitle");
        title.set_line_wrap(false);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_hexpand(true);
        head.add(&back);
        head.add(&title);
        second.add(&head);
        let bubbles = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(250);
        scroll.set_max_content_height(250);
        scroll.add(&bubbles);
        second.add(&scroll);
        let status = label("", "sub");
        second.add(&status);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let compose = gtk::Entry::new();
        compose.set_placeholder_text(Some("Text message"));
        compose.set_hexpand(true);
        let send = gtk::Button::with_label("Send");
        send.style_context().add_class("good");
        send.set_can_focus(false);
        line.add(&compose);
        line.add(&send);
        second.add(&line);
        pages.add_named(&second, "thread");
        root.add(&pages);

        #[allow(deprecated)]
        let (results, rx) = glib::MainContext::channel::<Reply>(glib::Priority::DEFAULT);
        let inner = Rc::new(Inner {
            pages: pages.clone(),
            list: list.clone(),
            note,
            rows: RefCell::new(Vec::new()),
            needle: RefCell::new(String::new()),
            title,
            bubbles,
            scroll,
            compose: compose.clone(),
            send: send.clone(),
            status,
            open: RefCell::new(None),
            loaded: Cell::new(false),
            results,
        });
        {
            let i = inner.clone();
            rx.attach(None, move |reply| {
                match reply {
                    Reply::Threads(r) => i.show_threads(&r),
                    Reply::Thread(id, r) => {
                        if i.open.borrow().as_ref().is_some_and(|o| o.0 == id) {
                            i.show_thread(&r);
                        }
                    }
                    Reply::Sent(r) => {
                        i.compose.set_sensitive(true);
                        i.send.set_sensitive(true);
                        if r["ok"] == true {
                            i.compose.set_text("");
                            i.status.set_text("");
                            // The phone stores it a moment after sending.
                            let j = i.clone();
                            glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
                                j.load();
                                j.load_thread();
                            });
                        } else {
                            i.status.set_text(&format!("Not sent: {}", why(&r)));
                        }
                        i.compose.grab_focus();
                    }
                }
                glib::ControlFlow::Continue
            });
        }
        {
            let i = inner.clone();
            list.set_filter_func(Some(Box::new(move |r: &gtk::ListBoxRow| {
                let needle = i.needle.borrow();
                needle.is_empty() || i.rows.borrow().get(r.index() as usize).is_none_or(|t| t.haystack.contains(needle.as_str()))
            })));
            let i = inner.clone();
            list.connect_row_activated(move |_, r| {
                let hit = i.rows.borrow().get(r.index() as usize).map(|t| (t.id.clone(), t.address.clone(), t.name.clone()));
                if let Some((id, address, name)) = hit {
                    i.open(&id, &address, &name);
                }
            });
            let i = inner.clone();
            back.connect_clicked(move |_| {
                *i.open.borrow_mut() = None;
                i.pages.set_visible_child_name("list");
            });
            let i = inner.clone();
            send.connect_clicked(move |_| i.submit());
            let i = inner.clone();
            compose.connect_activate(move |_| i.submit());
        }
        Messages { root, inner }
    }

    pub fn loaded(&self) -> bool {
        self.inner.loaded.get()
    }

    /// Reads the conversations (and the open one) from the phone again.
    pub fn load(&self) {
        self.inner.load();
        self.inner.load_thread();
    }

    /// Shows only the conversations matching what is typed in the panel's field.
    pub fn filter(&self, needle: &str) {
        *self.inner.needle.borrow_mut() = needle.trim().to_lowercase();
        self.inner.list.invalidate_filter();
    }

    /// Opens the conversation with a number; a new one if there is none yet.
    /// Returns false when `text` is not a number and matches no conversation.
    pub fn open_address(&self, text: &str) -> bool {
        let i = &self.inner;
        let needle = text.trim().to_lowercase();
        let by_name = i.rows.borrow().iter().find(|t| t.haystack.contains(&needle)).map(|t| (t.id.clone(), t.address.clone(), t.name.clone()));
        if let Some((id, name)) = i.find(text.trim()) {
            i.open(&id, text.trim(), &name);
        } else if !needle.chars().any(char::is_alphabetic) && !digits(&needle).is_empty() {
            i.open("", text.trim(), text.trim());
            // Its thread, if the list was not loaded yet.
            i.load();
        } else if let Some((id, address, name)) = by_name {
            i.open(&id, &address, &name);
        } else {
            return false;
        }
        true
    }
}
