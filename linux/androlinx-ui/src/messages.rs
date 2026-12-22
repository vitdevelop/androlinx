//! One conversation of the phone panel, with a field to answer through the
//! phone, and the list of conversations the other pages show.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::prelude::*;
use serde_json::{json, Value};

use crate::{
    ask,
    cards::array,
    numbers::{best_match, same_number, to_dial},
    replies::{News, Replies, Reply},
    why,
    widgets::{button, hbox, hinted, icon_button, label, line, vbox, when_exactly},
};

/// A conversation as the phone lists it.
#[derive(Clone)]
pub struct Thread {
    /// The phone it is on. Another phone may use the same id.
    pub peer: String,
    pub id: String,
    pub address: String,
    pub name: String,
    /// The last message, on one line.
    pub text: String,
    pub out: bool,
    pub unread: bool,
    pub time: i64,
}

/// The conversation on the screen.
#[derive(Clone)]
struct Open {
    /// Empty for a new one.
    thread: String,
    /// The phone it is on. Not known for a new one: the daemon takes one then.
    peer: Option<String>,
    address: String,
    name: String,
}

type Told = RefCell<Option<Rc<dyn Fn()>>>;
type Word = RefCell<Option<Rc<dyn Fn(&str)>>>;

pub struct Conversation {
    pub root: gtk::Box,
    pub compose: gtk::Entry,
    title: gtk::Label,
    number: gtk::Label,
    bubbles: gtk::Box,
    /// What the bubbles show.
    shown: RefCell<Option<Value>>,
    /// When the phone was asked for that, in ms by this computer's clock.
    shown_at: Cell<i64>,
    /// The phone did not answer when it was asked for them last.
    stale: Cell<bool>,
    scroll: gtk::ScrolledWindow,
    submit: gtk::Button,
    call: gtk::Button,
    status: gtk::Label,
    open: RefCell<Option<Open>>,
    /// Those of all phones together, newest first.
    pub threads: RefCell<Vec<Thread>>,
    pub loaded: Cell<bool>,
    /// The phones whose conversations were read, and when they were asked.
    read: RefCell<HashMap<String, i64>>,
    /// The daemon has told which phones there are.
    started: Cell<bool>,
    /// Why the conversations of a phone are not listed, when they are not.
    problems: RefCell<BTreeMap<String, String>>,
    /// What stood in the field when the conversation was opened, and when.
    given: RefCell<(String, Option<Instant>)>,
    /// The field to answer, and what stands there for a sender without a number.
    answer: gtk::Box,
    no_answer: gtk::Label,
    replies: Rc<Replies>,
    /// Arrived messages as the daemon tells them; the ids of those that the
    /// phone was asked about, and of those that are in its list by now.
    inbox: RefCell<Vec<Value>>,
    asked: RefCell<Vec<u64>>,
    in_list: RefCell<Vec<u64>>,
    /// How often the phone was asked again for one that it announced but had
    /// not listed yet.
    again: Cell<u32>,
    /// How many answers are still to come.
    loading: Cell<usize>,
    looked_at: Cell<bool>,
    /// The connected phones that share their messages: id and name.
    phones: RefCell<Vec<(String, String)>>,
    listed: Told,
    closed: Told,
    failed: Word,
}

fn id(m: &Value) -> Option<u64> {
    m["id"].as_u64()
}

/// The words are the same, whatever is between them.
fn same_words(arrived: &Value, text: &str) -> bool {
    one_line(text) == one_line(arrived["text"].as_str().unwrap_or(""))
}

/// The phone was asked long enough after a message arrived: its messaging app
/// has stored it by then. `read` is when it was asked, by this computer's clock.
fn had_time(arrived: &Value, read: i64) -> bool {
    arrived["at"].as_i64().is_some_and(|at| read - at > 5_000)
}

/// Whether an arrived message is in its conversation, as that was read from the
/// phone. The same words from yesterday ("ok") are not it, and when they came
/// twice in a minute they have to be there twice. The clocks of the phone and
/// of its network may differ: then the words count once it has had the time.
fn is_in(arrived: &Value, list: &[Value], read: i64) -> bool {
    let told = arrived["time"].as_i64().unwrap_or(i64::MAX);
    let same: Vec<i64> = list.iter().filter(|m| m["out"] != true && same_words(arrived, m["text"].as_str().unwrap_or(""))).map(|m| m["time"].as_i64().unwrap_or(0)).collect();
    let lately = same.iter().filter(|t| **t >= told.saturating_sub(60_000)).count() as u64;
    lately >= arrived["same"].as_u64().unwrap_or(1) || had_time(arrived, read) && !same.is_empty()
}

