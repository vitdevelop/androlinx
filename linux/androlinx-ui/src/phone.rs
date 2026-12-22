//! The phone panel (`androlinx-ui phone`): one field that finds people,
//! messages and copied texts, and under it the recent calls and messages, the
//! contacts, the clipboard history and a keypad. Calls in progress are shown
//! above it by `cards`.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::prelude::*;
use serde_json::{json, Value};

use crate::{
    ask,
    cards::{array, Cards},
    icons::icon,
    messages::Conversation,
    numbers::{best_match, digits, is_number, looks_like_number, same_number, to_dial},
    send, why,
    widgets::{avatar, button, hbox, hinted, icon_button, is_meant, label, line, moved, spoken, vbox, when},
};

/// The height of the part under the field: the panel keeps its size while
/// its pages change.
const BODY: i32 = 400;
/// The height of the field with the space around it.
const TOP: i32 = 64;
/// Lines built at once; more follow when the list is scrolled to its end.
const PAGE: usize = 60;

const TABS: [(&str, &str, &str); 4] =
    [("recents", "clock", "Recent"), ("messages", "message", "Messages"), ("contacts", "user", "Contacts"), ("clipboard", "clipboard", "Clipboard")];

/// What choosing a line does.
#[derive(Clone, PartialEq)]
enum Act {
    Call(String),
    /// `thread`: the conversation itself, when it is known, as its phone and
    /// its id there; two of them can have the same number.
    Talk { thread: Option<(String, String)>, address: String, name: String },
    Copy { id: u64, text: String },
}

/// A line of a list, before it is a widget.
#[derive(Clone, PartialEq)]
struct Line {
    /// Tells this line from the others, also after the list was read again.
    key: String,
    title: String,
    sub: String,
    sub_class: &'static str,
    time: String,
    strong: bool,
    /// A number: the line gets buttons to write to it and to call it.
    number: Option<String>,
    /// There is a button to write as well.
    write: bool,
    /// The conversation this line is about, if it is one.
    thread: Option<(String, String)>,
    /// An icon in place of the coloured letter.
    glyph: Option<&'static str>,
    act: Act,
    /// What Enter would do, in words.
    hint: String,
}

/// A question to the phone: whether it waits for an answer, and how often it
/// was asked again.
#[derive(Default)]
struct Asking {
    on: Cell<bool>,
    again: Cell<u32>,
}

struct Person {
    name: String,
    number: String,
    kind: String,
}

struct Past {
    name: String,
    number: String,
    kind: String,
    time: i64,
    secs: i64,
}

struct Copied {
    id: u64,
    time: i64,
    from: String,
    text: String,
}

type Click = Box<dyn Fn(&Rc<Panel>)>;

struct List {
    root: gtk::Box,
    note: gtk::Label,
    list: gtk::ListBox,
    scroll: gtk::ScrolledWindow,
    lines: RefCell<Vec<Line>>,
    built: Cell<usize>,
}

/// Whether a person matches what was typed: every word begins one of the
/// name's words (or is somewhere in the name), or the digits are in the number.
fn matches(name: &str, number: &str, needle: &str) -> bool {
    let name = name.to_lowercase();
    if looks_like_number(needle) {
        let d = to_dial(needle).map(|n| digits(&n)).unwrap_or_default();
        return name.contains(needle) || (!d.is_empty() && digits(number).contains(&d));
    }
    !needle.is_empty() && needle.split_whitespace().all(|w| name.contains(w))
}

/// The order of the people that were found: the exact number first, then names
/// that begin with what was typed, then the rest as they were.
fn rank(people: &[Person], needle: &str) -> Vec<usize> {
    let typed = to_dial(needle);
    let mut hits: Vec<usize> = (0..people.len()).filter(|&i| matches(&people[i].name, &people[i].number, needle)).collect();
    hits.sort_by_key(|&i| {
        let p = &people[i];
        (!(looks_like_number(needle) && to_dial(&p.number) == typed), !p.name.to_lowercase().starts_with(needle))
    });
    hits
}

impl List {
    fn new() -> Rc<Self> {
        let root = vbox(0);
        let note = label("Loading…", "sub");
        note.set_margin(12);
        note.set_no_show_all(true);
        note.show();
        let list = gtk::ListBox::new();
        list.set_can_focus(false);
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.set_activate_on_single_click(true);
        list.set_margin_start(6);
        list.set_margin_end(6);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.add(&list);
        root.add(&note);
        root.add(&scroll);
        Rc::new(Self { root, note, list, scroll, lines: RefCell::new(Vec::new()), built: Cell::new(0) })
    }

    fn say(&self, text: &str) {
        self.note.set_text(text);
        if self.note.is_visible() == text.is_empty() {
            self.note.set_visible(!text.is_empty());
            if self.list.is_mapped() && !self.lines.borrow().is_empty() {
                moved();
            }
        }
    }

    fn selected(&self) -> Option<usize> {
        self.list.selected_row().map(|r| r.index() as usize)
    }

    /// The first line in view when the list is scrolled, and how far it is
    /// scrolled out.
    fn top(&self) -> Option<(String, f64)> {
        let v = self.scroll.vadjustment().value();
        let (row, y) = (0..self.built.get()).find_map(|i| {
            let a = self.list.row_at_index(i as i32)?.allocation();
            (f64::from(a.y() + a.height()) > v).then_some((i, f64::from(a.y())))
        })?;
        (v > 0.0).then(|| self.lines.borrow().get(row).map(|l| (l.key.clone(), v - y)))?
    }

    /// The lines from this one on, or from the first, as far as they can be in
    /// view.
    fn in_view(&self, from: Option<&str>) -> Vec<String> {
        let lines = self.lines.borrow();
        let at = from.and_then(|key| lines.iter().position(|l| l.key == key)).unwrap_or(0);
        lines[at..].iter().take(12).map(|l| l.key.clone()).collect()
    }

    fn select(&self, at: usize) {
        if let Some(r) = self.list.row_at_index(at as i32) {
            self.list.select_row(Some(&r));
            // Keep it in view.
            let a = self.scroll.vadjustment();
            let area = r.allocation();
            a.clamp_page(f64::from(area.y()), f64::from(area.y() + area.height()));
        }
    }
}

