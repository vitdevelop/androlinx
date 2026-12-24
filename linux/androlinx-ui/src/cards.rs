//! The cards: calls, arrived messages and pairing requests. The popup shows
//! all of them, the phone panel only calls and pairing requests.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::prelude::*;
use serde_json::{json, Value};

use crate::{
    icons::icon,
    numbers::{same_number, to_dial},
    replies::{News, Replies, Reply},
    send,
    widgets::{avatar, button, clock, hbox, hinted, icon_button, is_meant, label, line, moved, tile, vbox},
};

/// The keypad of a call.
struct Pad {
    /// `Call::key` of the call, and its phone.
    call: String,
    peer: String,
    /// The tones sent so far.
    sent: String,
}

type Open = Box<dyn Fn(&str, &str)>;
type Pressed = RefCell<Option<Rc<dyn Fn(bool)>>>;
type Changed = RefCell<Option<Rc<dyn Fn(usize)>>>;

pub struct Cards {
    pub list: gtk::Box,
    /// In the phone panel: shows every call, also those taken on the phone,
    /// and no messages (they have their own page).
    panel: bool,
    /// The card of a call has "Make this small" and "Hide".
    can_put_away: bool,
    /// Refreshes the running times, once a second.
    ticks: RefCell<Vec<Box<dyn Fn()>>>,
    /// The call whose keypad is open, with the tones sent so far. It belongs
    /// to that call only: the next one must not show what was typed in it.
    pad: RefCell<Option<Pad>>,
    replies: Rc<Replies>,
    /// When a conversation was opened last: a double click opens one, too.
    opened: Cell<Option<Instant>>,
    /// The number whose reply field has the keyboard.
    typing: RefCell<Option<String>>,
    /// Which cards there are, and what is on them.
    layout: RefCell<Value>,
    /// The number whose reply field is on the screen.
    field_of: RefCell<Option<String>>,
    last: RefCell<Value>,
    /// Opens a conversation in the panel.
    open: Open,
    /// Told the number of cards after each change.
    changed: Changed,
    /// A card with a reply field is shown.
    reply_shown: Cell<bool>,
    /// Told when the reply field is clicked, and when the pointer moves in it
    /// or leaves it.
    pressed: Pressed,
    in_field: Cell<bool>,
}

pub fn array<'a>(st: &'a Value, key: &str) -> &'a [Value] {
    st[key].as_array().map_or(&[], Vec::as_slice)
}

fn who(call: &Value) -> String {
    let name = call["name"].as_str().unwrap_or("");
    let number = call["number"].as_str().unwrap_or("");
    match (name.is_empty(), number.is_empty()) {
        (false, _) => name.to_string(),
        (true, false) => number.to_string(),
        (true, true) => "Unknown number".to_string(),
    }
}

/// Text of several lines in a card. Its width is fixed: the window would
/// otherwise be as tall as the text is at its narrowest, and the empty rest
/// would catch the clicks meant for what is behind it.
fn para(text: &str, class: &str) -> gtk::Label {
    let l = label(text, class);
    l.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_size_request(crate::WIDTH - 30, -1);
    l
}

fn now_ms() -> i64 {
    glib::real_time() / 1000
}

fn seconds_left(until: i64) -> f64 {
    ((until - now_ms()) as f64 / 1000.0).max(0.0)
}

/// "105883" is easier to compare as "105 883".
fn spaced(code: &str) -> String {
    if code.len() == 6 && code.is_ascii() {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_string()
    }
}

/// Whether something waits for an answer: a call that rings or a device
/// that asks to be paired.
pub fn urgent(st: &Value) -> bool {
    array(st, "calls").iter().any(|c| c["state"] == "ringing" && c["hidden"] != true) || array(st, "pairing").iter().any(|p| p["accepted"] != true)
}

/// The phone whose call is up and takes tones; the one that is talked on here
/// first, when two phones have one.
pub fn takes_tones(calls: &[Value], audio: &Value) -> Option<String> {
    let mut up: Vec<Call> = calls.iter().map(Call::new).filter(|c| c.state() != "held" && c.takes_tones(audio)).collect();
    up.sort_by_key(|c| audio["on"] != true || audio["peer"] != c.c["peer"]);
    up.first().map(|c| c.peer.clone())
}

/// Who wrote, in the order of their last messages: number, name, messages.
type Sender<'a> = (String, String, Vec<&'a Value>);

fn senders(inbox: &[Value]) -> Vec<Sender<'_>> {
    let mut out: Vec<Sender> = Vec::new();
    for m in inbox {
        let address = m["address"].as_str().unwrap_or("");
        let name = m["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(address);
        let mut s = match out.iter().position(|s| s.0 == address) {
            Some(i) => out.remove(i),
            None => (address.to_string(), name.to_string(), Vec::new()),
        };
        s.2.push(m);
        out.push(s);
    }
    out
}

/// The calls in progress, one card each, with the calls on hold in the card of
/// the call that is up on the same phone. Two phones can each have one up.
fn grouped<'a, 'b>(shown: &'b [Call<'a>]) -> Vec<(&'b Call<'a>, Vec<&'b Call<'a>>)> {
    let mut cards: Vec<(&Call, Vec<&Call>)> = shown.iter().filter(|c| !matches!(c.state(), "ringing" | "held")).map(|c| (c, Vec::new())).collect();
    for h in shown.iter().filter(|c| c.state() == "held") {
        match cards.iter_mut().find(|(c, _)| c.peer == h.peer) {
            Some((_, held)) => held.push(h),
            None => cards.push((h, Vec::new())),
        }
    }
    cards
}

