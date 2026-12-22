//! Questions to a phone (its contacts, a conversation, "send this message")
//! and who waits for each answer.
//!
//! A phone answers in its own order. Every question has a number that the phone
//! repeats, which tells the answers apart. A phone with an older app (without
//! the `ref` capability) does not repeat it: it gets one question of a kind at a
//! time, and the others wait here for their turn.

use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::oneshot;

use crate::proto::Msg;

pub enum Waiter {
    /// A program on the control socket.
    Client(oneshot::Sender<Value>),
    /// A reply that the daemon looks after itself, by its id.
    Outbox(u64),
}

struct Question {
    what: String,
    peer: String,
    reference: u64,
    /// The phone repeats the number.
    numbered: bool,
    waiter: Waiter,
    /// What it is about, which older apps do repeat for a conversation.
    about: Option<String>,
    /// Not sent yet.
    msg: Option<Msg>,
    since: Instant,
}

#[derive(Default)]
pub struct Questions {
    list: Vec<Question>,
    last: u64,
}

/// A message for a phone whose turn has come.
pub type Next = Option<(String, Msg)>;

impl Questions {
    /// Adds a question, made with its number; returns the number, and the
    /// message when it is to be sent now.
    pub fn add(&mut self, what: &str, about: Option<&str>, peer: &str, numbered: bool, waiter: Waiter, make: impl FnOnce(u64) -> Msg) -> (u64, Option<Msg>) {
        self.last += 1;
        let reference = self.last;
        let busy = !numbered && self.list.iter().any(|q| q.what == what && q.peer == peer);
        let mut msg = Some(make(reference));
        let now = if busy { None } else { msg.take() };
        self.list.push(Question { what: what.into(), about: about.map(Into::into), peer: peer.into(), reference, numbered, waiter, msg, since: Instant::now() });
        (reference, now)
    }

    /// The question an answer belongs to is done with. Each answer is for one
    /// question only: that one message was sent says nothing about another.
    pub fn answered(&mut self, what: &str, about: Option<&str>, peer: &str, reference: Option<u64>) -> Option<(Waiter, Next)> {
        let fits = |q: &Question| {
            if q.numbered {
                return reference == Some(q.reference);
            }
            // An answer that comes after its question was given up must not be
            // taken for the next one's.
            reference.is_none_or(|r| r == q.reference) && (about.is_none() || q.about.is_none() || about == q.about.as_deref())
        };
        let at = self.list.iter().position(|q| q.what == what && q.peer == peer && q.msg.is_none() && fits(q))?;
        let q = self.list.remove(at);
        let next = self.next(what, peer);
        Some((q.waiter, next))
    }

    /// Gives a question up, for example because it could not be sent.
    pub fn give_up(&mut self, reference: u64) -> Option<Waiter> {
        let at = self.list.iter().position(|q| q.reference == reference)?;
        Some(self.list.remove(at).waiter)
    }

    /// Questions whose phone did not answer in time.
    pub fn late(&mut self) -> Vec<(Waiter, Next)> {
        let patience = |what: &str| Duration::from_secs(if what == "sms_send" { 70 } else { 10 });
        let mut out = Vec::new();
        while let Some(at) = self.list.iter().position(|q| q.msg.is_none() && q.since.elapsed() > patience(&q.what)) {
            let q = self.list.remove(at);
            let next = self.next(&q.what, &q.peer);
            out.push((q.waiter, next));
        }
        out
    }

    /// The phone is gone, and its answers with it. Tells of each question
    /// whether it was sent at all.
    pub fn gone(&mut self, peer: &str) -> Vec<(Waiter, bool)> {
        let (hit, rest) = std::mem::take(&mut self.list).into_iter().partition(|q| q.peer == peer);
        self.list = rest;
        let hit: Vec<Question> = hit;
        hit.into_iter().map(|q| (q.waiter, q.msg.is_none())).collect()
    }

    fn next(&mut self, what: &str, peer: &str) -> Next {
        if self.list.iter().any(|q| q.what == what && q.peer == peer && !q.numbered && q.msg.is_none()) {
            return None;
        }
        let q = self.list.iter_mut().find(|q| q.what == what && q.peer == peer && q.msg.is_some())?;
        q.since = Instant::now();
        q.msg.take().map(|m| (peer.to_string(), m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(q: &mut Questions, peer: &str, numbered: bool, id: u64) -> (u64, bool) {
        let (r, msg) = q.add("sms_send", None, peer, numbered, Waiter::Outbox(id), |_| Msg::Ping);
        (r, msg.is_some())
    }
    fn who(w: Option<(Waiter, Next)>) -> Option<(u64, bool)> {
        w.map(|(w, n)| (if let Waiter::Outbox(id) = w { id } else { 0 }, n.is_some()))
    }

    #[test]
    fn answers_find_their_question() {
        let mut q = Questions::default();
        let (first, sent) = ask(&mut q, "a", true, 10);
        let (second, also) = ask(&mut q, "a", true, 20);
        assert!(sent && also);
        // The second message is answered first.
        assert_eq!(who(q.answered("sms_send", None, "a", Some(second))), Some((20, false)));
        // An answer from another phone, or to something that was given up.
        assert_eq!(who(q.answered("sms_send", None, "b", Some(first))), None);
        assert_eq!(who(q.answered("sms_send", None, "a", Some(second))), None);
        assert_eq!(who(q.answered("sms_send", None, "a", Some(first))), Some((10, false)));
    }

    #[test]
    fn older_apps_get_one_question_at_a_time() {
        let mut q = Questions::default();
        assert!(ask(&mut q, "a", false, 10).1);
        // Waits for its turn; another phone is not held up.
        assert!(!ask(&mut q, "a", false, 20).1);
        assert!(ask(&mut q, "b", false, 30).1);
        // The answer is for the one that was asked, and the next one follows.
        assert_eq!(who(q.answered("sms_send", None, "a", None)), Some((10, true)));
        assert_eq!(who(q.answered("sms_send", None, "a", None)), Some((20, false)));
        assert_eq!(who(q.answered("sms_send", None, "a", None)), None);
        assert_eq!(q.gone("b").len(), 1);
        // One was sent when the phone went away, the other was not.
        ask(&mut q, "a", false, 40);
        ask(&mut q, "a", false, 50);
        assert_eq!(q.gone("a").iter().map(|w| w.1).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn a_late_answer_of_an_older_app() {
        let mut q = Questions::default();
        let thread = |q: &mut Questions, about: &str, id| q.add("sms_thread", Some(about), "a", false, Waiter::Outbox(id), |_| Msg::Ping).0;
        let first = thread(&mut q, "7", 10);
        q.give_up(first);
        thread(&mut q, "8", 20);
        // The answer about conversation 7 is not shown as conversation 8.
        assert_eq!(who(q.answered("sms_thread", Some("7"), "a", None)), None);
        assert_eq!(who(q.answered("sms_thread", Some("8"), "a", None)), Some((20, false)));
    }
}