pub struct Panel {
    pub root: gtk::Box,
    top: gtk::Box,
    entry: gtk::Entry,
    keypad_button: gtk::Button,
    banner: gtk::Label,
    toast: gtk::Label,
    stack: gtk::Stack,
    recents: Rc<List>,
    messages: Rc<List>,
    contacts: Rc<List>,
    clips: Rc<List>,
    found: Rc<List>,
    found_hint: gtk::Label,
    call: gtk::Button,
    send_clip: gtk::Button,
    clip_note: gtk::Label,
    tabs: Vec<gtk::Button>,
    badge: gtk::Label,
    talk: Rc<Conversation>,
    cards: Rc<Cards>,
    on_top: bool,
    tab: Cell<&'static str>,
    keypad: Cell<bool>,
    people: RefCell<Vec<Person>>,
    past: RefCell<Vec<Past>>,
    copied: RefCell<Vec<Copied>>,
    /// Newest entry of the clipboard history in the last state.
    newest_clip: Cell<Option<u64>>,
    /// The phone shares its text messages.
    sms: Cell<bool>,
    /// The phone whose call the keys go into as tones, if any.
    tones: RefCell<Option<String>>,
    had_calls: Cell<bool>,
    loaded: Cell<bool>,
    /// A phone that shares its calls is connected.
    phone: Cell<bool>,
    /// Why the calls, and the contacts, are not listed, when they are not.
    calls_problem: RefCell<Option<String>>,
    people_problem: RefCell<Option<String>>,
    asking_people: Asking,
    asking_calls: Asking,
    /// What was called last, and when.
    dialed: RefCell<Option<(String, Instant)>>,
    /// When somebody used the panel last, in ms by this computer's clock.
    attended: Cell<i64>,
    /// When something was chosen last.
    acted: Cell<Option<Instant>>,
    /// What is in the field went into a call as tones.
    toned: Cell<bool>,
    toasts: Cell<u32>,
}

impl Panel {
    /// `on_top`: the panel sits over all windows.
    pub fn new(cards: Rc<Cards>, on_top: bool) -> Rc<Self> {
        let root = vbox(0);
        root.style_context().add_class("panel");

        let top = hbox(8);
        top.set_margin(12);
        top.set_margin_bottom(8);
        let field = hbox(10);
        field.style_context().add_class("field");
        field.set_hexpand(true);
        let glass = icon("search", 17);
        glass.style_context().add_class("hint");
        field.add(&glass);
        let entry = gtk::Entry::new();
        field.add(&hinted(&entry, "Name, number or copied text", 0));
        top.add(&field);

        // Says why the panel cannot do its job, when it cannot.
        let banner = label("", "banner");
        banner.set_no_show_all(true);
        banner.set_margin_start(12);
        banner.set_margin_end(12);
        banner.set_margin_bottom(8);

        let stack = gtk::Stack::new();
        stack.set_size_request(-1, BODY);
        let (recents, messages, contacts, clips, found) = (List::new(), List::new(), List::new(), List::new(), List::new());

        // A short note floats over the page, so that nothing moves.
        let toast = label("", "toast");
        toast.set_no_show_all(true);
        toast.set_halign(gtk::Align::Center);
        toast.set_valign(gtk::Align::End);
        toast.set_margin_bottom(10);

        let p = Rc::new_cyclic(|me: &std::rc::Weak<Self>| {
            let on = |f: Click| {
                let me = me.clone();
                move || {
                    if let Some(p) = me.upgrade() {
                        f(&p);
                    }
                }
            };
            let keypad_button = icon_button("keypad", "Keypad", "square", on(Box::new(|p| p.show_keypad(!p.keypad.get()))));

            // Keypad.
            let pad = vbox(8);
            pad.set_margin_start(12);
            pad.set_margin_end(12);
            let grid = gtk::Grid::new();
            grid.set_row_spacing(8);
            grid.set_column_spacing(8);
            grid.set_column_homogeneous(true);
            for (i, k) in "123456789*0#".chars().enumerate() {
                grid.attach(&button(&k.to_string(), "key", on(Box::new(move |p| p.key(k)))), (i % 3) as i32, (i / 3) as i32, 1, 1);
            }
            grid.attach(&button("+", "key", on(Box::new(|p| p.key('+')))), 0, 4, 1, 1);
            let call = button("Call", "key good", on(Box::new(|p| p.dial(&p.entry.text(), None))));
            grid.attach(&call, 1, 4, 1, 1);
            let erase = icon_button("erase", "Erase the last digit", "key", on(Box::new(|p| p.erase())));
            grid.attach(&erase, 2, 4, 1, 1);
            pad.add(&grid);

            // Clipboard: the history, and sending by hand where the desktop
            // does not let the daemon follow the clipboard.
            let clip_page = vbox(4);
            let send_clip = button("Send my clipboard", "big good", on(Box::new(|p| p.send_clipboard())));
            send_clip.set_margin_start(12);
            send_clip.set_margin_end(12);
            send_clip.set_no_show_all(true);
            let clip_note = line("", "sub");
            let clip_line = hbox(4);
            clip_line.set_margin_start(16);
            clip_line.set_margin_end(8);
            clip_line.add(&clip_note);
            clip_line.add(&button("Clear", "quiet", || send(json!({"cmd": "history_clear"}))));
            clip_page.add(&send_clip);
            clip_page.add(&clip_line);
            clip_page.add(&clips.root);

            // What the field finds.
            let found_page = vbox(2);
            let found_hint = line("", "sub");
            found_hint.set_margin_start(16);
            found_hint.set_margin_bottom(4);
            found_page.add(&found_hint);
            found_page.add(&found.root);

            let dial = me.clone();
            let talk = Conversation::new(move |n, phone| {
                if let Some(p) = dial.upgrade() {
                    p.dial(n, phone);
                }
            });

            stack.add_named(&recents.root, "recents");
            stack.add_named(&messages.root, "messages");
            stack.add_named(&contacts.root, "contacts");
            stack.add_named(&clip_page, "clipboard");
            stack.add_named(&pad, "keypad");
            stack.add_named(&found_page, "found");
            stack.add_named(&talk.root, "talk");

            let badge = gtk::Label::new(None);
            badge.style_context().add_class("badge");
            badge.set_no_show_all(true);
            badge.set_valign(gtk::Align::Center);
            let tabs = TABS
                .iter()
                .enumerate()
                .map(|(i, &(page, glyph, title))| {
                    let b = gtk::Button::new();
                    b.set_can_focus(false);
                    b.style_context().add_class("tab");
                    b.set_tooltip_text(Some(&format!("Ctrl+{}", i + 1)));
                    let inner = vbox(3);
                    inner.set_valign(gtk::Align::Center);
                    let marks = hbox(4);
                    marks.set_halign(gtk::Align::Center);
                    marks.add(&icon(glyph, 18));
                    if page == "messages" {
                        marks.add(&badge);
                    }
                    inner.add(&marks);
                    inner.add(&gtk::Label::new(Some(title)));
                    b.add(&inner);
                    let go = on(Box::new(move |p| p.go(page)));
                    b.connect_clicked(move |_| go());
                    b
                })
                .collect();

            Self {
                root: root.clone(),
                top: top.clone(),
                entry: entry.clone(),
                keypad_button,
                banner: banner.clone(),
                toast: toast.clone(),
                stack: stack.clone(),
                recents,
                messages,
                contacts,
                clips,
                found,
                found_hint,
                call,
                send_clip,
                clip_note,
                tabs,
                badge,
                talk,
                cards,
                on_top,
                tab: Cell::new("recents"),
                keypad: Cell::new(false),
                people: RefCell::new(Vec::new()),
                past: RefCell::new(Vec::new()),
                copied: RefCell::new(Vec::new()),
                newest_clip: Cell::new(None),
                sms: Cell::new(false),
                tones: RefCell::new(None),
                had_calls: Cell::new(false),
                loaded: Cell::new(false),
                phone: Cell::new(false),
                calls_problem: RefCell::new(None),
                people_problem: RefCell::new(Some("Loading…".to_string())),
                asking_people: Asking::default(),
                asking_calls: Asking::default(),
                dialed: RefCell::new(None),
                attended: Cell::new(glib::real_time() / 1000),
                acted: Cell::new(None),
                toned: Cell::new(false),
                toasts: Cell::new(0),
            }
        });

        p.top.add(&p.keypad_button);
        root.add(&top);
        root.add(&banner);
        let page = gtk::Overlay::new();
        page.add(&stack);
        page.add_overlay(&toast);
        page.set_overlay_pass_through(&toast, true);
        root.add(&page);
        let nav = hbox(0);
        nav.style_context().add_class("nav");
        nav.set_homogeneous(true);
        for b in &p.tabs {
            nav.add(b);
        }
        root.add(&nav);

        for l in [&p.recents, &p.messages, &p.contacts, &p.clips, &p.found] {
            let (me, list) = (Rc::downgrade(&p), Rc::downgrade(l));
            l.list.connect_row_activated(move |_, r| {
                let act = list.upgrade().and_then(|l| l.lines.borrow().get(r.index() as usize).map(|l| l.act.clone()));
                if let (Some(p), Some(act)) = (me.upgrade(), act) {
                    p.run(&act);
                }
            });
            let (me, list) = (Rc::downgrade(&p), Rc::downgrade(l));
            l.scroll.connect_edge_reached(move |_, edge| {
                if let (Some(p), Some(l), gtk::PositionType::Bottom) = (me.upgrade(), list.upgrade(), edge) {
                    p.build(&l);
                }
            });
        }
        {
            let me = Rc::downgrade(&p);
            p.found.list.connect_row_selected(move |_, _| {
                if let Some(p) = me.upgrade() {
                    p.tell_enter();
                }
            });
            let me = Rc::downgrade(&p);
            entry.connect_changed(move |_| {
                if let Some(p) = me.upgrade() {
                    p.typed_text();
                }
            });
            let me = Rc::downgrade(&p);
            entry.connect_activate(move |_| {
                if let Some(p) = me.upgrade() {
                    p.submit();
                }
            });
            let me = Rc::downgrade(&p);
            p.talk.connect_scrolled(move || {
                if let Some(p) = me.upgrade() {
                    p.read_here();
                }
            });
            let (a, b, c) = (Rc::downgrade(&p), Rc::downgrade(&p), Rc::downgrade(&p));
            p.talk.connect(
                move || {
                    if let Some(p) = a.upgrade() {
                        p.fill_messages();
                        p.fill_recents();
                        p.read_here();
                    }
                },
                move || {
                    if let Some(p) = b.upgrade() {
                        p.view();
                        p.entry.grab_focus_without_selecting();
                    }
                },
                move |why| {
                    if let Some(p) = c.upgrade() {
                        p.say(why);
                    }
                },
            );
        }
        p.load();
        p.load_clips();
        p.view();
        p
    }