/// Slider for how loud the caller is on this computer.
fn volume_row(current: f64, changed: impl Fn(f64) + 'static) -> gtk::Box {
    let row = hbox(10);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.5, 5.0, 0.25);
    scale.set_value(current);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.set_can_focus(false);
    scale.set_tooltip_text(Some("How loud the caller is"));
    scale.connect_value_changed(move |s| {
        send(json!({"cmd": "volume", "value": s.value()}));
        changed(s.value());
    });
    row.add(&icon("volume", 16));
    row.add(&scale);
    row
}

/// What the current call can do, and the command for each action.
struct Call<'a> {
    c: &'a Value,
    peer: String,
    id: String,
}

impl<'a> Call<'a> {
    fn new(c: &'a Value) -> Self {
        Self { c, peer: c["peer"].as_str().unwrap_or("").to_string(), id: c["id"].as_str().unwrap_or("").to_string() }
    }
    fn state(&self) -> &str {
        self.c["state"].as_str().unwrap_or("")
    }
    fn can(&self, what: &str) -> bool {
        array(self.c, "can").iter().any(|x| x == what)
    }
    /// On a phone with call control every action names its call.
    fn act(&self, action: &str) -> impl Fn() + 'static {
        let cmd = if self.c["control"] == true {
            json!({"cmd": "call", "action": action, "peer": self.peer, "id": self.id})
        } else {
            json!({"cmd": "call", "action": action, "peer": self.peer})
        };
        move || send(cmd.clone())
    }
    fn key(&self) -> String {
        format!("{}/{}", self.peer, self.id)
    }
    /// Tones need the call's sound here, or a phone that can play them. A
    /// call on hold keeps its keypad for when it is taken back.
    fn takes_tones(&self, audio: &Value) -> bool {
        let here = audio["peer"] == self.c["peer"] && audio["on"] == true && audio["listen_only"] != true;
        match self.state() {
            "held" => true,
            "active" => here || self.c["control"] == true,
            // Some menus play before the call counts as answered.
            "dialing" => here,
            _ => false,
        }
    }
    fn since(&self) -> Option<i64> {
        self.c["since"].as_i64()
    }
}

impl Cards {
    /// `can_put_away`: a call can be folded or put away from here; a panel
    /// closes then. `open`: shows the messages with an address in the panel, on
    /// the phone with this id if it is not empty.
    pub fn new(panel: bool, can_put_away: bool, open: impl Fn(&str, &str) + 'static) -> Rc<Self> {
        let cards = Rc::new(Self {
            list: vbox(10),
            panel,
            can_put_away,
            ticks: RefCell::new(Vec::new()),
            pad: RefCell::new(None),
            replies: Rc::default(),
            opened: Cell::new(None),
            typing: RefCell::new(None),
            layout: RefCell::new(Value::Null),
            field_of: RefCell::new(None),
            last: RefCell::new(Value::Null),
            open: Box::new(open),
            changed: RefCell::new(None),
            reply_shown: Cell::new(false),
            pressed: RefCell::new(None),
            in_field: Cell::new(false),
        });
        let c = cards.clone();
        glib::timeout_add_seconds_local(1, move || {
            for tick in c.ticks.borrow().iter() {
                tick();
            }
            glib::ControlFlow::Continue
        });
        cards
    }

    pub fn connect_changed(&self, f: impl Fn(usize) + 'static) {
        *self.changed.borrow_mut() = Some(Rc::new(f));
    }

    pub fn connect_pressed(&self, f: impl Fn(bool) + 'static) {
        *self.pressed.borrow_mut() = Some(Rc::new(f));
    }

    fn tell_pressed(&self, clicked: bool) {
        let f = self.pressed.borrow().clone();
        if let Some(f) = f {
            f(clicked);
        }
    }

    /// The pointer was moved into the reply field.
    pub fn in_field(&self) -> bool {
        self.in_field.get()
    }

    /// Whether there is a field to type a reply into, and whether that is
    /// being done.
    pub fn reply_field(&self) -> (bool, bool) {
        (self.reply_shown.get(), self.typing.borrow().is_some())
    }

    /// Whether messages have arrived that nobody has read.
    pub fn has_messages(&self) -> bool {
        !array(&self.last.borrow(), "messages").is_empty()
    }

