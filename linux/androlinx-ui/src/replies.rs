//! Text messages written here: what is being typed, what is on its way, and
//! what could not be sent. The daemon keeps all of it, since the popup and the
//! phone panel come and go; the windows show its state.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    cards::array,
    numbers::{same_number, to_dial},
    send, send_and, why,
};

/// What was typed here this long ago is newer than what the daemon tells.
const TYPING: Duration = Duration::from_secs(2);

#[derive(Clone, PartialEq, Debug)]
pub enum Reply {
    Sending,
    Failed(Failure),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Failure {
    pub why: String,
    /// The phone did not say: the message may have gone out.
    pub unsure: bool,
    /// It was shown in the conversation already.
    pub seen: bool,
}

impl Failure {
    /// "Not sent to Alice: the phone has no mobile service"; `to` can be empty.
    pub fn sentence(&self, to: &str) -> String {
        let what = if self.unsure { "Perhaps not sent" } else { "Not sent" };
        if to.is_empty() {
            format!("{what}: {}", self.why)
        } else {
            format!("{what} to {to}: {}", self.why)
        }
    }
}

/// What became of a message since the last state: the person, and their name.
#[derive(PartialEq, Debug)]
pub enum News {
    Sent(String),
    Failed { who: String, name: String, failure: Failure },
}

/// A message in the state of the daemon.
#[derive(Clone)]
pub struct Out {
    pub who: String,
    pub to: String,
    pub name: String,
    /// The phone it was meant to go through, if that was said.
    pub peer: Option<String>,
    pub reply: Reply,
}

impl Out {
    fn unseen(&self) -> bool {
        matches!(&self.reply, Reply::Failed(f) if !f.seen)
    }
}

#[derive(Default)]
pub struct Replies {
    /// What is typed and not sent, by number (or name, for a sender without
    /// one). The same person can be written to under several numbers: see `key`.
    drafts: RefCell<HashMap<String, String>>,
    /// Those of them that were typed in this window.
    mine: RefCell<HashSet<String>>,
    /// When something was typed here last.
    typed: RefCell<HashMap<String, Instant>>,
    out: RefCell<HashMap<String, Out>>,
    /// Messages the daemon did not even take, and why.
    refused: RefCell<HashMap<String, String>>,
    started: std::cell::Cell<bool>,
}

fn outbox(st: &Value) -> HashMap<String, Out> {
    array(st, "outbox")
        .iter()
        .map(|o| {
            let text = |k: &str| o[k].as_str().unwrap_or("").to_string();
            let reply = o["error"].as_str().map_or(Reply::Sending, |e| Reply::Failed(Failure { why: e.to_string(), unsure: o["unsure"] == true, seen: o["seen"] == true }));
            (text("who"), Out { who: text("who"), to: text("to"), name: text("name"), peer: o["peer"].as_str().map(str::to_string), reply })
        })
        .collect()
}

impl Replies {
    /// Under which name this person is kept here and in the daemon: the one
    /// that is used already, whichever way the number is written.
    fn key(&self, address: &str) -> String {
        let (out, drafts) = (self.out.borrow(), self.drafts.borrow());
        let known = out.keys().chain(drafts.keys()).find(|k| same_number(k, address)).cloned();
        known.or_else(|| to_dial(address)).unwrap_or_else(|| address.trim().to_string())
    }

    /// Takes over a state of the daemon; returns what has happened since the
    /// last one, and whether something was typed in another window.
    pub fn update(&self, st: &Value) -> (Vec<News>, bool) {
        let mut elsewhere = false;
        // A daemon from before an update, that still runs, knows no drafts:
        // then only this window does.
        if let Some(told) = st["drafts"].as_object() {
            let mut drafts = self.drafts.borrow_mut();
            let mut typed = self.typed.borrow_mut();
            typed.retain(|_, at| at.elapsed() < TYPING);
            let told: HashMap<&str, &str> = told.iter().filter_map(|(k, t)| Some((k.as_str(), t.as_str()?))).collect();
            drafts.retain(|k, t| {
                let keep = typed.contains_key(k) || told.contains_key(k.as_str());
                elsewhere |= !keep && !t.is_empty();
                keep
            });
            for (k, text) in told {
                if !typed.contains_key(k) && drafts.get(k).map(String::as_str) != Some(text) {
                    drafts.insert(k.to_string(), text.to_string());
                    self.mine.borrow_mut().remove(k);
                    elsewhere = true;
                }
            }
        }
        let new = outbox(st);
        self.refused.borrow_mut().retain(|k, _| !new.contains_key(k));
        let old = self.out.replace(new.clone());
        if !self.started.replace(true) {
            return (Vec::new(), elsewhere);
        }
        let mut news = Vec::new();
        for (who, before) in old {
            match new.get(&who) {
                None if before.reply == Reply::Sending => {
                    self.drafts.borrow_mut().remove(&who);
                    self.typed.borrow_mut().remove(&who);
                    news.push(News::Sent(who));
                }
                Some(Out { name, reply: Reply::Failed(failure), .. }) if before.reply == Reply::Sending => {
                    news.push(News::Failed { who, name: name.clone(), failure: failure.clone() });
                }
                _ => {}
            }
        }
        (news, elsewhere)
    }

    pub fn draft(&self, address: &str) -> String {
        self.drafts.borrow().get(&self.key(address)).cloned().unwrap_or_default()
    }