    // ---- what is shown

    /// Shows the page that belongs to the state of the panel: a
    /// conversation, what was typed, the keypad, or the chosen tab.
    fn view(self: &Rc<Self>) {
        let text = self.entry.text();
        let text = text.trim();
        let before = self.stack.visible_child_name();
        let page = if self.talk.is_open() {
            "talk"
        } else if self.keypad.get() && (text.is_empty() || looks_like_number(text) || text == "+") {
            "keypad"
        } else if !text.is_empty() {
            "found"
        } else {
            self.tab.get()
        };
        // The conversation has a field of its own.
        self.top.set_visible(page != "talk");
        let body = self.room();
        self.stack.set_size_request(-1, if page == "talk" { body + TOP } else { body });
        self.stack.set_visible_child_name(page);
        for (b, (name, _, _)) in self.tabs.iter().zip(TABS) {
            let ctx = b.style_context();
            if name == self.tab.get() && page != "keypad" && page != "found" {
                ctx.add_class("here");
            } else {
                ctx.remove_class("here");
            }
        }
        let ctx = self.keypad_button.style_context();
        if page == "keypad" {
            ctx.add_class("on");
        } else {
            ctx.remove_class("on");
        }
        if page == "found" && before.as_deref() != Some("found") {
            // Not what was found the last time.
            self.search(text, false);
        }
        self.read_here();
    }

    /// The height for the pages: less than usual when the cards of the calls
    /// above leave less room on this screen.
    fn room(&self) -> i32 {
        // The field, the tabs, the bar of the desktop and some air.
        const REST: i32 = TOP + 66 + 70;
        let monitor = self.root.window().and_then(|w| w.display().monitor_at_window(&w));
        let Some(screen) = monitor.map(|m| m.geometry().height()) else { return BODY };
        let cards = if self.cards.list.is_visible() { self.cards.list.preferred_height().1 + 10 } else { 0 };
        let banner = if self.banner.is_visible() { self.banner.preferred_height().1 + 8 } else { 0 };
        (screen - REST - cards - banner).clamp(150, BODY)
    }

    /// The cards above changed: the pages take the room that is left.
    pub fn fit(self: &Rc<Self>) {
        self.view();
    }

    fn go(self: &Rc<Self>, tab: &'static str) {
        self.tab.set(tab);
        self.keypad.set(false);
        self.talk_closed();
        self.entry.set_text("");
        self.view();
        self.entry.grab_focus_without_selecting();
    }