/// The same, judging by the last message of the conversation alone.
fn is_last_or_older(arrived: &Value, last: &Thread, read: i64) -> bool {
    let told = arrived["time"].as_i64().unwrap_or(i64::MAX);
    // One's own message can go out in the very moment this one arrives.
    let newer = last.time >= told && (!last.out || had_time(arrived, read));
    let clocks = if arrived["same"].as_u64().unwrap_or(1) > 1 { 1_000 } else { 60_000 };
    newer || !last.out && same_words(arrived, &last.text) && (had_time(arrived, read) || last.time >= told.saturating_sub(clocks))
}

fn now() -> i64 {
    glib::real_time() / 1000
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tell(t: &Told) {
    let f = t.borrow().clone();
    if let Some(f) = f {
        f();
    }
}

impl Conversation {
    /// `dial`: calls a number, with the phone that has this id if one is given.
    pub fn new(dial: impl Fn(&str, Option<&str>) + 'static) -> Rc<Self> {
        let root = vbox(8);
        root.set_margin(12);
        let head = hbox(4);
        let names = vbox(0);
        let title = line("", "strong");
        let number = line("", "sub");
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        names.add(&title);
        names.add(&number);

        let bubbles = vbox(6);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.add(&bubbles);
        let status = label("", "sub");
        status.set_no_show_all(true);

        let compose = gtk::Entry::new();
        let answer = hbox(8);
        let no_answer = label("This sender has no number, so there is no way to answer.", "sub");
        no_answer.set_no_show_all(true);

        let c = Rc::new_cyclic(|me: &std::rc::Weak<Self>| {
            let on = |f: fn(&Rc<Self>)| {
                let me = me.clone();
                move || {
                    if let Some(c) = me.upgrade() {
                        f(&c);
                    }
                }
            };
            head.add(&icon_button("back", "Back", "round", on(|c| c.close())));
            head.add(&names);
            let who = me.clone();
            let call = icon_button("phone", "Call", "round call", move || {
                let to = who.upgrade().and_then(|c| c.open.borrow().clone());
                if let Some(o) = to {
                    dial(&o.address, o.peer.as_deref());
                }
            });
            call.set_no_show_all(true);
            // Its icon still has to be shown.
            call.children().iter().for_each(gtk::prelude::WidgetExt::show_all);
            head.add(&call);
            let submit = button("Send", "big good", on(|c| c.submit()));
            let enter = on(|c| {
                if !c.is_same_enter() {
                    c.submit();
                }
            });
            compose.connect_activate(move |_| enter());
            let typed = me.clone();
            compose.connect_changed(move |e| {
                if let (Some(c), text) = (typed.upgrade(), e.text().to_string()) {
                    if let Some(a) = c.address() {
                        c.replies.typed(&a, &text);
                        if text.is_empty() && matches!(c.replies.state(&a), Some(Reply::Failed(_))) {
                            // Deleted on purpose: the message that could not be
                            // sent is given up with it.
                            c.replies.put_away(&a);
                        }
                    }
                }
            });
            Self {
                root: root.clone(),
                compose: compose.clone(),
                title,
                number,
                bubbles,
                shown: RefCell::new(None),
                shown_at: Cell::new(0),
                stale: Cell::new(false),
                scroll: scroll.clone(),
                submit,
                call,
                status: status.clone(),
                open: RefCell::new(None),
                threads: RefCell::new(Vec::new()),
                loaded: Cell::new(false),
                read: RefCell::default(),
                started: Cell::new(false),
                problems: RefCell::default(),
                given: RefCell::default(),
                answer: answer.clone(),
                no_answer: no_answer.clone(),
                replies: Rc::default(),
                inbox: RefCell::new(Vec::new()),
                asked: RefCell::new(Vec::new()),
                in_list: RefCell::new(Vec::new()),
                again: Cell::new(0),
                loading: Cell::new(0),
                looked_at: Cell::new(false),
                phones: RefCell::default(),
                listed: RefCell::new(None),
                closed: RefCell::new(None),
                failed: RefCell::new(None),
            }
        });
        root.add(&head);
        root.add(&scroll);
        root.add(&status);
        answer.add(&hinted(&compose, "Text message", 12));
        answer.add(&c.submit);
        root.add(&answer);
        root.add(&no_answer);
        c
    }

    /// Whether somebody is looking at the window.
    pub fn set_looked_at(&self, on: bool) {
        if self.looked_at.replace(on) != on && on {
            self.show_reply(false);
        }
    }

    /// The conversation was scrolled.
    pub fn connect_scrolled(&self, f: impl Fn() + 'static) {
        self.scroll.vadjustment().connect_value_changed(move |_| f());
    }

    /// `listed`: the conversations were read; `closed`: "Back" was pressed;
    /// `failed`: a message could not be sent and its conversation is not open.
    pub fn connect(&self, listed: impl Fn() + 'static, closed: impl Fn() + 'static, failed: impl Fn(&str) + 'static) {
        *self.listed.borrow_mut() = Some(Rc::new(listed));
        *self.closed.borrow_mut() = Some(Rc::new(closed));
        *self.failed.borrow_mut() = Some(Rc::new(failed));
    }

    /// Asks for the conversations again in a moment, a few times at most, if
    /// something is still missing then.
    fn once_more(self: &Rc<Self>, ms: u64) {
        if self.again.get() < 4 {
            self.again.set(self.again.get() + 1);
            let me = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                if me.is_missing() {
                    me.load();
                }
            });
        }
    }

    /// Something should be on the screen and is not: conversations, the open
    /// one, or an arrived message.
    fn is_missing(&self) -> bool {
        let unread = |m: &Value| !self.is_listed(m) || self.shows(m) && !self.is_shown(m);
        !self.problems.borrow().is_empty() || self.stale.get() || self.inbox.borrow().iter().any(unread)
    }

    /// A message has arrived since the conversations were asked for.
    fn news(&self) -> bool {
        let asked = self.asked.borrow();
        self.inbox.borrow().iter().filter_map(id).any(|id| !asked.contains(&id))
    }

    /// An arrived message can be seen in the conversations by now.
    pub fn is_listed(&self, m: &Value) -> bool {
        id(m).is_some_and(|id| self.in_list.borrow().contains(&id))
    }

    /// An arrived message is among those of the open conversation on the screen.
    pub fn is_shown(&self, m: &Value) -> bool {
        let shown = self.shown.borrow();
        self.shows(m) && shown.as_ref().is_some_and(|s| is_in(m, array(s, "list"), self.shown_at.get()))
    }

    /// An arrived message belongs to the open conversation.
    pub fn shows(&self, m: &Value) -> bool {
        self.open.borrow().as_ref().is_some_and(|o| {
            let here = o.peer.as_deref().is_none_or(|p| m["peer"].as_str() == Some(p));
            here && m["address"].as_str().is_some_and(|a| same_number(a, &o.address))
        })
    }

    /// Why conversations are missing in the list, if any are.
    pub fn problem(&self) -> Option<String> {
        let phones = self.phones.borrow();
        let problems = self.problems.borrow();
        let all: Vec<String> = problems
            .iter()
            .map(|(peer, why)| match phones.iter().find(|p| p.0 == *peer) {
                Some((_, name)) if phones.len() > 1 => format!("Not loaded from {name}: {why}"),
                _ => format!("Not loaded: {why}"),
            })
            .collect();
        (!all.is_empty()).then(|| all.join("\n"))
    }

    /// A new state of the daemon: how the messages on their way are doing, and
    /// which ones have arrived.
    pub fn on_state(self: &Rc<Self>, st: &Value) {
        self.inbox.replace(array(st, "messages").to_vec());
        if self.news() {
            self.again.set(0);
        }
        let open = self.address();
        let is_open = |who: &str| open.as_ref().is_some_and(|a| same_number(a, who));
        let mut sent = false;
        let (news, elsewhere) = self.replies.update(st);
        for news in news {
            match news {
                News::Sent(who) => {
                    sent = true;
                    if is_open(&who) {
                        self.show_reply(true);
                    }
                }
                News::Failed { who, name, failure } if !is_open(&who) => {
                    let f = self.failed.borrow().clone();
                    if let Some(f) = f {
                        f(&failure.sentence(&name));
                    }
                }
                News::Failed { .. } => {}
            }
        }
        // Also when the conversation was opened before the daemon told what was
        // typed in it.
        self.show_reply(elsewhere);
        let text = |p: &Value, k: &str| p[k].as_str().unwrap_or("").to_string();
        let mut phones: Vec<(String, String)> =
            array(st, "peers").iter().filter(|p| p["connected"] == true && array(p, "caps").iter().any(|c| c == "sms")).map(|p| (text(p, "id"), text(p, "name"))).collect();
        phones.sort();
        let before = self.phones.replace(phones.clone());
        if !self.started.replace(true) || phones != before {
            self.explain();
        }
        if phones != before {
            // Without any phone the panel says so, and why there is no news.
            let told = self.problems.borrow().len();
            if !phones.is_empty() {
                self.problems.borrow_mut().retain(|peer, _| phones.iter().any(|p| p.0 == *peer));
            }
            if self.problems.borrow().len() != told {
                tell(&self.listed);
            }
            let open = self.open.borrow().clone();
            if let Some(o) = open {
                self.name(&o);
            }
        }
        let new = phones.iter().any(|p| !before.iter().any(|b| b.0 == p.0));
        if new || !phones.is_empty() && self.loading.get() == 0 && self.news() {
            self.load();
        }
        if sent {
            // The phone stores it a moment after sending.
            let me = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(800), move || me.load());
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.borrow().is_some()
    }

    pub fn close(&self) {
        *self.open.borrow_mut() = None;
        self.stale.set(false);
        tell(&self.closed);
    }

    /// Reads the conversations (and the open one) from the phones again.
    pub fn load(self: &Rc<Self>) {
        self.asked.replace(self.inbox.borrow().iter().filter_map(id).collect());
        let phones = self.phones.borrow().clone();
        self.loading.set(self.loading.get() + phones.len());
        for (peer, _) in phones {
            self.load_from(peer);
        }
        self.load_thread();
    }

    fn load_from(self: &Rc<Self>, peer: String) {
        let (me, read) = (self.clone(), now());
        ask(json!({"cmd": "sms_threads", "peer": peer}), move |r| {
            me.loading.set(me.loading.get().saturating_sub(1));
            me.fill(&peer, &r, read);
            if me.loading.get() > 0 {
                return;
            }
            if !me.problems.borrow().is_empty() {
                // The phone may be on its way back; when it is, that is a
                // reason of its own to ask again.
                if !me.phones.borrow().is_empty() {
                    me.once_more(4000);
                }
            } else if me.news() {
                // One has arrived while the phone was asked.
                me.load();
            } else if me.is_missing() {
                // The phone tells of a message a moment before its messaging
                // app has stored it.
                me.once_more(1500);
            } else {
                me.again.set(0);
            }
        });
    }

    fn load_thread(self: &Rc<Self>) {
        let Some(Open { thread, peer, .. }) = self.open.borrow().clone() else { return };
        if thread.is_empty() {
            return;
        }
        let (me, read) = (self.clone(), now());
        ask(json!({"cmd": "sms_thread", "arg": thread, "peer": peer}), move |r| {
            if me.open.borrow().as_ref().is_some_and(|o| o.thread == thread && o.peer == peer) {
                me.show(&r, read);
            }
        });
    }

    /// `read`: when the phone was asked.
    fn fill(self: &Rc<Self>, peer: &str, reply: &Value, read: i64) {
        // A slow answer that a later one has overtaken knows less.
        if self.read.borrow().get(peer).is_some_and(|last| *last > read) {
            return;
        }
        if reply["ok"] != true {
            // A phone that is gone by now is none to wait for.
            if !self.phones.borrow().iter().any(|p| p.0 == peer) {
                return;
            }
            // Keep what is already listed; only say why it is not fresh.
            self.problems.borrow_mut().insert(peer.to_string(), why(reply));
            self.explain();
            return tell(&self.listed);
        }
        self.problems.borrow_mut().remove(peer);
        self.loaded.set(true);
        self.read.borrow_mut().insert(peer.to_string(), read);
        let mut threads: Vec<Thread> = array(reply, "list")
            .iter()
            .map(|t| {
                let address = t["address"].as_str().unwrap_or("").to_string();
                Thread {
                    peer: peer.to_string(),
                    id: t["thread"].as_str().unwrap_or("").to_string(),
                    name: t["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&address).to_string(),
                    address,
                    text: one_line(t["text"].as_str().unwrap_or("")),
                    out: t["out"] == true,
                    unread: t["unread"].as_u64().unwrap_or(0) > 0,
                    time: t["time"].as_i64().unwrap_or(0),
                }
            })
            .collect();
        threads.extend(self.threads.borrow().iter().filter(|t| t.peer != peer).cloned());
        threads.sort_by_key(|t| std::cmp::Reverse(t.time));
        *self.threads.borrow_mut() = threads.clone();
        // Which arrived messages are there by now.
        let inbox = self.inbox.borrow().clone();
        let (here, others): (Vec<&Value>, Vec<&Value>) = inbox.iter().partition(|m| m["peer"].as_str() == Some(peer));
        let is_listed = |m: &&&Value| {
            let from = m["address"].as_str().unwrap_or("");
            threads.iter().any(|t| t.peer == peer && same_number(&t.address, from) && is_last_or_older(m, t, read))
        };
        let mut listed: Vec<u64> = here.iter().filter(is_listed).filter_map(|m| id(m)).collect();
        listed.extend(others.iter().filter(|m| self.is_listed(m)).filter_map(|m| id(m)));
        self.in_list.replace(listed);
        // A conversation opened by number may have got its thread by now.
        let pending = self.open.borrow().clone().filter(|o| o.thread.is_empty());
        if let Some(o) = pending {
            if let Some(t) = self.find(&o.address, o.peer.as_deref()) {
                let o = Open { thread: t.id, peer: Some(t.peer), address: o.address, name: t.name };
                self.name(&o);
                *self.open.borrow_mut() = Some(o);
                self.load_thread();
            } else {
                self.explain();
            }
        }
        tell(&self.listed);
    }

    /// What stands in the open conversation when the phone has none with this
    /// number, or was not asked yet.
    fn explain(&self) {
        let Some(open) = self.open.borrow().clone().filter(|o| o.thread.is_empty()) else { return };
        let phones: Vec<String> = self.phones.borrow().iter().map(|p| p.0.clone()).filter(|p| open.peer.as_ref().is_none_or(|x| x == p)).collect();
        let text = if !self.started.get() {
            "Loading…".to_string()
        } else if phones.is_empty() {
            "Not loaded: no connected phone shares its text messages".to_string()
        } else if phones.iter().all(|p| self.read.borrow().contains_key(p)) {
            "No messages with this number yet.".to_string()
        } else {
            self.problem().unwrap_or_else(|| "Loading…".to_string())
        };
        for child in self.bubbles.children() {
            self.bubbles.remove(&child);
        }
        self.bubbles.add(&label(&text, "sub"));
        self.bubbles.show_all();
    }

    /// The conversation with a number, if there is one, on this phone or, when
    /// none is given, on any.
    fn find(&self, address: &str, peer: Option<&str>) -> Option<Thread> {
        let threads = self.threads.borrow();
        let here: Vec<&Thread> = threads.iter().filter(|t| peer.is_none_or(|p| p == t.peer)).collect();
        best_match(here.iter().map(|t| t.address.as_str()), address).map(|i| here[i].clone())
    }

    /// The name and the number on top, and the phone when there are several.
    fn name(&self, Open { name, address, peer, .. }: &Open) {
        let known = !name.is_empty() && name != address;
        self.title.set_text(if known { name } else { address });
        let phones = self.phones.borrow();
        let on = phones.iter().find(|p| phones.len() > 1 && Some(&p.0) == peer.as_ref()).map(|p| format!("on {}", p.1));
        let below: Vec<String> = known.then(|| address.clone()).into_iter().chain(on).collect();
        self.number.set_text(&below.join(", "));
        self.number.set_visible(!below.is_empty());
        let number = to_dial(address).is_some();
        self.call.set_visible(number);
        self.answer.set_visible(number);
        self.no_answer.set_visible(!number);
    }

    /// The newest message is in view.
    pub fn at_end(&self) -> bool {
        let a = self.scroll.vadjustment();
        a.value() + a.page_size() > a.upper() - 40.0
    }

    fn show(self: &Rc<Self>, reply: &Value, read: i64) {
        if self.shown_at.get() > read {
            return;
        }
        self.stale.set(reply["unsure"] == true);
        if self.stale.get() {
            // It may have been asleep.
            self.once_more(4000);
        }
        // Read again without anything new: whoever reads or marks something
        // here is not disturbed.
        if self.shown.borrow().as_ref() == Some(reply) {
            self.shown_at.set(read);
            return tell(&self.listed);
        }
        // Better the messages as they were than none.
        if reply["ok"] != true && self.shown.borrow().as_ref().is_some_and(|s| s["ok"] == true) {
            return;
        }
        let at_end = self.shown.borrow().is_none() || self.at_end();
        *self.shown.borrow_mut() = Some(reply.clone());
        self.shown_at.set(read);
        for child in self.bubbles.children() {
            self.bubbles.remove(&child);
        }
        if reply["ok"] != true {
            self.bubbles.add(&label(&format!("Not loaded: {}", why(reply)), "sub"));
            self.bubbles.show_all();
            return;
        }
        for m in array(reply, "list") {
            let out = m["out"] == true;
            let b = vbox(2);
            b.style_context().add_class(if out { "bubble-out" } else { "bubble-in" });
            let text = label(m["text"].as_str().unwrap_or(""), "msg");
            text.set_selectable(true);
            text.set_can_focus(false);
            text.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
            text.set_max_width_chars(28);
            let failed = if m["failed"] == true { "Not sent, " } else { "" };
            b.add(&text);
            b.add(&label(&format!("{failed}{}", when_exactly(m["time"].as_i64().unwrap_or(0))), "msgtime"));
            b.set_halign(if out { gtk::Align::End } else { gtk::Align::Start });
            self.bubbles.add(&b);
        }
        self.bubbles.show_all();
        // Arrived messages may be on the screen now.
        tell(&self.listed);
        if !at_end {
            return;
        }
        // To the newest message, once the list has its new height.
        let scroll = self.scroll.clone();
        glib::timeout_add_local_once(Duration::from_millis(30), move || {
            let a = scroll.vadjustment();
            a.set_value(a.upper() - a.page_size());
        });
    }

    /// The number of the open conversation.
    pub fn address(&self) -> Option<String> {
        self.open.borrow().as_ref().map(|o| o.address.clone())
    }

    /// Opens a conversation: the one with this id, else the one with this
    /// number, else a new one; on this phone, or on any when none is given.
    pub fn open(self: &Rc<Self>, thread: Option<&str>, peer: Option<&str>, address: &str, name: &str) {
        let here = |t: &&Thread| peer.is_none_or(|p| p == t.peer);
        let listed = thread.and_then(|id| self.threads.borrow().iter().filter(here).find(|t| t.id == id).cloned());
        let known = listed.or_else(|| self.find(address, peer));
        let new = known.is_none();
        let (thread, peer, name) = known.map_or((String::new(), peer.map(str::to_string), name.to_string()), |t| (t.id, Some(t.peer), t.name));
        let o = Open { thread, peer, address: address.to_string(), name };
        self.name(&o);
        *self.open.borrow_mut() = Some(o);
        for child in self.bubbles.children() {
            self.bubbles.remove(&child);
        }
        *self.shown.borrow_mut() = None;
        self.shown_at.set(0);
        self.stale.set(false);
        self.again.set(0);
        self.show_reply(true);
        *self.given.borrow_mut() = (self.compose.text().to_string(), Some(Instant::now()));
        if new {
            self.explain();
            // Its thread, if the list was not loaded yet.
            self.load();
        } else {
            self.load_thread();
        }
    }

    /// Brings the field and the line above it up to date with what is known
    /// about the open conversation; `text`: also what is in the field.
    fn show_reply(&self, text: bool) {
        let Some(address) = self.address() else { return };
        if text {
            self.compose.set_text(&self.replies.draft(&address));
            self.compose.set_position(-1);
        }
        let reply = self.replies.state(&address);
        let was = self.answer.is_sensitive();
        self.answer.set_sensitive(reply != Some(Reply::Sending));
        let ctx = self.status.style_context();
        ctx.remove_class("badink");
        let note = match reply {
            Some(Reply::Sending) => "Sending…".to_string(),
            Some(Reply::Failed(failure)) => {
                ctx.add_class("badink");
                if self.looked_at.get() {
                    self.replies.seen(&address);
                }
                failure.sentence("")
            }
            None => String::new(),
        };
        self.status.set_text(&note);
        self.status.set_visible(!note.is_empty());
        if !was && self.answer.is_sensitive() {
            // It had the keyboard until it was switched off for the sending.
            self.compose.grab_focus_without_selecting();
        }
    }

    /// The Enter that has opened the conversation, pressed twice or held down,
    /// must not send what was left in the field.
    fn is_same_enter(&self) -> bool {
        let mut given = self.given.borrow_mut();
        let same = given.1.is_some_and(|t| t.elapsed() < Duration::from_millis(800)) && self.compose.text() == given.0.as_str();
        if same {
            given.1 = Some(Instant::now());
        }
        same
    }

    fn submit(self: &Rc<Self>) {
        let Some(Open { peer, address, name, .. }) = self.open.borrow().clone() else { return };
        let me = self.clone();
        self.replies.send(&address, &name, &self.compose.text(), &json!(peer), &[], move || me.show_reply(false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000_000;
    const DAY: i64 = 86_400_000;

    fn arrived(text: &str, time: i64, same: u64) -> Value {
        json!({"text": text, "time": time, "at": NOW, "same": same})
    }

    fn stored(text: &str, out: bool, time: i64) -> Value {
        json!({"text": text, "out": out, "time": time})
    }

    #[test]
    fn the_same_words_again() {
        let ok = arrived("ok", NOW, 1);
        let yesterday = stored("ok", false, NOW - DAY);
        // Read too early, and later: only what was read after it arrived counts,
        // however long ago that is.
        assert!(!is_in(&ok, std::slice::from_ref(&yesterday), NOW + 100));
        assert!(is_in(&ok, &[yesterday, stored(" ok\n", false, NOW - 3)], NOW + 100));
        // One's own "ok" is not the one that arrived.
        assert!(!is_in(&ok, &[stored("ok", true, NOW - 3)], NOW + 100));
        // Twice in a minute: it has to be there twice.
        let again = arrived("ok", NOW, 2);
        let first = stored("ok", false, NOW - 20_000);
        assert!(!is_in(&again, std::slice::from_ref(&first), NOW + 100));
        assert!(is_in(&again, &[first, stored("ok", false, NOW - 3)], NOW + 100));
    }

    #[test]
    fn another_clock() {
        // The clock of the network is an hour ahead.
        let ahead = arrived("ok", NOW + 3_600_000, 1);
        assert!(!is_in(&ahead, &[stored("ok", false, NOW)], NOW + 100));
        assert!(is_in(&ahead, &[stored("ok", false, NOW)], NOW + 6_000));
        assert!(!is_in(&ahead, &[stored("hello", false, NOW)], NOW + 6_000));
    }

    #[test]
    fn by_the_last_message() {
        let last = |text: &str, out: bool, time: i64| Thread { peer: String::new(), id: String::new(), address: String::new(), name: String::new(), text: text.to_string(), out, unread: false, time };
        let ok = arrived("ok", NOW, 1);
        assert!(!is_last_or_older(&ok, &last("ok", false, NOW - DAY), NOW + 100));
        assert!(is_last_or_older(&ok, &last("ok", false, NOW - 3), NOW + 100));
        assert!(is_last_or_older(&ok, &last("Are you there?", false, NOW + 9), NOW + 100));
        assert!(!is_last_or_older(&ok, &last("Are you there?", false, NOW - 900), NOW + 100));
        // A message of one's own, sent while this one arrived.
        assert!(!is_last_or_older(&ok, &last("On my way", true, NOW + 9), NOW + 100));
        assert!(is_last_or_older(&ok, &last("On my way", true, NOW + 9), NOW + 6_000));
        assert!(!is_last_or_older(&arrived("ok", NOW, 2), &last("ok", false, NOW - 20_000), NOW + 100));
    }
}