    /// The last state of the daemon.
    pub fn state(&self) -> std::cell::Ref<'_, Value> {
        self.last.borrow()
    }

    /// The keypad of the call that is up now is open.
    pub fn pad_open(&self) -> bool {
        array(&self.last.borrow(), "calls").iter().map(Call::new).any(|c| c.state() == "active" && self.pad_of(&c))
    }

    fn pad_of(&self, c: &Call) -> bool {
        self.pad.borrow().as_ref().is_some_and(|p| p.call == c.key())
    }

    /// Opens a conversation in the panel, once: asked a second time, the
    /// panel would close again.
    fn open_talk(&self, address: &str, peer: &str) {
        if !is_meant() || self.opened.get().is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.opened.set(Some(Instant::now()));
        (self.open)(address, peer);
    }

    /// A key typed in the panel while the call's keypad is open.
    pub fn tone_typed(self: &Rc<Self>, k: char) {
        if let Some(p) = self.pad.borrow_mut().as_mut() {
            send(json!({"cmd": "dtmf", "digits": k.to_string(), "peer": p.peer}));
            p.sent.push(k);
        }
        self.redraw_later();
    }

    pub fn update(self: &Rc<Self>, st: Value) {
        // Only what the cards show: a state that changes something else must
        // not take away the button that is being pressed.
        let part = |s: &Value| json!([s["pairing"], s["messages"], s["outbox"], s["calls"], s["popup_small"], s["audio"]["peer"], s["audio"]["on"], s["audio"]["muted"], s["audio"]["reason"], s["audio"]["listen_only"], s["audio"]["waiting_until"].is_u64()]);
        let same = part(&self.last.borrow()) == part(&st) && !self.last.borrow().is_null();
        // A keypad stays while its call can take tones.
        let audio = &st["audio"];
        let takes = |key: &str| array(&st, "calls").iter().map(Call::new).any(|c| c.key() == key && c.takes_tones(audio));
        if self.pad.borrow().as_ref().is_some_and(|p| !takes(&p.call)) {
            *self.pad.borrow_mut() = None;
        }
        let (news, elsewhere) = self.replies.update(&st);
        if news.iter().any(|n| matches!(n, News::Sent(who) if self.typing.borrow().as_ref().is_some_and(|t| same_number(t, who)))) {
            // The answer is out: nothing is being typed any more.
            *self.typing.borrow_mut() = None;
        }
        let same = same && !elsewhere;
        *self.last.borrow_mut() = st;
        if !same {
            self.draw();
        }
    }

    fn redraw_later(self: &Rc<Self>) {
        // Not from inside the click of a button that is about to go away.
        let c = self.clone();
        glib::idle_add_local_once(move || c.draw());
    }

    pub fn draw(self: &Rc<Self>) {
        let typing = self.typing.borrow().clone();
        for child in self.list.children() {
            self.list.remove(&child);
        }
        // Who is written to gets the keyboard back with the new card, if there
        // is one (see `message`). Kept any longer, a later message from the
        // same person would take the keyboard by itself.
        *self.typing.borrow_mut() = typing;
        *self.field_of.borrow_mut() = None;
        self.ticks.borrow_mut().clear();
        let st = self.last.borrow().clone();
        let mut n = 0;
        let mut put = |w: gtk::Widget| {
            self.list.add(&w);
            n += 1;
        };

        for p in array(&st, "pairing").iter().filter(|p| p["accepted"] != true) {
            put(self.pairing(p));
        }

        let shown: Vec<Call> = array(&st, "calls")
            .iter()
            // Put away from the popup ("Ignore", "Hide"); the panel shows every call.
            .filter(|c| self.panel || (c["hidden"] != true && (c["state"] == "ringing" || c["mine"] == true)))
            .map(Call::new)
            .collect();
        for c in shown.iter().filter(|c| c.state() == "ringing") {
            put(self.ringing(c));
        }
        let cards = grouped(&shown);
        let small = st["popup_small"] == true && !self.panel;
        if small && !cards.is_empty() {
            let others = cards.iter().map(|c| 1 + c.1.len()).sum::<usize>() - 1;
            put(self.strip(cards[0].0, others, &st));
        } else {
            // The panel also shows calls taken on the phone, which the popup
            // would not: there is nothing to fold or bring back.
            let first = cards.iter().position(|(c, _)| c.c["mine"] == true).filter(|_| self.can_put_away);
            for (i, (c, held)) in cards.iter().enumerate() {
                put(self.call(c, held, &st, first == Some(i)));
            }
        }

        self.reply_shown.set(false);
        self.in_field.set(false);
        if !self.panel {
            if let Some(w) = self.messages(array(&st, "messages")) {
                put(w);
            }
        }
        if *self.typing.borrow() != *self.field_of.borrow() {
            *self.typing.borrow_mut() = None;
        }
        let audio = &st["audio"];
        let texts: Vec<&Value> = array(&st, "messages").iter().filter(|_| !self.panel).map(|m| &m["id"]).collect();
        let pairing: Vec<&Value> = array(&st, "pairing").iter().filter(|p| p["accepted"] != true).map(|p| &p["id"]).collect();
        let calls: Vec<_> = shown.iter().map(|c| (c.key(), c.state())).collect();
        let layout = json!([pairing, calls, small, audio["peer"], audio["on"], texts]);
        if self.layout.replace(layout.clone()) != layout {
            moved();
        }
        // Without cards not even the space around them.
        self.list.set_no_show_all(n == 0);
        self.list.set_visible(n > 0);
        self.list.show_all();
        let changed = self.changed.borrow().clone();
        if let Some(f) = changed {
            f(n);
        }
    }

    /// Text that shows the time since `since`, or `text` alone without one.
    fn timed(&self, since: Option<i64>, class: &str, text: impl Fn(&str) -> String + 'static) -> gtk::Label {
        let l = line("", class);
        let set = {
            let l = l.clone();
            move || {
                let time = since.map(|s| clock(((now_ms() - s) / 1000).max(0))).unwrap_or_default();
                l.set_text(&text(&time));
            }
        };
        set();
        self.ticks.borrow_mut().push(Box::new(set));
        l
    }

    fn card(rows: &[gtk::Widget]) -> gtk::Widget {
        let b = vbox(12);
        b.style_context().add_class("card");
        for r in rows {
            b.add(r);
        }
        b.upcast()
    }

    /// The refusal on the left, smaller; the wanted answer on the right, larger.
    fn choice(no: &gtk::Button, yes: &gtk::Button) -> gtk::Widget {
        let g = gtk::Grid::new();
        g.set_column_spacing(4);
        g.set_column_homogeneous(true);
        no.set_margin_end(6);
        g.attach(no, 0, 0, 5, 1);
        g.attach(yes, 5, 0, 8, 1);
        g.upcast()
    }

    fn pairing(&self, p: &Value) -> gtk::Widget {
        let id = p["id"].as_str().unwrap_or("").to_string();
        let answer = |accept: bool| {
            let id = id.clone();
            move || send(json!({"cmd": "pair", "id": id, "accept": accept}))
        };
        let head = vbox(2);
        head.add(&para(&format!("Pair with {}?", p["name"].as_str().unwrap_or("this device")), "who"));
        head.add(&para("Accept only if the other device shows the same code.", "sub"));
        Self::card(&[
            head.upcast(),
            line(&spaced(p["code"].as_str().unwrap_or("")), "code").upcast(),
            Self::choice(&button("Reject", "big", answer(false)), &button("Accept", "big good", answer(true))),
        ])
    }

    fn ringing(&self, c: &Call) -> gtk::Widget {
        let name = who(c.c);
        let on_phone = c.c["audio_cap"] == "none";
        let head = hbox(12);
        head.add(&avatar(&name, true));
        let text = vbox(1);
        text.set_valign(gtk::Align::Center);
        text.add(&line(&name, "who"));
        let via = c.c["peer_name"].as_str().filter(|n| !n.is_empty()).unwrap_or("the phone");
        text.add(&line(&if on_phone { "Incoming call, you talk on the phone".to_string() } else { format!("Incoming call on {via}") }, "sub"));
        text.set_hexpand(true);
        head.add(&text);
        if !self.panel {
            // Keeps ringing on the phone; only this popup goes away.
            // (The panel was opened on purpose and shows every call.)
            let (peer, id) = (c.peer.clone(), c.id.clone());
            let b = button("Ignore", "quiet", move || send(json!({"cmd": "popup_hide", "peer": peer, "id": id})));
            b.set_tooltip_text(Some("Put this away. The phone keeps ringing."));
            b.set_valign(gtk::Align::Start);
            head.add(&b);
        }
        let plain = |action: &str| {
            let cmd = json!({"cmd": "call", "action": action, "peer": c.peer});
            move || send(cmd.clone())
        };
        let yes = button(if on_phone { "Answer" } else { "Answer here" }, "big good", plain("answer"));
        Self::card(&[head.upcast(), Self::choice(&button("Decline", "big refuse", plain("reject")), &yes)])
    }

    /// Folds the call or puts it away. The panel closes then: folded, the call
    /// goes on in the popup.
    fn put_away(&self, cmd: Value) -> impl Fn() + 'static {
        let panel = self.panel;
        move || {
            send(cmd.clone());
            if panel {
                gtk::main_quit();
            }
        }
    }

    /// Puts the call away until it ends; the tray icon brings it back.
    fn hide_button(&self, class: &str) -> gtk::Button {
        let b = button("Hide", class, self.put_away(json!({"cmd": "popup_hide"})));
        b.set_tooltip_text(Some("Hide until the call ends. The tray icon brings it back."));
        b.set_valign(gtk::Align::Center);
        b
    }

    /// `ways`: this card has the ways to put the call away.
    fn call(self: &Rc<Self>, c: &Call, held: &[&Call], st: &Value, ways: bool) -> gtk::Widget {
        let audio = &st["audio"];
        let mine = audio["peer"] == c.c["peer"];
        let on = mine && audio["on"] == true;
        let listen_only = audio["listen_only"] == true;
        let muted = audio["muted"] == true;
        let waiting = audio["waiting_until"].as_i64().filter(|_| mine);
        let state = c.state();

        // The name, and the ways to put the card away.
        let head = hbox(2);
        head.add(&line(&if c.c["conference"] == true { "Conference call".to_string() } else { who(c.c) }, "who"));
        if ways {
            head.add(&icon_button("small", "Make this small", "round", self.put_away(json!({"cmd": "popup_small", "on": true}))));
            head.add(&self.hide_button("quiet"));
        }

        if let Some(until) = waiting {
            // The phone is away (another Wi-Fi access point, a short gap);
            // nothing can be sent to it until it is back.
            let left = move || seconds_left(until);
            let bar = gtk::ProgressBar::new();
            let set = {
                let bar = bar.clone();
                move || bar.set_fraction((left() / 20.0).min(1.0))
            };
            set();
            self.ticks.borrow_mut().push(Box::new(set));
            return Self::card(&[
                head.upcast(),
                self.timed(None, "sub warn", move |_| format!("Reconnecting, {} seconds left", left().ceil())).upcast(),
                bar.upcast(),
                para("If the phone doesn't come back in time, the call goes on there.", "sub").upcast(),
            ]);
        }

        let place = if state == "dialing" {
            "Calling…".to_string()
        } else if state == "held" {
            "On hold".to_string()
        } else if on && listen_only {
            "listening here, speak into the phone".to_string()
        } else if on && muted {
            "muted, talking on this computer".to_string()
        } else if on {
            "talking on this computer".to_string()
        } else if mine {
            match audio["reason"].as_str() {
                Some(r) => format!("on the phone: {r}"),
                None => "connecting the sound…".to_string(),
            }
        } else {
            "talking on the phone".to_string()
        };
        let on_hold = state == "held";
        let sub = self.timed(c.since().filter(|_| state != "dialing"), "sub", move |t| match (t.is_empty(), on_hold) {
            (true, _) => place.clone(),
            (_, true) => format!("{place}, {t}"),
            _ => format!("{t}, {place}"),
        });
        sub.set_tooltip_text(audio["reason"].as_str().filter(|_| mine && !on));
        let top = vbox(1);
        top.add(&head);
        top.add(&sub);
        let mut rows: Vec<gtk::Widget> = vec![top.upcast()];

        let tiles = hbox(8);
        tiles.set_homogeneous(true);
        let mut n = 0;
        let mut add = |b: gtk::Button| {
            tiles.add(&b);
            n += 1;
        };
        if state == "active" {
            if !on && c.c["audio_cap"] != "none" {
                let cmd = json!({"cmd": "audio", "on": true, "peer": c.peer});
                add(tile("laptop", "Talk here", "tile good", move || send(cmd.clone())));
            }
            if on && !listen_only {
                add(tile(if muted { "mic-off" } else { "mic" }, if muted { "Muted" } else { "Mute" }, if muted { "tile on" } else { "tile" }, move || {
                    send(json!({"cmd": "mute", "on": !muted}));
                }));
            }
            if c.can("hold") {
                add(tile("pause", "Hold", "tile", c.act("hold")));
            }
            if c.takes_tones(audio) {
                let (me, key, peer, open) = (self.clone(), c.key(), c.peer.clone(), self.pad_of(c));
                add(tile("keypad", "Keypad", if open { "tile on" } else { "tile" }, move || {
                    *me.pad.borrow_mut() = (!open).then(|| Pad { call: key.clone(), peer: peer.clone(), sent: String::new() });
                    me.redraw_later();
                }));
            }
            if c.can("merge") {
                add(tile("join", "Join calls", "tile", c.act("merge")));
            }
            if on {
                add(tile("smartphone", "To phone", "tile", || send(json!({"cmd": "audio", "on": false}))));
            }
        } else if state == "held" && c.can("unhold") {
            add(tile("phone", "Resume", "tile good", c.act("unhold")));
        }
        if n > 0 {
            rows.push(tiles.upcast());
        }
        if state == "active" && self.pad_of(c) {
            rows.push(self.tone_pad());
        }
        if on && state == "active" {
            // The daemon sends no new state for this one: the slider that is
            // being dragged would be built anew.
            let me = self.clone();
            rows.push(volume_row(audio["volume"].as_f64().unwrap_or(1.0), move |v| me.last.borrow_mut()["audio"]["volume"] = json!(v)).upcast());
        }
        for h in held {
            rows.push(self.held(h, state == "active"));
        }
        rows.push(button("Hang up", "big bad", c.act("hangup")).upcast());
        Self::card(&rows)
    }

    /// Another call that waits, inside the card of the current one.
    fn held(&self, c: &Call, talking: bool) -> gtk::Widget {
        let row = hbox(2);
        row.style_context().add_class("inset");
        let text = vbox(1);
        text.set_hexpand(true);
        text.set_valign(gtk::Align::Center);
        text.add(&line(&who(c.c), "name"));
        text.add(&self.timed(c.since(), "sub", |t| if t.is_empty() { "On hold".to_string() } else { format!("On hold, {t}") }));
        row.add(&text);
        if c.can("unhold") {
            // With another call up, taking this one back puts that one on hold.
            row.add(&button(if talking { "Swap" } else { "Resume" }, "link", c.act("unhold")));
        }
        row.add(&icon_button("close", "End this call", "round", c.act("hangup")));
        row.upcast()
    }

    fn tone_pad(self: &Rc<Self>) -> gtk::Widget {
        let b = vbox(8);
        let sent = line(self.pad.borrow().as_ref().map_or("", |p| &p.sent), "who");
        sent.set_xalign(0.5);
        let g = gtk::Grid::new();
        g.set_row_spacing(8);
        g.set_column_spacing(8);
        g.set_column_homogeneous(true);
        for (i, k) in "123456789*0#".chars().enumerate() {
            let (me, sent) = (self.clone(), sent.clone());
            g.attach(&button(&k.to_string(), "key", move || me.tone(k, &sent)), (i % 3) as i32, (i / 3) as i32, 1, 1);
        }
        b.add(&sent);
        b.add(&g);
        b.upcast()
    }

    fn tone(&self, k: char, shown: &gtk::Label) {
        if let Some(p) = self.pad.borrow_mut().as_mut() {
            send(json!({"cmd": "dtmf", "digits": k.to_string(), "peer": p.peer}));
            p.sent.push(k);
            shown.set_text(&p.sent);
        }
    }

    /// The folded call: name, time, and the two things that cannot wait.
    fn strip(&self, c: &Call, held: usize, st: &Value) -> gtk::Widget {
        let audio = &st["audio"];
        let on = audio["peer"] == c.c["peer"] && audio["on"] == true;
        let row = hbox(4);
        row.style_context().add_class("pill");
        let open = gtk::Button::new();
        open.set_can_focus(false);
        open.style_context().add_class("quiet");
        open.style_context().add_class("pillbtn");
        open.set_tooltip_text(Some("Show the whole card"));
        open.set_hexpand(true);
        let inner = hbox(8);
        inner.add(&line(&if held > 0 { format!("{} +{held}", who(c.c)) } else { who(c.c) }, "name ink"));
        let state = c.state().to_string();
        let waiting = audio["waiting_until"].as_i64().filter(|_| audio["peer"] == c.c["peer"]);
        let time = self.timed(c.since(), "warn", move |t| match (waiting, state.as_str()) {
            (Some(until), _) => format!("Reconnecting, {} s", seconds_left(until).ceil()),
            (_, "dialing") => "Calling…".to_string(),
            (_, "held") => "On hold".to_string(),
            _ => t.to_string(),
        });
        time.set_hexpand(false);
        time.set_max_width_chars(-1);
        time.set_ellipsize(gtk::pango::EllipsizeMode::None);
        inner.add(&time);
        open.add(&inner);
        open.connect_clicked(move |_| {
            if is_meant() {
                send(json!({"cmd": "popup_small", "on": false}));
            }
        });
        // The mouse is still where "Make this small" was, on the right: what
        // is under it now must not be the button that ends the call.
        // Nothing can be sent to a phone that is away.
        if waiting.is_none() {
            row.add(&button("Hang up", "bad pillbtn", c.act("hangup")));
        }
        if waiting.is_none() && on && audio["listen_only"] != true {
            let muted = audio["muted"] == true;
            row.add(&icon_button(if muted { "mic-off" } else { "mic" }, if muted { "Unmute" } else { "Mute" }, if muted { "round on" } else { "round" }, move || {
                send(json!({"cmd": "mute", "on": !muted}));
            }));
        }
        row.add(&open);
        row.add(&self.hide_button("quiet pillbtn"));
        row.upcast()
    }

    /// Arrived messages: one sender can be answered right here, several are a list.
    fn messages(self: &Rc<Self>, inbox: &[Value]) -> Option<gtk::Widget> {
        let mut senders = senders(inbox);
        // A message that could not be sent is shown, also when the one it
        // answers is gone.
        for out in self.replies.unseen() {
            if !senders.iter().any(|s| same_number(&s.0, &out.to)) {
                senders.push((out.to, out.name, Vec::new()));
            }
        }
        // A reply that is being typed or sent, or could not be sent, keeps its
        // card, whoever writes meanwhile.
        let typed = self.typing.borrow().clone().filter(|a| !self.replies.draft(a).is_empty());
        let keep = typed.or_else(|| senders.iter().map(|s| s.0.clone()).find(|a| self.replies.state(a).is_some()));
        if let Some(at) = keep.and_then(|a| senders.iter().position(|s| s.0 == a)) {
            return Some(self.message(&senders[at], senders.len() - 1));
        }
        match senders.as_slice() {
            [] => None,
            [one] => Some(self.message(one, 0)),
            many => Some(self.message_list(many)),
        }
    }

    fn message(self: &Rc<Self>, (address, name, texts): &(String, String, Vec<&Value>), others: usize) -> gtk::Widget {
        let head = hbox(12);
        head.add(&avatar(name, false));
        let text = vbox(1);
        text.set_valign(gtk::Align::Center);
        text.set_hexpand(true);
        text.add(&line(name, "strong"));
        text.add(&line(&match (texts.is_empty(), others) {
            (true, _) => "Your reply".to_string(),
            (_, 0) => "Text message".to_string(),
            _ => format!("Text message, {others} more waiting"),
        }, "sub"));
        head.add(&text);
        let (me, a) = (self.clone(), address.clone());
        head.add(&icon_button("close", "Dismiss", "round", move || {
            // A reply on its way goes on, and is told about when it fails.
            me.replies.put_away(&a);
            send(json!({"cmd": "sms_dismiss", "address": a}));
        }));

        // The newest ones; the whole conversation is one click away.
        const SHOWN: usize = 3;
        let body = vbox(6);
        if texts.len() > SHOWN {
            body.add(&label(&format!("{} earlier", texts.len() - SHOWN), "sub"));
        }
        for m in texts.iter().rev().take(SHOWN).rev() {
            let l = para(m["text"].as_str().unwrap_or(""), "msg");
            // The field to answer has to stay on the screen.
            l.set_lines(if texts.len() > 1 { 4 } else { 10 });
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            body.add(&l);
        }
        let click = gtk::EventBox::new();
        click.set_visible_window(false);
        click.add(&body);
        click.set_tooltip_text(Some("Open the conversation"));
        let (me, a, peer) = (self.clone(), address.clone(), self.phone_of(address, texts));
        click.connect_button_release_event(move |_, _| {
            me.open_talk(&a, &peer);
            glib::Propagation::Stop
        });

        if to_dial(address).is_none() {
            // "Info112": Android would send the answer to 112.
            return Self::card(&[head.upcast(), click.upcast(), label("This sender has no number, so there is no way to answer.", "sub").upcast()]);
        }
        self.reply_shown.set(true);
        *self.field_of.borrow_mut() = Some(address.clone());
        let reply = gtk::Entry::new();
        reply.set_text(&self.replies.draft(address));
        let state = self.replies.state(address);
        let status = match &state {
            Some(Reply::Sending) => label("Sending…", "sub"),
            Some(Reply::Failed(failure)) => para(&failure.sentence(""), "sub badink"),
            None => label("", "sub"),
        };
        status.set_no_show_all(state.is_none());
        let submit = {
            let (me, a, name, reply) = (self.clone(), address.clone(), name.clone(), reply.clone());
            Rc::new(move || me.reply(&a, &name, &reply))
        };
        {
            let (me, a) = (self.clone(), address.clone());
            reply.connect_changed(move |e| {
                me.replies.typed(&a, &e.text());
            });
            let me = self.clone();
            reply.connect_button_press_event(move |_, _| {
                me.tell_pressed(true);
                glib::Propagation::Proceed
            });
            let me = self.clone();
            reply.connect_motion_notify_event(move |_, _| {
                if !me.in_field.replace(true) {
                    me.tell_pressed(false);
                }
                glib::Propagation::Proceed
            });
            let me = self.clone();
            reply.connect_leave_notify_event(move |_, _| {
                if me.in_field.replace(false) {
                    me.tell_pressed(false);
                }
                glib::Propagation::Proceed
            });
            let (me, a) = (self.clone(), address.clone());
            reply.connect_focus_in_event(move |_, _| {
                *me.typing.borrow_mut() = Some(a.clone());
                glib::Propagation::Proceed
            });
            let me = self.clone();
            reply.connect_focus_out_event(move |_, _| {
                *me.typing.borrow_mut() = None;
                glib::Propagation::Proceed
            });
            let s = submit.clone();
            reply.connect_activate(move |_| s());
        }
        let row = hbox(8);
        row.add(&hinted(&reply, &format!("Reply to {name}"), 12));
        row.add(&button("Send", "big good", move || submit()));
        row.set_sensitive(state != Some(Reply::Sending));
        if self.typing.borrow().as_deref() == Some(address) {
            // The card was built anew under the typing hands.
            let reply = reply.clone();
            glib::idle_add_local_once(move || {
                reply.grab_focus_without_selecting();
                reply.set_position(-1);
            });
        } else {
            // Nothing takes the keyboard by itself: a message that arrives
            // must not catch what is being typed elsewhere.
            let list = self.list.clone();
            glib::idle_add_local_once(move || {
                if let Some(w) = list.toplevel().and_then(|t| t.downcast::<gtk::Window>().ok()) {
                    w.set_focus(gtk::Widget::NONE);
                }
            });
        }
        Self::card(&[head.upcast(), click.upcast(), row.upcast(), status.upcast()])
    }

    /// The phone that the newest of these messages came to, or that an answer
    /// that could not be sent was meant to go through; empty if any will do.
    fn phone_of(&self, address: &str, texts: &[&Value]) -> String {
        let from = texts.last().and_then(|m| m["peer"].as_str()).map(str::to_string);
        from.or_else(|| self.replies.phone(address)).unwrap_or_default()
    }

    fn reply(self: &Rc<Self>, address: &str, name: &str, field: &gtk::Entry) {
        // What is on the card now is read with the answer; a message that
        // arrives before the phone has sent it is not.
        let theirs: Vec<Value> = array(&self.last.borrow(), "messages").iter().filter(|m| m["address"].as_str() == Some(address)).cloned().collect();
        let answered: Vec<Value> = theirs.iter().map(|m| m["id"].clone()).collect();
        let peer = self.phone_of(address, &theirs.iter().collect::<Vec<_>>());
        let peer = if peer.is_empty() { Value::Null } else { json!(peer) };
        let me = self.clone();
        self.replies.send(address, name, &field.text(), &peer, &answered, move || me.draw());
    }

    fn message_list(self: &Rc<Self>, senders: &[(String, String, Vec<&Value>)]) -> gtk::Widget {
        const SHOWN: usize = 4;
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        // The newest first.
        let newest: Vec<_> = senders.iter().rev().take(SHOWN).cloned().collect();
        for (_, name, texts) in &newest {
            let row = hbox(12);
            row.add(&avatar(name, false));
            let text = vbox(1);
            text.set_hexpand(true);
            text.add(&line(&if texts.len() > 1 { format!("{name} ({})", texts.len()) } else { name.clone() }, "strong"));
            let last = texts.last().and_then(|m| m["text"].as_str()).unwrap_or("");
            text.add(&line(&last.split_whitespace().collect::<Vec<_>>().join(" "), "sub"));
            row.add(&text);
            let r = gtk::ListBoxRow::new();
            r.set_can_focus(false);
            r.add(&row);
            list.add(&r);
        }
        let addresses: Vec<(String, String)> = newest.iter().map(|s| (s.0.clone(), self.phone_of(&s.0, &s.2))).collect();
        let me = self.clone();
        list.connect_row_activated(move |_, r| {
            if let Some((a, peer)) = addresses.get(r.index() as usize) {
                me.open_talk(a, peer);
            }
        });
        let foot = hbox(4);
        let more = senders.len().saturating_sub(SHOWN);
        foot.add(&line(&if more > 0 { format!("{more} more") } else { String::new() }, "sub"));
        foot.add(&button("Dismiss all", "quiet", || send(json!({"cmd": "sms_dismiss"}))));
        let me = self.clone();
        foot.add(&button("Open messages", "link", move || me.open_talk("", "")));
        Self::card(&[list.upcast(), foot.upcast()])
    }

    /// Puts away everything the popup shows, as its buttons would: for the
    /// close button of an ordinary window.
    pub fn dismissals(&self) -> Vec<Value> {
        let st = self.last.borrow();
        let calls = array(&st, "calls").iter().filter(|c| c["hidden"] != true).map(|c| json!({"cmd": "popup_hide", "peer": c["peer"], "id": c["id"]}));
        let messages = array(&st, "messages").iter().map(|m| json!({"cmd": "sms_dismiss", "id": m["id"]}));
        // A failed message is seen, and a device that asks to be paired is
        // turned down, or the daemon would open the window again.
        let failed = self.replies.unseen().into_iter().map(|o| json!({"cmd": "sms_seen", "who": o.who}));
        let pairing = array(&st, "pairing").iter().filter(|p| p["accepted"] != true).map(|p| json!({"cmd": "pair", "id": p["id"], "accept": false}));
        calls.chain(messages).chain(failed).chain(pairing).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgency() {
        assert!(urgent(&json!({"calls": [{"state": "ringing"}]})));
        // "Ignore" was pressed: it no longer has to be over everything.
        assert!(!urgent(&json!({"calls": [{"state": "ringing", "hidden": true}]})));
        assert!(!urgent(&json!({"calls": [{"state": "active"}], "pairing": [{"accepted": true}]})));
        assert!(urgent(&json!({"pairing": [{"accepted": false}]})));
    }

    #[test]
    fn newest_sender_last() {
        let m = |a: &str, id: u32| json!({"address": a, "name": "", "id": id});
        let inbox = [m("1", 1), m("2", 2), m("3", 3), m("1", 4)];
        // The first one wrote again: that is the news now.
        assert_eq!(senders(&inbox).iter().map(|s| (s.0.as_str(), s.2.len())).collect::<Vec<_>>(), [("2", 1), ("3", 1), ("1", 2)]);
    }

    #[test]
    fn whose_tones() {
        let c = |peer: &str, control: bool| json!({"peer": peer, "id": "1", "state": "active", "control": control});
        let here = json!({"peer": "b", "on": true});
        // "a" could play them, but "b" is the one that is talked on here.
        assert_eq!(takes_tones(&[c("a", true), c("b", false)], &here).as_deref(), Some("b"));
        assert_eq!(takes_tones(&[c("a", true), c("b", false)], &Value::Null).as_deref(), Some("a"));
        assert_eq!(takes_tones(&[c("b", false)], &Value::Null), None);
    }

    #[test]
    fn calls_on_two_phones() {
        let list = [
            json!({"peer": "a", "id": "1", "state": "held"}),
            json!({"peer": "a", "id": "2", "state": "active"}),
            json!({"peer": "b", "id": "3", "state": "active"}),
            json!({"peer": "c", "id": "4", "state": "held"}),
            json!({"peer": "a", "id": "5", "state": "ringing"}),
        ];
        let calls: Vec<Call> = list.iter().map(Call::new).collect();
        let cards: Vec<(String, Vec<String>)> = grouped(&calls).iter().map(|(c, h)| (c.key(), h.iter().map(|h| h.key()).collect())).collect();
        // The live call of the other phone has its own card and is not "on hold".
        assert_eq!(cards, [("a/2".to_string(), vec!["a/1".to_string()]), ("b/3".to_string(), vec![]), ("c/4".to_string(), vec![])]);
    }

    #[test]
    fn who_takes_tones() {
        let here = json!({"peer": "a", "on": true});
        let c = |v: Value, audio: &Value| Call::new(&v).takes_tones(audio);
        assert!(c(json!({"peer": "a", "state": "active"}), &here));
        // The sound went to the phone, which cannot play tones itself.
        assert!(!c(json!({"peer": "a", "state": "active"}), &Value::Null));
        assert!(c(json!({"peer": "a", "state": "active", "control": true}), &Value::Null));
        assert!(!c(json!({"peer": "b", "state": "active"}), &here));
        assert!(!c(json!({"peer": "a", "state": "ringing"}), &here));
        // While it connects only the sound from here can carry them.
        assert!(c(json!({"peer": "a", "state": "dialing"}), &here));
        assert!(!c(json!({"peer": "a", "state": "dialing", "control": true}), &Value::Null));
    }

    #[test]
    fn code_in_two_parts() {
        assert_eq!(spaced("105883"), "105 883");
        assert_eq!(spaced(""), "");
    }
}