    /// Arrived messages that are on the screen, in the list or in the open
    /// conversation, are being read: no popup should tell about them later.
    /// Only those that the phone has listed by now; before that nobody has
    /// seen them. And only when somebody has used the panel since: it can
    /// stand open under a film, or with nobody there.
    pub fn read_here(&self) {
        self.talk.set_looked_at(self.looked_at());
        if !self.in_front() {
            return;
        }
        let attended = self.attended.get();
        let list = !self.talk.is_open() && self.stack.visible_child_name().as_deref() == Some("messages");
        for m in array(&self.cards.state(), "messages") {
            if m["at"].as_i64().unwrap_or(0) > attended {
                continue;
            }
            if list && self.talk.is_listed(m) || self.talk.at_end() && self.talk.is_shown(m) {
                send(json!({"cmd": "sms_dismiss", "id": m["id"]}));
            }
        }
    }

    /// The pointer moved in the panel, or a key was pressed: somebody is there.
    pub fn attend(&self) {
        let before = self.looked_at();
        self.attended.set(glib::real_time() / 1000);
        if !before || self.cards.has_messages() {
            self.read_here();
        }
    }

    /// Whether somebody is looking at the panel right now.
    fn looked_at(&self) -> bool {
        self.in_front() && glib::real_time() / 1000 - self.attended.get() < 5_000
    }

    /// Whether the panel can be seen. In a corner on top it always can; an
    /// ordinary window may be behind others.
    fn in_front(&self) -> bool {
        self.on_top || self.root.toplevel().and_then(|t| t.downcast::<gtk::Window>().ok()).is_some_and(|w| w.is_active())
    }

    fn talk_closed(&self) {
        if self.talk.is_open() {
            self.talk.close();
        }
    }

    fn show_keypad(self: &Rc<Self>, on: bool) {
        self.keypad.set(on);
        if !on {
            self.forget_tones();
        }
        self.view();
        self.entry.grab_focus_without_selecting();
        self.entry.set_position(-1);
    }

    /// Opens on a tab or on `keypad`.
    pub fn show_page(self: &Rc<Self>, name: &str) {
        if name == "keypad" {
            self.show_keypad(true);
        } else if let Some((tab, _, _)) = TABS.iter().find(|t| t.0 == name) {
            self.go(tab);
        }
    }

    pub fn focus(&self) {
        if self.talk.is_open() {
            self.talk.compose.grab_focus_without_selecting();
        } else {
            self.entry.grab_focus_without_selecting();
        }
    }

    /// Opens the conversation with a number, on this phone if one is given.
    pub fn open_messages(self: &Rc<Self>, address: &str, peer: Option<&str>) {
        self.tab.set("messages");
        if !address.is_empty() {
            let name = self.name_of(address).unwrap_or_default();
            self.talk.open(None, peer, address, &name);
            self.read_here();
        }
        self.view();
        self.focus();
    }

    /// A short word about what just happened.
    fn say(self: &Rc<Self>, text: &str) {
        self.toast.set_text(text);
        self.toast.show();
        let n = self.toasts.get().wrapping_add(1);
        self.toasts.set(n);
        let me = self.clone();
        glib::timeout_add_seconds_local_once(4, move || {
            if me.toasts.get() == n {
                me.toast.hide();
            }
        });
    }

    /// The arrow keys, Escape and Ctrl+1 to 4; says whether the key was used.
    pub fn key_pressed(self: &Rc<Self>, key: &gtk::gdk::EventKey) -> bool {
        use gtk::gdk::keys::constants as k;
        let ctrl = key.state().contains(gtk::gdk::ModifierType::CONTROL_MASK);
        match key.keyval() {
            k::Escape => {
                if self.talk.is_open() {
                    self.talk.close();
                } else if !self.entry.text().is_empty() {
                    self.entry.set_text("");
                } else if self.keypad.get() {
                    self.show_keypad(false);
                } else {
                    gtk::main_quit();
                }
                true
            }
            v @ (k::Up | k::KP_Up | k::Down | k::KP_Down) => {
                let Some(l) = self.visible_list() else { return false };
                let last = l.built.get();
                let next = match (l.selected(), v == k::Down || v == k::KP_Down) {
                    (None, _) => 0,
                    (Some(i), true) => (i + 1).min(last.saturating_sub(1)),
                    (Some(i), false) => i.saturating_sub(1),
                };
                l.select(next);
                true
            }
            v => {
                let Some(c) = v.to_unicode() else { return false };
                if let (true, Some(i)) = (ctrl, c.to_digit(10).filter(|d| (1..=4).contains(d))) {
                    self.go(TABS[i as usize - 1].0);
                    return true;
                }
                // Typed while the keypad stands for the call's own.
                if !ctrl && "0123456789*#".contains(c) && !self.talk.is_open() {
                    // Not in the middle of something that is looked for.
                    if self.cards.pad_open() && self.entry.text().is_empty() {
                        self.cards.tone_typed(c);
                        return true;
                    }
                    // Not while a name is typed: the keypad makes way for what
                    // is found then.
                    if self.stack.visible_child_name().as_deref() == Some("keypad") {
                        self.tone(c);
                    }
                }
                false
            }
        }
    }

    fn visible_list(&self) -> Option<&Rc<List>> {
        match self.stack.visible_child_name().as_deref() {
            Some("recents") => Some(&self.recents),
            Some("messages") => Some(&self.messages),
            Some("contacts") => Some(&self.contacts),
            Some("clipboard") => Some(&self.clips),
            Some("found") => Some(&self.found),
            _ => None,
        }
    }

    // ---- what the user does

    /// A line or its button was clicked.
    fn run(self: &Rc<Self>, act: &Act) {
        if self.is_double() {
            // The click has chosen the line, and Enter would use it.
            self.choose_none();
        } else {
            self.act(act);
        }
    }

    fn choose_none(&self) {
        for l in [&self.recents, &self.messages, &self.contacts, &self.clips] {
            l.list.unselect_all();
        }
    }

    fn act(self: &Rc<Self>, act: &Act) {
        // What was used is not chosen any more: the next Enter must not do it
        // again.
        self.choose_none();
        match act {
            Act::Call(n) => self.place(n, None),
            Act::Talk { thread, address, name } => {
                self.entry.set_text("");
                self.keypad.set(false);
                let (peer, id) = thread.as_ref().map(|(p, i)| (p.as_str(), i.as_str())).unzip();
                self.talk.open(id, peer, address, name);
                self.read_here();
                self.view();
                self.talk.compose.grab_focus_without_selecting();
            }
            Act::Copy { id, text } => {
                if self.clip_by_hand() {
                    // The daemon cannot reach this desktop's clipboard, but a
                    // window that was just clicked may.
                    let c = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
                    c.set_text(text);
                    c.store();
                }
                self.entry.set_text("");
                let me = self.clone();
                ask(json!({"cmd": "history_use", "id": id}), move |r| {
                    me.say(&match (r["ok"] == true, r["sent"].as_u64()) {
                        (false, _) => format!("Not copied: {}", why(&r)),
                        (_, Some(0)) => "Copied here. No other device is connected.".to_string(),
                        _ => "Copied, here and on your other devices.".to_string(),
                    });
                });
            }
        }
    }

