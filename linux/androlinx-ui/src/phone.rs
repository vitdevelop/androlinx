//! The phone panel (`androlinx-ui phone`): keypad, contacts and recent calls
//! of the paired phone. Calls in progress are listed under it by `main`.

use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    rc::Rc,
    thread,
};

use gtk::prelude::*;
use serde_json::{json, Value};

use crate::{label, send, socket_path};

/// One dialable line in a list: what the search matches, and the number.
struct Entry {
    haystack: String,
    number: String,
}

struct Inner {
    entry: gtk::Entry,
    stack: gtk::Stack,
    contacts: gtk::ListBox,
    recents: gtk::ListBox,
    contact_rows: RefCell<Vec<Entry>>,
    recent_rows: RefCell<Vec<Entry>>,
    contacts_note: gtk::Label,
    banner: gtk::Label,
    recents_note: gtk::Label,
    messages: crate::messages::Messages,
    /// Arrived text messages seen in the last snapshot.
    inbox: Cell<usize>,
    /// The current call's audio is here, so keys can be sent as tones.
    tones: Cell<bool>,
    had_calls: Cell<bool>,
    loaded: Cell<bool>,
    loading: Cell<bool>,
    #[allow(deprecated)]
    results: glib::Sender<(&'static str, Value)>,
}

#[derive(Clone)]
pub struct Panel {
    pub root: gtk::Box,
    inner: Rc<Inner>,
}

fn dialable(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_digit() || "+*#".contains(*c)).collect()
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Whether a list line matches what was typed: by name, or by number when
/// digits were typed.
fn matches(e: &Entry, needle: &str) -> bool {
    if needle.is_empty() || e.haystack.contains(needle) {
        return true;
    }
    let d = digits(needle);
    !d.is_empty() && d.len() == needle.chars().filter(|c| !c.is_whitespace() && !"+-()".contains(*c)).count() && digits(&e.number).contains(&d)
}

pub(crate) fn row(title: &str, sub: &str, mark: Option<(&str, &str)>) -> gtk::ListBoxRow {
    let r = gtk::ListBoxRow::new();
    r.set_can_focus(false);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    if let Some((glyph, class)) = mark {
        let g = gtk::Label::new(Some(glyph));
        g.style_context().add_class(class);
        g.set_width_chars(2);
        line.add(&g);
    }
    let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let t = label(title, "rowtitle");
    t.set_line_wrap(false);
    t.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let s = label(sub, "sub");
    s.set_line_wrap(false);
    s.set_ellipsize(gtk::pango::EllipsizeMode::End);
    text.add(&t);
    text.add(&s);
    line.add(&text);
    r.add(&line);
    r
}

pub(crate) fn list() -> (gtk::ScrolledWindow, gtk::ListBox) {
    let l = gtk::ListBox::new();
    l.set_can_focus(false);
    l.set_selection_mode(gtk::SelectionMode::None);
    l.set_activate_on_single_click(true);
    let sw = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    sw.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    sw.set_min_content_height(330);
    sw.set_max_content_height(330);
    sw.add(&l);
    (sw, l)
}

fn when(ms: i64) -> String {
    let (Ok(t), Ok(now)) = (glib::DateTime::from_unix_local(ms / 1000), glib::DateTime::now_local()) else { return String::new() };
    let same_day = t.year() == now.year() && t.day_of_year() == now.day_of_year();
    t.format(if same_day { "%H:%M" } else { "%e %b %H:%M" }).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn duration(secs: i64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

impl Inner {
    fn fetch(&self, what: &'static str) {
        let tx = self.results.clone();
        thread::spawn(move || {
            let reply = UnixStream::connect(socket_path()).ok().and_then(|mut s| {
                writeln!(s, "{}", json!({"cmd": what})).ok()?;
                let mut line = String::new();
                BufReader::new(s).read_line(&mut line).ok()?;
                serde_json::from_str::<Value>(&line).ok()
            });
            let _ = tx.send((what, reply.unwrap_or_else(|| json!({"ok": false, "error": "the daemon did not answer"}))));
        });
    }

    fn load(&self) {
        if !self.loading.replace(true) {
            self.fetch("contacts");
            self.fetch("call_log");
        }
    }

    fn dial(&self, number: &str) {
        let number = dialable(number);
        if number.is_empty() {
            return;
        }
        send(json!({"cmd": "call", "action": "dial", "number": number}));
        self.entry.set_text("");
        // The keypad is what a call needs next (menus, extensions).
        self.stack.set_visible_child_name("keypad");
    }

    /// Enter in the field: a number is dialed as typed, a name calls the
    /// first contact it matches.
    fn submit(&self) {
        let text = self.entry.text().to_string();
        let needle = text.trim().to_lowercase();
        if needle.is_empty() {
            return;
        }
        // On the messages page the field names who to write to.
        if self.stack.visible_child_name().as_deref() == Some("messages") {
            if self.messages.open_address(&text) {
                self.entry.set_text("");
            }
            return;
        }
        if !needle.chars().any(char::is_alphabetic) {
            return self.dial(&text);
        }
        let hit = self.contact_rows.borrow().iter().find(|e| matches(e, &needle)).map(|e| e.number.clone());
        if let Some(n) = hit {
            self.dial(&n);
        }
    }

    fn key(&self, k: char) {
        if self.tones.get() && k != '+' {
            send(json!({"cmd": "dtmf", "digits": k.to_string()}));
        }
        let mut t = self.entry.text().to_string();
        t.push(k);
        self.entry.set_text(&t);
        self.entry.set_position(-1);
    }

    fn fill(&self, what: &str, reply: &Value) {
        let (list, rows, note) = if what == "contacts" {
            (&self.contacts, &self.contact_rows, &self.contacts_note)
        } else {
            (&self.recents, &self.recent_rows, &self.recents_note)
        };
        if reply["ok"] != true {
            let why = reply["error"].as_str().unwrap_or("failed");
            // Keep what is already listed; only say why it is not fresh.
            note.set_text(&if why == "unknown command" { "Restart the AndroLinx daemon to use this.".to_string() } else { format!("Not loaded: {why}") });
            note.show();
            return;
        }
        for child in list.children() {
            list.remove(&child);
        }
        let empty = Vec::new();
        let items = reply["list"].as_array().unwrap_or(&empty);
        let mut out = Vec::new();
        if what == "contacts" {
            let mut sorted: Vec<&Value> = items.iter().collect();
            sorted.sort_by_key(|c| c["starred"] != true);
            for c in sorted {
                let name = c["name"].as_str().unwrap_or("");
                for n in c["numbers"].as_array().unwrap_or(&empty) {
                    let number = n["n"].as_str().unwrap_or("");
                    let kind = n["type"].as_str().unwrap_or("");
                    let sub = if kind.is_empty() { number.to_string() } else { format!("{number} · {kind}") };
                    list.add(&row(name, &sub, (c["starred"] == true).then_some(("★", "star"))));
                    out.push(Entry { haystack: name.to_lowercase(), number: number.to_string() });
                }
            }
        } else {
            for c in items {
                let number = c["number"].as_str().unwrap_or("");
                let name = c["name"].as_str().unwrap_or("");
                let title = if !name.is_empty() {
                    name
                } else if !number.is_empty() {
                    number
                } else {
                    "Unknown number"
                };
                let secs = c["duration"].as_i64().unwrap_or(0);
                let (mark, kind) = match c["type"].as_str().unwrap_or("") {
                    "in" => (("↙", "in"), "incoming"),
                    "out" => (("↗", "out"), "outgoing"),
                    "missed" => (("↙", "missed"), "missed"),
                    "rejected" => (("✕", "missed"), "declined"),
                    "blocked" => (("✕", "sub"), "blocked"),
                    "voicemail" => (("✉", "sub"), "voicemail"),
                    _ => (("·", "sub"), "call"),
                };
                let mut sub = format!("{kind} · {}", when(c["time"].as_i64().unwrap_or(0)));
                if secs > 0 {
                    sub.push_str(&format!(" · {}", duration(secs)));
                }
                if !name.is_empty() && !number.is_empty() {
                    sub = format!("{number} · {sub}");
                }
                list.add(&row(title, &sub, Some(mark)));
                out.push(Entry { haystack: name.to_lowercase(), number: number.to_string() });
            }
        }
        if out.is_empty() {
            note.set_text(if what == "contacts" { "No contacts with phone numbers." } else { "No calls yet." });
            note.show();
        } else {
            note.hide();
        }
        *rows.borrow_mut() = out;
        list.show_all();
        list.invalidate_filter();
    }
}

impl Panel {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.style_context().add_class("card");

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let stack = gtk::Stack::new();
        // Each page is as tall as it needs, not as tall as the longest list.
        stack.set_vhomogeneous(false);
        let switcher = gtk::StackSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_homogeneous(true);
        switcher.set_hexpand(true);
        let close = gtk::Button::with_label("✕");
        close.set_can_focus(false);
        close.connect_clicked(|_| gtk::main_quit());
        head.add(&switcher);
        head.add(&close);
        root.add(&head);

        // Says why the panel cannot do its job, when it cannot.
        let banner = label("", "banner");
        banner.set_no_show_all(true);
        root.add(&banner);

        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("Number or name"));
        root.add(&entry);

        // Keypad.
        let pad = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let grid = gtk::Grid::new();
        grid.set_row_spacing(10);
        grid.set_column_spacing(10);
        grid.set_column_homogeneous(true);
        let keys: Vec<gtk::Button> = "123456789*0#"
            .chars()
            .enumerate()
            .map(|(i, k)| {
                let b = gtk::Button::with_label(&k.to_string());
                b.style_context().add_class("key");
                b.set_can_focus(false);
                grid.attach(&b, (i % 3) as i32, (i / 3) as i32, 1, 1);
                b
            })
            .collect();
        let plus = gtk::Button::with_label("+");
        let call = gtk::Button::with_label("Call");
        let back = gtk::Button::with_label("⌫");
        for (i, b) in [&plus, &call, &back].into_iter().enumerate() {
            b.set_can_focus(false);
            b.style_context().add_class("key");
            grid.attach(b, i as i32, 4, 1, 1);
        }
        call.style_context().add_class("good");
        pad.add(&grid);
        stack.add_titled(&pad, "keypad", "Keypad");

        // Contacts and recent calls.
        let page = |name: &str, title: &str| {
            let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let note = label("Loading…", "sub");
            let (sw, l) = list();
            b.add(&note);
            b.add(&sw);
            stack.add_titled(&b, name, title);
            (l, note)
        };
        let (contacts, contacts_note) = page("contacts", "Contacts");
        let (recents, recents_note) = page("recents", "Recents");
        let messages = crate::messages::Messages::new();
        stack.add_titled(&messages.root, "messages", "Messages");
        root.add(&stack);

        #[allow(deprecated)]
        let (results, rx) = glib::MainContext::channel::<(&'static str, Value)>(glib::Priority::DEFAULT);
        let inner = Rc::new(Inner {
            entry: entry.clone(),
            stack: stack.clone(),
            contacts: contacts.clone(),
            recents: recents.clone(),
            contact_rows: RefCell::new(Vec::new()),
            recent_rows: RefCell::new(Vec::new()),
            contacts_note,
            recents_note,
            messages,
            inbox: Cell::new(0),
            banner,
            tones: Cell::new(false),
            had_calls: Cell::new(false),
            loaded: Cell::new(false),
            loading: Cell::new(false),
            results,
        });

        {
            let i = inner.clone();
            rx.attach(None, move |(what, reply)| {
                if what == "call_log" {
                    i.loading.set(false);
                    i.loaded.set(reply["ok"] == true);
                }
                i.fill(what, &reply);
                glib::ControlFlow::Continue
            });
        }
        for (b, k) in keys.iter().zip("123456789*0#".chars()) {
            let i = inner.clone();
            b.connect_clicked(move |_| i.key(k));
        }
        {
            let i = inner.clone();
            plus.connect_clicked(move |_| i.key('+'));
            let i = inner.clone();
            call.connect_clicked(move |_| i.submit());
            let i = inner.clone();
            entry.connect_activate(move |_| i.submit());
            let e = entry.clone();
            back.connect_clicked(move |_| {
                let mut t = e.text().to_string();
                t.pop();
                e.set_text(&t);
                e.set_position(-1);
            });
        }
        for (list, rows) in [(&contacts, true), (&recents, false)] {
            let i = inner.clone();
            list.set_filter_func(Some(Box::new(move |r: &gtk::ListBoxRow| {
                let needle = i.entry.text().trim().to_lowercase();
                let rows = if rows { i.contact_rows.borrow() } else { i.recent_rows.borrow() };
                rows.get(r.index() as usize).is_none_or(|e| matches(e, &needle))
            })));
            let i = inner.clone();
            list.connect_row_activated(move |_, r| {
                let number = {
                    let rows = if rows { i.contact_rows.borrow() } else { i.recent_rows.borrow() };
                    rows.get(r.index() as usize).map(|e| e.number.clone())
                };
                if let Some(n) = number {
                    i.dial(&n);
                }
            });
        }
        {
            let i = inner.clone();
            entry.connect_changed(move |e| {
                // Typing a name is a search in the contacts.
                if e.text().chars().any(char::is_alphabetic) && i.stack.visible_child_name().as_deref() == Some("keypad") {
                    i.stack.set_visible_child_name("contacts");
                }
                i.contacts.invalidate_filter();
                i.recents.invalidate_filter();
                i.messages.filter(&e.text());
            });
        }
        inner.load();
        Panel { root, inner }
    }

    pub fn focus(&self) {
        self.inner.entry.grab_focus();
    }

    /// Opens on `keypad`, `contacts` or `recents`.
    pub fn show_page(&self, name: &str) {
        self.inner.stack.set_visible_child_name(name);
    }

    /// Opens the conversation with a number on the messages page.
    pub fn open_messages(&self, address: &str) {
        self.inner.stack.set_visible_child_name("messages");
        self.inner.messages.open_address(address);
    }

    /// A key typed while the call's audio is here is also sent as a tone.
    pub fn typed(&self, c: char) {
        if self.inner.tones.get() && "0123456789*#".contains(c) {
            send(json!({"cmd": "dtmf", "digits": c.to_string()}));
        }
    }

    pub fn on_state(&self, st: &Value) {
        let i = &self.inner;
        let empty = Vec::new();
        let calls = st["calls"].as_array().unwrap_or(&empty);
        let audio = &st["audio"];
        // Keys become tones while a call is talked on from here, or on any
        // active call when the phone can play the tones itself.
        i.tones.set(calls.iter().any(|c| c["state"] == "active" && (c["control"] == true || (audio["on"] == true && audio["listen_only"] != true))));

        let peers = st["peers"].as_array().unwrap_or(&empty);
        let phone = peers.iter().any(|p| {
            p["connected"] == true && p["caps"].as_array().is_some_and(|c| c.iter().any(|x| x == "telephony"))
        });
        let problem = if phone {
            None
        } else if peers.is_empty() {
            Some("No phone is paired yet. Open AndroLinx on the phone; it appears in a popup here to pair.")
        } else if peers.iter().any(|p| p["connected"] == true) {
            Some("The connected device does not share phone calls (no SIM, or call sharing is off).")
        } else {
            Some("The phone is not connected. Check that it is on the same network and AndroLinx is running on it.")
        };
        match problem {
            Some(text) => {
                i.banner.set_text(text);
                i.banner.show();
            }
            None => i.banner.hide(),
        }
        if phone && !i.loaded.get() {
            i.load();
        }
        // The conversations: once a phone shares them, and again whenever
        // a message arrives.
        let arrived = st["messages"].as_array().map_or(0, Vec::len);
        if st["sms"] == true && (!i.messages.loaded() || i.inbox.get() != arrived) {
            i.messages.load();
        }
        i.inbox.set(arrived);
        // A finished call is in the phone's log a moment later.
        if i.had_calls.replace(!calls.is_empty()) && calls.is_empty() {
            let i = i.clone();
            glib::timeout_add_seconds_local_once(2, move || i.fetch("call_log"));
        }
    }
}