    pub fn typed(&self, address: &str, text: &str) {
        let who = self.key(address);
        if self.drafts.borrow().get(&who).map_or("", String::as_str) == text {
            return;
        }
        send(json!({"cmd": "draft", "who": who, "text": text}));
        self.typed.borrow_mut().insert(who.clone(), Instant::now());
        self.mine.borrow_mut().insert(who.clone());
        self.drafts.borrow_mut().insert(who, text.to_string());
    }

    pub fn state(&self, address: &str) -> Option<Reply> {
        let who = self.key(address);
        let out = self.out.borrow().get(&who).map(|o| o.reply.clone());
        out.or_else(|| self.refused.borrow().get(&who).map(|why| Reply::Failed(Failure { why: why.clone(), unsure: false, seen: true })))
    }

    /// The phone that a message which is not sent yet was meant for.
    pub fn phone(&self, address: &str) -> Option<String> {
        self.out.borrow().get(&self.key(address)).and_then(|o| o.peer.clone())
    }

    /// Messages that could not be sent and were not shown as such yet.
    pub fn unseen(&self) -> Vec<Out> {
        self.out.borrow().values().filter(|o| o.unseen()).cloned().collect()
    }

    /// Sends a message, through the phone `peer` when it answers one that came
    /// there; `answers` are the ids of the arrived ones that are read with it.
    /// The next state tells how it goes; `refused` is called when
    /// the daemon does not take it.
    pub fn send(self: &Rc<Self>, address: &str, name: &str, text: &str, peer: &Value, answers: &[Value], refused: impl Fn() + 'static) {
        let text = text.trim();
        let Some(to) = to_dial(address).filter(|_| !text.is_empty() && self.state(address) != Some(Reply::Sending)) else { return };
        let who = self.key(address);
        self.refused.borrow_mut().remove(&who);
        let cmd = json!({"cmd": "sms_reply", "who": who, "to": to, "name": if name.is_empty() { address } else { name }, "text": text, "peer": peer, "answers": answers});
        let me = self.clone();
        send_and(cmd, move |r| {
            // Clicked twice: the first one is on its way.
            if r["ok"] != true && r["busy"] != true {
                me.refused.borrow_mut().insert(who, why(&r));
                refused();
            }
        });
    }

    /// The failure is on the screen, in the conversation it belongs to.
    pub fn seen(&self, address: &str) {
        let who = self.key(address);
        if self.out.borrow().get(&who).is_some_and(Out::unseen) {
            send(json!({"cmd": "sms_seen", "who": who}));
        }
    }

    /// Puts away what was typed in this window, and a message that could not be
    /// sent. What is being typed in another window stays there.
    pub fn put_away(&self, address: &str) {
        if self.state(address) != Some(Reply::Sending) {
            let who = self.key(address);
            let mine = self.mine.borrow_mut().remove(&who);
            if mine {
                self.drafts.borrow_mut().remove(&who);
            }
            self.refused.borrow_mut().remove(&who);
            send(json!({"cmd": "sms_drop", "who": who, "draft": mine}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(outbox: Value) -> Value {
        json!({"outbox": outbox, "drafts": {"5550101": "half"}})
    }

    #[test]
    fn what_happened() {
        let r = Replies::default();
        // The window opens while a message is on its way: nothing is news yet.
        assert_eq!(r.update(&st(json!([{"who": "5550101", "to": "5550101", "name": "Alice", "error": null}]))), (vec![], true));
        // The same person, whichever way the number is written.
        assert_eq!(r.state("+1 555-0101"), Some(Reply::Sending));
        assert_eq!(r.draft("555 0101"), "half");
        assert_eq!(r.draft("5550102"), "");
        let failed = json!([{"who": "5550101", "to": "5550101", "name": "Alice", "error": "no service", "seen": false}]);
        assert_eq!(r.update(&st(failed.clone())).0, [News::Failed { who: "5550101".into(), name: "Alice".into(), failure: Failure { why: "no service".into(), unsure: false, seen: false } }]);
        assert_eq!(r.unseen().len(), 1);
        // The same state again is no news, and the text is still there.
        assert_eq!(r.update(&st(failed)), (vec![], false));
        assert_eq!(r.draft("5550101"), "half");
        // Sent again, and this time it arrives.
        r.update(&st(json!([{"who": "5550101", "to": "5550101", "name": "Alice", "error": null}])));
        assert_eq!(r.update(&json!({"outbox": [], "drafts": {}})).0, [News::Sent("5550101".into())]);
        assert_eq!(r.draft("5550101"), "");
    }

    #[test]
    fn put_away_is_not_sent() {
        let r = Replies::default();
        r.update(&st(json!([{"who": "5550101", "to": "5550101", "name": "", "error": "no service"}])));
        assert_eq!(r.update(&st(json!([]))).0, []);
    }

    #[test]
    fn typed_in_two_windows() {
        let r = Replies::default();
        r.update(&st(json!([])));
        // Typed in the other window.
        assert!(r.update(&json!({"drafts": {"5550101": "half a"}})).1);
        assert_eq!(r.draft("5550101"), "half a");
        // Typed here just now: a state from before does not undo it.
        r.typed.borrow_mut().insert("5550101".into(), Instant::now());
        r.drafts.borrow_mut().insert("5550101".into(), "half a line".into());
        assert!(!r.update(&json!({"drafts": {"5550101": "half a"}})).1);
        assert_eq!(r.draft("5550101"), "half a line");
        // Some time later.
        r.typed.borrow_mut().clear();
        // An older daemon says nothing about drafts at all.
        assert!(!r.update(&json!({"outbox": []})).1);
        assert_eq!(r.draft("5550101"), "half a line");
        assert!(r.update(&json!({"drafts": {}})).1);
        assert_eq!(r.draft("5550101"), "");
    }
}