    /// The second half of a double click does nothing: the first may have
    /// changed the page, and what is under the pointer now was not meant.
    fn is_double(&self) -> bool {
        let double = !is_meant() || self.acted.get().is_some_and(|t| t.elapsed() < Duration::from_millis(600));
        if !double {
            self.acted.set(Some(Instant::now()));
        }
        double
    }

    fn dial(self: &Rc<Self>, number: &str, phone: Option<&str>) {
        if !self.is_double() {
            self.place(number, phone);
        }
    }

    /// `phone`: the one to call with, when several are connected. One that
    /// shares its messages but not its calls cannot be asked.
    fn place(self: &Rc<Self>, number: &str, phone: Option<&str>) {
        let phone = phone.filter(|id| {
            array(&self.cards.state(), "peers").iter().any(|p| p["id"].as_str() == Some(id) && p["connected"] == true && array(p, "caps").iter().any(|c| c == "telephony"))
        });
        let Some(n) = to_dial(number) else {
            if !number.trim().is_empty() {
                self.say(&format!("{} is not a number to call.", number.trim()));
            }
            return;
        };
        // A call takes a moment to appear: an impatient click is no second one.
        if self.dialed.borrow().as_ref().is_some_and(|(last, at)| *last == n && at.elapsed() < Duration::from_millis(2500)) {
            return;
        }
        *self.dialed.borrow_mut() = Some((n.clone(), Instant::now()));
        let me = self.clone();
        ask(json!({"cmd": "call", "action": "dial", "number": n, "peer": phone}), move |r| {
            if r["ok"] != true {
                *me.dialed.borrow_mut() = None;
                // The number stays, to try again.
                return me.say(&format!("Not called: {}", why(&r)));
            }
            me.say(&format!("Calling {}…", me.name_of(&n).unwrap_or_else(|| n.clone())));
            me.talk_closed();
            me.keypad.set(false);
            me.entry.set_text("");
            me.view();
            me.entry.grab_focus_without_selecting();
        });
    }

    /// Enter in the field.
    fn submit(self: &Rc<Self>) {
        if self.stack.visible_child_name().as_deref() == Some("keypad") {
            // During a call the digits were tones, not a number to call.
            if self.tones.borrow().is_none() {
                self.place(&self.entry.text(), None);
            }
            return;
        }
        let act = self.visible_list().and_then(|l| l.selected().and_then(|i| l.lines.borrow().get(i).map(|l| l.act.clone())));
        if let Some(act) = act {
            self.act(&act);
        }
    }

    /// Sends a key into the current call, if there is one that takes tones.
    fn tone(&self, k: char) {
        if let (Some(peer), true) = (self.tones.borrow().as_ref(), k != '+') {
            send(json!({"cmd": "dtmf", "digits": k.to_string(), "peer": peer}));
            self.toned.set(true);
        }
    }

    /// The keys that went into a call are no number to call, and nothing to
    /// leave on the screen: they may have been a PIN.
    fn forget_tones(&self) {
        if self.toned.replace(false) {
            self.entry.set_text("");
        }
    }

    fn key(&self, k: char) {
        self.tone(k);
        let mut t = self.entry.text().to_string();
        t.push(k);
        self.entry.set_text(&t);
        self.entry.set_position(-1);
    }

    fn erase(&self) {
        let mut t = self.entry.text().to_string();
        t.pop();
        self.entry.set_text(&t);
        self.entry.set_position(-1);
    }

    fn typed_text(self: &Rc<Self>) {
        let before = self.stack.visible_child_name();
        if self.entry.text().is_empty() {
            self.toned.set(false);
        }
        self.view();
        // When the results have just appeared they are up to date already.
        if before.as_deref() == Some("found") && self.stack.visible_child_name() == before {
            let text = self.entry.text().to_string();
            self.search(text.trim(), false);
        }
    }

    fn clip_by_hand(&self) -> bool {
        self.cards.state()["clipboard_sync"] == false
    }

    fn send_clipboard(self: &Rc<Self>) {
        let me = self.clone();
        gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).request_text(move |_, text| match text.filter(|t| !t.is_empty()) {
            Some(t) => {
                let me = me.clone();
                ask(json!({"cmd": "clip", "text": t}), move |r| {
                    me.say(&match (r["ok"] == true, r["sent"].as_u64()) {
                        (false, _) => format!("Not sent: {}", why(&r)),
                        (_, Some(0)) => "Not sent: no other device is connected.".to_string(),
                        _ => "Sent to your devices.".to_string(),
                    });
                });
            }
            None => me.say("There is no text on the clipboard."),
        });
    }

    // ---- the lists

    fn name_of(&self, number: &str) -> Option<String> {
        let people = self.people.borrow();
        best_match(people.iter().map(|p| p.number.as_str()), number).map(|i| people[i].name.clone())
    }

    /// Fills a list with what has just arrived. When that moves its lines, a
    /// click that comes right after it was meant for another one.
    fn refresh(self: &Rc<Self>, l: &Rc<List>, lines: Vec<Line>) {
        let top = l.top().map(|t| t.0);
        let before = l.in_view(top.as_deref());
        self.fill(l, lines);
        if l.in_view(top.as_deref()) != before && self.visible_list().is_some_and(|v| Rc::ptr_eq(v, l)) {
            moved();
        }
    }

    fn fill(self: &Rc<Self>, l: &Rc<List>, mut lines: Vec<Line>) {
        for line in &mut lines {
            line.write = line.number.is_some() && self.sms.get();
        }
        // The chosen line stays chosen wherever it is now; when it is gone,
        // none is, rather than the one that took its place.
        if *l.lines.borrow() == lines && !lines.is_empty() {
            return;
        }
        let chosen = l.selected().and_then(|i| l.lines.borrow().get(i).map(|l| l.key.clone()));
        let before = l.built.get();
        let top = l.top();
        l.list.unselect_all();
        for child in l.list.children() {
            l.list.remove(&child);
        }
        let at = chosen.and_then(|k| lines.iter().position(|l| l.key == k));
        *l.lines.borrow_mut() = lines;
        l.built.set(0);
        self.build(l);
        let seen = top.as_ref().and_then(|(key, _)| l.lines.borrow().iter().position(|l| l.key == *key));
        while l.built.get() < l.lines.borrow().len() && (l.built.get() < before || at.max(seen).is_some_and(|i| i >= l.built.get())) {
            self.build(l);
        }
        if let (Some(i), Some((_, offset))) = (seen, top) {
            // The line that was at the top stays there, once the new lines
            // have their places: whoever is about to click hits what they see.
            let l = l.clone();
            glib::idle_add_local_once(move || {
                if let Some(r) = l.list.row_at_index(i as i32) {
                    l.scroll.vadjustment().set_value(f64::from(r.allocation().y()) + offset);
                }
            });
        }
        if let Some(i) = at {
            l.list.select_row(l.list.row_at_index(i as i32).as_ref());
        }
    }

    /// Builds the next lines of a list.
    fn build(self: &Rc<Self>, l: &Rc<List>) {
        let from = l.built.get();
        let lines = l.lines.borrow();
        let upto = (from + PAGE).min(lines.len());
        for line in &lines[from..upto] {
            l.list.add(&self.row(line));
        }
        l.built.set(upto);
        l.list.show_all();
    }

    fn row(self: &Rc<Self>, l: &Line) -> gtk::ListBoxRow {
        let r = gtk::ListBoxRow::new();
        r.set_can_focus(false);
        let b = hbox(12);
        match l.glyph {
            Some(g) => {
                let i = icon(g, 18);
                i.style_context().add_class("hint");
                i.set_margin_start(9);
                i.set_margin_end(9);
                b.add(&i);
            }
            None => b.add(&avatar(&l.title, false)),
        }
        let text = vbox(1);
        text.set_hexpand(true);
        text.set_valign(gtk::Align::Center);
        let head = hbox(8);
        head.add(&line(&l.title, if l.strong { "strong" } else { "name" }));
        if !l.time.is_empty() {
            head.add(&label(&l.time, "sub"));
        }
        text.add(&head);
        if !l.sub.is_empty() {
            text.add(&line(&l.sub, l.sub_class));
        }
        b.add(&text);
        if let Some(n) = &l.number {
            let both = hbox(0);
            if l.write {
                let (me, act) = (Rc::downgrade(self), Act::Talk { thread: l.thread.clone(), address: n.clone(), name: l.title.clone() });
                both.add(&icon_button("message", &format!("Write to {}", l.title), "round", move || {
                    if let Some(p) = me.upgrade() {
                        p.run(&act);
                    }
                }));
            }
            let (me, n, phone) = (Rc::downgrade(self), n.clone(), l.thread.as_ref().map(|t| t.0.clone()));
            both.add(&icon_button("phone", &format!("Call {}", l.title), "round call", move || {
                if let Some(p) = me.upgrade() {
                    p.dial(&n, phone.as_deref());
                }
            }));
            b.add(&both);
        }
        r.add(&b);
        r
    }

    fn call_line(p: &Past) -> Line {
        let title = if !p.name.is_empty() {
            p.name.clone()
        } else if !p.number.is_empty() {
            p.number.clone()
        } else {
            "Unknown number".to_string()
        };
        let long = if p.secs > 0 { format!(", {}", spoken(p.secs)) } else { String::new() };
        let (sub, class) = match p.kind.as_str() {
            "in" => (format!("Called you{long}"), "sub"),
            "out" => (format!("You called{long}"), "sub"),
            "missed" => ("Missed call".to_string(), "sub badink"),
            "rejected" => ("You declined".to_string(), "sub"),
            "blocked" => ("Blocked call".to_string(), "sub"),
            "voicemail" => ("Voicemail".to_string(), "sub"),
            _ => (format!("Call{long}"), "sub"),
        };
        Line {
            key: format!("call {} {}", p.time, p.number),
            write: false,
            thread: None,
            hint: format!("call {title}"),
            sub,
            sub_class: class,
            time: when(p.time),
            strong: p.kind == "missed",
            number: to_dial(&p.number).map(|_| p.number.clone()),
            glyph: None,
            act: Act::Call(p.number.clone()),
            title,
        }
    }

    fn thread_line(t: &crate::messages::Thread) -> Line {
        Line {
            key: format!("thread {} {}", t.peer, t.id),
            write: false,
            thread: Some((t.peer.clone(), t.id.clone())),
            title: t.name.clone(),
            sub: format!("{}{}", if t.out { "You: " } else { "" }, t.text),
            // One's own answer is the last word: nothing is left to read, even
            // though the phone still counts what was read here as unread.
            sub_class: if t.unread && !t.out { "sub ink" } else { "sub" },
            time: when(t.time),
            strong: t.unread && !t.out,
            // A name in place of a number ("Info112") cannot be called.
            number: to_dial(&t.address).map(|_| t.address.clone()),
            glyph: None,
            act: Act::Talk { thread: Some((t.peer.clone(), t.id.clone())), address: t.address.clone(), name: t.name.clone() },
            hint: format!("open the messages with {}", t.name),
        }
    }

    fn person_line(&self, p: &Person, write: bool) -> Line {
        Line {
            key: format!("person {} {}", p.name, p.number),
            write: false,
            thread: None,
            title: p.name.clone(),
            sub: if p.kind.is_empty() { p.number.clone() } else { format!("{}, {}", p.number, p.kind.to_lowercase()) },
            sub_class: "sub",
            time: String::new(),
            strong: false,
            number: Some(p.number.clone()),
            glyph: None,
            act: if write { Act::Talk { thread: None, address: p.number.clone(), name: p.name.clone() } } else { Act::Call(p.number.clone()) },
            hint: if write { format!("write to {}", p.name) } else { format!("call {}, {}", p.name, p.number) },
        }
    }

    fn clip_line(c: &Copied) -> Line {
        Line {
            key: format!("clip {}", c.id),
            write: false,
            thread: None,
            title: c.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect(),
            sub: if c.from.is_empty() { "Copied here".to_string() } else { format!("Copied on {}", c.from) },
            sub_class: "sub",
            time: when(c.time),
            strong: false,
            number: None,
            glyph: Some("clipboard"),
            act: Act::Copy { id: c.id, text: c.text.clone() },
            hint: "copy this text again".to_string(),
        }
    }

    /// Calls and messages together, newest first.
    fn fill_recents(self: &Rc<Self>) {
        let mut all: Vec<(i64, Line)> = self.past.borrow().iter().map(|p| (p.time, Self::call_line(p))).collect();
        all.extend(self.talk.threads.borrow().iter().map(|t| (t.time, Self::thread_line(t))));
        all.sort_by_key(|l| std::cmp::Reverse(l.0));
        // Without the calls the list is not complete, and has to say so.
        match self.calls_problem.borrow().as_deref() {
            Some(p) => self.recents.say(p),
            None if !all.is_empty() => self.recents.say(""),
            None if self.loaded.get() => self.recents.say("No calls yet."),
            None => {}
        }
        self.refresh(&self.recents, all.into_iter().map(|l| l.1).collect());
        self.search_again();
    }

    fn fill_messages(self: &Rc<Self>) {
        let lines: Vec<Line> = self.talk.threads.borrow().iter().map(Self::thread_line).collect();
        self.messages.say(&match self.talk.problem() {
            Some(p) => p,
            None if lines.is_empty() => "No text messages on the phone.".to_string(),
            None => String::new(),
        });
        self.refresh(&self.messages, lines);
    }

    fn fill_contacts(self: &Rc<Self>) {
        let lines: Vec<Line> = self.people.borrow().iter().map(|p| self.person_line(p, false)).collect();
        self.contacts.say(match &*self.people_problem.borrow() {
            Some(p) => p,
            None if lines.is_empty() => "No contacts with phone numbers.",
            None => "",
        });
        self.refresh(&self.contacts, lines);
        self.search_again();
    }

    fn fill_clips(self: &Rc<Self>) {
        let lines: Vec<Line> = self.copied.borrow().iter().map(Self::clip_line).collect();
        self.clips.say(if lines.is_empty() { "Nothing copied yet." } else { "" });
        self.refresh(&self.clips, lines);
        self.search_again();
    }

    /// People, conversations and copied texts that match, best first.
    fn search(self: &Rc<Self>, text: &str, again: bool) {
        let needle = text.to_lowercase();
        // Whoever looks for someone among the messages does not want to call.
        let write = self.tab.get() == "messages";
        let mut out: Vec<Line> = Vec::new();
        let mut numbers: Vec<String> = Vec::new();
        let people = self.people.borrow();
        for i in rank(&people, &needle).into_iter().take(6) {
            let p = &people[i];
            numbers.push(p.number.clone());
            out.push(self.person_line(p, write));
        }
        drop(people);
        if let Some(n) = to_dial(text).filter(|_| is_number(text)) {
            // `rank` has put the person with exactly this number first.
            let exact = numbers.first().is_some_and(|k| to_dial(k).as_ref() == Some(&n));
            if !n.is_empty() && !exact {
                // The number as typed is first: it is what Enter means.
                let act = if write { Act::Talk { thread: None, address: n.clone(), name: String::new() } } else { Act::Call(n.clone()) };
                let verb = if write { "Write to" } else { "Call" };
                out.insert(0, Line {
                    key: "typed".to_string(),
                    write: false,
                    thread: None,
                    title: format!("{verb} {n}"),
                    sub: String::new(),
                    sub_class: "sub",
                    time: String::new(),
                    strong: false,
                    number: None,
                    glyph: Some(if write { "message" } else { "phone" }),
                    act,
                    hint: format!("{} {n}", verb.to_lowercase()),
                });
                if !write && self.sms.get() && n.len() >= 3 {
                    out.insert(1, Line {
                        key: "typed, write".to_string(),
                        write: false,
                        thread: None,
                        title: format!("Write to {n}"),
                        sub: String::new(),
                        sub_class: "sub",
                        time: String::new(),
                        strong: false,
                        number: None,
                        glyph: Some("message"),
                        act: Act::Talk { thread: None, address: n.clone(), name: String::new() },
                        hint: format!("write to {n}"),
                    });
                }
            }
        }
        let talks: Vec<Line> = self
            .talk
            .threads
            .borrow()
            .iter()
            .filter(|t| t.text.to_lowercase().contains(&needle) || (matches(&t.name, &t.address, &needle) && !numbers.iter().any(|n| same_number(n, &t.address))))
            .take(4)
            .map(Self::thread_line)
            .collect();
        out.extend(talks);
        // Numbers that called and are in no contact.
        for p in self.past.borrow().iter().filter(|p| matches(&p.name, &p.number, &needle)) {
            if out.len() < 14 && !p.number.is_empty() && !numbers.iter().any(|n| same_number(n, &p.number)) {
                numbers.push(p.number.clone());
                let mut line = Self::call_line(p);
                if write {
                    line.hint = format!("write to {}", line.title);
                    line.act = Act::Talk { thread: None, address: p.number.clone(), name: p.name.clone() };
                }
                out.push(line);
            }
        }
        out.extend(self.copied.borrow().iter().filter(|c| c.text.to_lowercase().contains(&needle)).take(3).map(Self::clip_line));

        self.found.say(if out.is_empty() { "Nothing matches. Type a number to call it." } else { "" });
        if !again {
            // From the top: nothing of the last search stays where it was.
            self.found.list.unselect_all();
            self.found.scroll.vadjustment().set_value(0.0);
        }
        // The chosen line may be gone when something new arrives. Enter then
        // does nothing, rather than something else than a moment ago.
        let gone = again && !self.found.lines.borrow().is_empty();
        if again {
            self.refresh(&self.found, out);
        } else {
            self.fill(&self.found, out);
        }
        if self.found.selected().is_none() && !gone {
            self.found.select(0);
            self.found.scroll.vadjustment().set_value(0.0);
        }
        self.tell_enter();
    }

    /// The line under the field: what Enter does with the chosen line.
    fn tell_enter(&self) {
        let lines = self.found.lines.borrow();
        let hint = self.found.selected().and_then(|i| lines.get(i)).map(|l| format!("Enter: {}", l.hint));
        self.found_hint.set_text(&hint.unwrap_or_default());
    }

    /// The phone's data has arrived, perhaps after something was typed: looks
    /// again, and leaves the chosen line chosen.
    fn search_again(self: &Rc<Self>) {
        if self.stack.visible_child_name().as_deref() == Some("found") {
            let text = self.entry.text().to_string();
            self.search(text.trim(), true);
        }
    }

    // ---- what the daemon says

    fn load(self: &Rc<Self>) {
        self.load_people();
        self.load_calls();
    }

    fn load_people(self: &Rc<Self>) {
        self.asking_people.on.set(true);
        let me = self.clone();
        ask(json!({"cmd": "contacts"}), move |r| {
            me.asking_people.on.set(false);
            *me.people_problem.borrow_mut() = (r["ok"] != true).then(|| format!("Not loaded: {}", why(&r)));
            if r["ok"] != true {
                me.once_more(&r, |p| &p.asking_people, Self::load_people);
                return me.fill_contacts();
            }
            me.asking_people.again.set(0);
            let mut list: Vec<&Value> = array(&r, "list").iter().collect();
            list.sort_by_key(|c| c["starred"] != true);
            *me.people.borrow_mut() = list
                .into_iter()
                .flat_map(|c| {
                    array(c, "numbers").iter().map(|n| Person {
                        name: c["name"].as_str().unwrap_or("").to_string(),
                        number: n["n"].as_str().unwrap_or("").to_string(),
                        kind: n["type"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect();
            me.fill_contacts();
        });
    }

    /// The phone did not answer (it may have been asleep): asks again in a
    /// moment, a few times. A refusal is an answer.
    fn once_more(self: &Rc<Self>, answer: &Value, asking: fn(&Self) -> &Asking, load: fn(&Rc<Self>)) {
        let again = &asking(self).again;
        if answer["unsure"] == true && self.phone.get() && again.get() < 6 {
            again.set(again.get() + 1);
            let me = self.clone();
            glib::timeout_add_seconds_local_once(5, move || {
                // Not when it was read for another reason meanwhile.
                if me.phone.get() && !asking(&me).on.get() && asking(&me).again.get() > 0 {
                    load(&me);
                }
            });
        }
    }

    fn load_calls(self: &Rc<Self>) {
        self.asking_calls.on.set(true);
        let me = self.clone();
        ask(json!({"cmd": "call_log"}), move |r| {
            me.asking_calls.on.set(false);
            me.loaded.set(r["ok"] == true);
            *me.calls_problem.borrow_mut() = (r["ok"] != true).then(|| format!("Calls are not loaded: {}", why(&r)));
            if r["ok"] != true {
                me.once_more(&r, |p| &p.asking_calls, Self::load_calls);
                return me.fill_recents();
            }
            me.asking_calls.again.set(0);
            *me.past.borrow_mut() = array(&r, "list")
                .iter()
                .map(|c| Past {
                    name: c["name"].as_str().unwrap_or("").to_string(),
                    number: c["number"].as_str().unwrap_or("").to_string(),
                    kind: c["type"].as_str().unwrap_or("").to_string(),
                    time: c["time"].as_i64().unwrap_or(0),
                    secs: c["duration"].as_i64().unwrap_or(0),
                })
                .collect();
            me.fill_recents();
        });
    }

    fn load_clips(self: &Rc<Self>) {
        let me = self.clone();
        ask(json!({"cmd": "history"}), move |r| {
            *me.copied.borrow_mut() = array(&r, "list")
                .iter()
                .map(|c| Copied {
                    id: c["id"].as_u64().unwrap_or(0),
                    time: c["time"].as_i64().unwrap_or(0),
                    from: c["from"].as_str().unwrap_or("").to_string(),
                    text: c["text"].as_str().unwrap_or("").to_string(),
                })
                .collect();
            me.fill_clips();
        });
    }

    pub fn on_state(self: &Rc<Self>, st: &Value) {
        let calls = array(st, "calls");
        let audio = &st["audio"];
        // Keys become tones while a call is talked on from here, or on any
        // active call when the phone can play the tones itself.
        let tones = crate::cards::takes_tones(calls, audio);
        self.call.set_sensitive(tones.is_none());
        self.call.set_tooltip_text(tones.is_some().then_some("The keys go into the current call. To call someone else, close the keypad and type the number."));
        let over = tones.is_none();
        *self.tones.borrow_mut() = tones;
        if over {
            self.forget_tones();
        }

        let peers = array(st, "peers");
        let phone = peers.iter().any(|p| p["connected"] == true && array(p, "caps").iter().any(|x| x == "telephony"));
        let problem = if phone {
            None
        } else if peers.is_empty() {
            Some("No phone is paired yet. Open AndroLinx on the phone, and a request to pair appears here.")
        } else if peers.iter().any(|p| p["connected"] == true) {
            Some("The connected device does not share phone calls. It has no SIM, or sharing is off.")
        } else {
            Some("The phone is not connected. Check that it is on the same network and AndroLinx is running on it.")
        };
        self.banner.set_text(problem.unwrap_or(""));
        if self.banner.is_visible() != problem.is_some() {
            self.banner.set_visible(problem.is_some());
            moved();
            self.fit();
        }
        if phone && !self.phone.replace(phone) {
            self.asking_people.again.set(0);
            self.asking_calls.again.set(0);
            // It is there, or there again. What it refuses to give (its call
            // log, for example) is not asked for again and again.
            self.load();
        }
        self.phone.set(phone);

        // The conversations: once a phone shares them, and again whenever
        // a message arrives.
        let sms = st["sms"] == true;
        let arrived = array(st, "messages").len();
        if self.sms.replace(sms) != sms {
            // The same people, but now with (or without) a button to write.
            self.fill_contacts();
            self.fill_recents();
            if self.talk.loaded.get() {
                self.fill_messages();
            }
        }
        if !sms && !self.talk.loaded.get() {
            // Without a phone the banner says what is wrong.
            self.messages.say(if phone { "The phone does not share its text messages. Turn it on in the settings of AndroLinx on the phone." } else { "" });
        }
        self.talk.set_looked_at(self.looked_at());
        self.talk.on_state(st);
        self.badge.set_text(&arrived.to_string());
        self.badge.set_visible(arrived > 0);
        self.read_here();

        let by_hand = st["clipboard_sync"] == false;
        self.send_clip.set_visible(by_hand);
        self.clip_note.set_text(if by_hand { "Pick a text to copy it." } else { "What you copy is sent by itself." });
        let newest = array(st, "clips").first().and_then(|c| c["id"].as_u64());
        if self.newest_clip.replace(newest) != newest {
            self.load_clips();
        }

        // A finished call is in the phone's log a moment later.
        if self.had_calls.replace(!calls.is_empty()) && calls.is_empty() {
            let me = self.clone();
            glib::timeout_add_seconds_local_once(2, move || me.load_calls());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_numbers() {
        assert!(is_number("+49 (151) 55"));
        assert!(is_number("*100#"));
        assert!(!is_number("+"));
        assert!(!is_number("room 2"));
    }

    #[test]
    fn exact_number_first() {
        let person = |name: &str, number: &str| Person { name: name.to_string(), number: number.to_string(), kind: String::new() };
        let people = [person("Alice", "15550101"), person("Bob", "555 0101"), person("Doctor", "0301125"), person("Dora", "777")];
        // Alice is listed first and her number contains Bob's.
        assert_eq!(rank(&people, "5550101"), [1, 0]);
        // Nobody has exactly 112: the number as typed goes before this one.
        assert_eq!(rank(&people, "112"), [2]);
        assert_ne!(to_dial(&people[2].number).as_deref(), Some("112"));
        assert_eq!(rank(&people, "do"), [2, 3]);
    }

    #[test]
    fn finding_people() {
        assert!(matches("Alice Martin", "555 0101", "ali"));
        assert!(matches("Alice Martin", "555 0101", "mar ali"));
        assert!(matches("Alice Martin", "555 0101", "5550"));
        assert!(!matches("Alice Martin", "555 0101", "bob"));
        assert!(!matches("Alice Martin", "555 0101", "999"));
    }
}
