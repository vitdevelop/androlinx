//! The clipboard of an X11 session: follows the `CLIPBOARD` selection and
//! owns it for texts that arrive from other devices.
//!
//! Also used on GNOME, whose Wayland side offers background programs nothing
//! of the kind, but which keeps the clipboard of its X11 side (Xwayland) in
//! step. Runs on its own thread. Only text is synced.

use std::{
    collections::VecDeque,
    fs::File,
    io::Read,
    os::fd::{AsRawFd, RawFd},
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use x11rb::{
    connection::{Connection as _, RequestConnection as _},
    protocol::{
        xfixes::{ConnectionExt as _, SelectionEventMask},
        xproto::{
            Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property, SelectionNotifyEvent, SelectionRequestEvent, Window, WindowClass,
            Timestamp, SELECTION_NOTIFY_EVENT,
        },
        Event,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
    CURRENT_TIME, NONE,
};

use crate::proto::MAX_CLIP;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        INCR,
        UTF8_STRING,
        TEXT,
        TEXT_UTF8: b"text/plain;charset=utf-8",
        TEXT_PLAIN: b"text/plain",
        // Set by password managers; such texts are never synced.
        SECRET: b"x-kde-passwordManagerHint",
        ANDROLINX_CLIP,
        ANDROLINX_FORMATS,
    }
}

/// How long the program that owns the clipboard may take to hand it over.
const PATIENCE: Duration = Duration::from_secs(5);

/// A text being fetched from its owner. The numbers are what was asked for and
/// the time of the change it was asked about: answers about an earlier change
/// can still arrive, and must not be taken for the ones that are waited for.
enum Fetch {
    Idle,
    /// Asked which formats there are.
    Targets(Instant, Timestamp),
    /// Asked for the text.
    Text(Instant, Timestamp, Atom),
    /// Getting a long text in pieces.
    Pieces(Instant, Vec<u8>),
}

pub struct Session {
    conn: RustConnection,
    /// Owns the clipboard for texts that arrive from other devices.
    window: Window,
    root: Window,
    /// Receives the text that is being fetched: a new window for each change
    /// of the clipboard. A long text that was given up half way could
    /// otherwise go on in the middle of the next one.
    inbox: Window,
    /// Windows of texts that were given up, the oldest first. Their programs
    /// may still write there; some of them end when a window is gone.
    given_up: VecDeque<Window>,
    atoms: Atoms,
    fetch: Fetch,
    /// The text this program put on the clipboard, while it is still there.
    own: Option<String>,
}

pub fn connect() -> Result<Session> {
    if std::env::var_os("DISPLAY").is_none() {
        bail!("no X11 display");
    }
    let (conn, screen) = x11rb::connect(None).context("connecting to the X11 display")?;
    let atoms = Atoms::new(&conn)?.reply()?;
    conn.xfixes_query_version(5, 0)?.reply().context("the display has no XFIXES")?;
    let screen = &conn.setup().roots[screen];
    let root = screen.root;
    let window = small_window(&conn, root)?;
    conn.xfixes_select_selection_input(window, atoms.CLIPBOARD, SelectionEventMask::SET_SELECTION_OWNER)?;
    conn.flush()?;
    Ok(Session { conn, window, root, inbox: NONE, given_up: VecDeque::new(), atoms, fetch: Fetch::Idle, own: None })
}

/// An invisible window that is told of changes of its properties: that is how
/// the pieces of a long text are announced.
fn small_window(conn: &RustConnection, root: Window) -> Result<Window> {
    let window = conn.generate_id()?;
    conn.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE))?.check()?;
    Ok(window)
}

/// Runs until the connection breaks. Texts to put on the clipboard come
/// through `rx`, announced by a byte in `wake`.
pub fn run(mut s: Session, on_change: &(dyn Fn(String) + Send + Sync), rx: &mpsc::Receiver<String>, wake: &mut File) -> Result<()> {
    loop {
        while let Some(ev) = s.conn.poll_for_event()? {
            if let Some(text) = s.event(ev)? {
                on_change(text);
            }
        }
        while let Ok(text) = rx.try_recv() {
            s.set(text)?;
        }
        s.conn.flush()?;
        wait(s.conn.stream().as_raw_fd(), wake.as_raw_fd())?;
        let mut buf = [0u8; 64];
        while matches!(wake.read(&mut buf), Ok(n) if n > 0) {}
    }
}

fn wait(a: RawFd, b: RawFd) -> Result<()> {
    let mut fds = [a, b].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
    if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e.into());
        }
    }
    Ok(())
}

impl Session {
    fn ask(&self, target: Atom, property: Atom, time: Timestamp) -> Result<()> {
        self.conn.convert_selection(self.inbox, self.atoms.CLIPBOARD, target, property, time)?;
        self.conn.flush()?;
        Ok(())
    }

    fn set(&mut self, text: String) -> Result<()> {
        if !matches!(self.fetch, Fetch::Idle) {
            self.give_up();
        }
        self.own = Some(text);
        self.conn.set_selection_owner(self.window, self.atoms.CLIPBOARD, CURRENT_TIME)?;
        self.conn.flush()?;
        Ok(())
    }

    /// Makes room for a new text, and leaves one that was not finished alone.
    fn new_inbox(&mut self) -> Result<()> {
        if self.inbox != NONE {
            if matches!(self.fetch, Fetch::Idle) {
                self.conn.destroy_window(self.inbox)?;
            } else {
                self.give_up();
            }
        }
        self.inbox = small_window(&self.conn, self.root)?;
        while self.given_up.len() > 16 {
            if let Some(w) = self.given_up.pop_front() {
                self.conn.destroy_window(w)?;
            }
        }
        Ok(())
    }

    fn give_up(&mut self) {
        self.fetch = Fetch::Idle;
        if self.inbox != NONE {
            self.given_up.push_back(std::mem::replace(&mut self.inbox, NONE));
        }
    }

    /// Whether the clipboard is this program's own right now. A notice about an
    /// earlier owner can be read only after a text was put there.
    fn is_ours(&self) -> Result<bool> {
        Ok(self.conn.get_selection_owner(self.atoms.CLIPBOARD)?.reply()?.owner == self.window)
    }

    /// Handles one event; returns a text that another program has copied.
    fn event(&mut self, ev: Event) -> Result<Option<String>> {
        match ev {
            Event::XfixesSelectionNotify(e) if e.selection == self.atoms.CLIPBOARD => {
                if e.owner != self.window && e.owner != NONE && !self.is_ours()? {
                    self.own = None;
                    self.new_inbox()?;
                    self.fetch = Fetch::Targets(Instant::now(), e.timestamp);
                    self.ask(self.atoms.TARGETS, self.atoms.ANDROLINX_FORMATS, e.timestamp)?;
                }
            }
            Event::SelectionNotify(e) if e.requestor == self.inbox => return self.arrived(&e),
            Event::PropertyNotify(e) if e.window == self.inbox && e.atom == self.atoms.ANDROLINX_CLIP && e.state == Property::NEW_VALUE => return self.piece(),
            Event::SelectionRequest(e) => self.hand_over(&e)?,
            Event::SelectionClear(e) if e.selection == self.atoms.CLIPBOARD && !self.is_ours()? => self.own = None,
            _ => {}
        }
        Ok(None)
    }

    fn arrived(&mut self, e: &SelectionNotifyEvent) -> Result<Option<String>> {
        let waited_for = match self.fetch {
            Fetch::Targets(_, time) => answers(e, self.atoms.TARGETS, time),
            Fetch::Text(_, time, target) => answers(e, target, time),
            _ => false,
        };
        if !waited_for {
            return Ok(None);
        }
        match std::mem::replace(&mut self.fetch, Fetch::Idle) {
            Fetch::Targets(at, time) if at.elapsed() < PATIENCE => {
                // An owner that cannot list its formats may still have text.
                let list: Vec<Atom> = if e.property == NONE {
                    vec![self.atoms.UTF8_STRING]
                } else {
                    // Some old programs call the kind of this list TARGETS, not
                    // ATOM. One that cannot be read at all is left alone: it
                    // could say that the text is a password.
                    let p = self.conn.get_property(true, self.inbox, e.property, AtomEnum::ANY, 0, 4096)?.reply()?;
                    if p.value.is_empty() {
                        vec![self.atoms.UTF8_STRING]
                    } else {
                        p.value32().map(Iterator::collect).unwrap_or_default()
                    }
                };
                if list.contains(&self.atoms.SECRET) {
                    return Ok(None);
                }
                let wanted = [self.atoms.UTF8_STRING, self.atoms.TEXT_UTF8, self.atoms.TEXT_PLAIN, AtomEnum::STRING.into()];
                if let Some(&t) = wanted.iter().find(|t| list.contains(t)) {
                    self.fetch = Fetch::Text(Instant::now(), time, t);
                    self.ask(t, self.atoms.ANDROLINX_CLIP, time)?;
                }
                Ok(None)
            }
            Fetch::Text(at, ..) if at.elapsed() < PATIENCE && e.property != NONE => {
                let p = self.conn.get_property(true, self.inbox, e.property, AtomEnum::ANY, 0, (MAX_CLIP / 4 + 1) as u32)?.reply()?;
                if p.type_ == self.atoms.INCR {
                    // Reading (and removing) the property asks for the first piece.
                    self.fetch = Fetch::Pieces(Instant::now(), Vec::new());
                    return Ok(None);
                }
                Ok(if p.bytes_after == 0 { text(p.value, p.type_ == u32::from(AtomEnum::STRING)) } else { None })
            }
            // It took too long, or the text could not be had.
            _ => Ok(None),
        }
    }

    fn piece(&mut self) -> Result<Option<String>> {
        // The same notice comes for every answer, long before a first piece.
        if !matches!(self.fetch, Fetch::Pieces(..)) {
            return Ok(None);
        }
        let Fetch::Pieces(at, mut all) = std::mem::replace(&mut self.fetch, Fetch::Idle) else { return Ok(None) };
        let p = self.conn.get_property(true, self.inbox, self.atoms.ANDROLINX_CLIP, AtomEnum::ANY, 0, (MAX_CLIP / 4 + 1) as u32)?.reply()?;
        if p.value.is_empty() {
            return Ok(text(all, p.type_ == u32::from(AtomEnum::STRING)));
        }
        all.extend_from_slice(&p.value);
        if at.elapsed() < PATIENCE && all.len() <= MAX_CLIP {
            self.fetch = Fetch::Pieces(Instant::now(), all);
        } else {
            self.give_up();
        }
        Ok(None)
    }

    /// Another program pastes the text this one put on the clipboard.
    fn hand_over(&self, e: &SelectionRequestEvent) -> Result<()> {
        // Very old programs leave the property out and mean the target.
        let property = if e.property == NONE { e.target } else { e.property };
        let a = &self.atoms;
        let old = Atom::from(AtomEnum::STRING);
        let mut given = false;
        if let Some(text) = self.own.as_ref().filter(|_| e.selection == a.CLIPBOARD) {
            if e.target == a.TARGETS {
                let list = [a.TARGETS, a.UTF8_STRING, a.TEXT_UTF8, a.TEXT_PLAIN, a.TEXT, old];
                self.conn.change_property32(PropMode::REPLACE, e.requestor, property, AtomEnum::ATOM, &list)?;
                given = true;
            } else if text.len() + 64 < self.conn.maximum_request_bytes() {
                let (kind, bytes) = match e.target {
                    t if t == old => (old, latin1(text)),
                    // "Any text": the answer says which kind it is.
                    t if t == a.TEXT => (a.UTF8_STRING, text.as_bytes().to_vec()),
                    t if [a.UTF8_STRING, a.TEXT_UTF8, a.TEXT_PLAIN].contains(&t) => (t, text.as_bytes().to_vec()),
                    _ => (NONE, Vec::new()),
                };
                if kind != NONE {
                    self.conn.change_property8(PropMode::REPLACE, e.requestor, property, kind, &bytes)?;
                    given = true;
                }
            }
        }
        let answer = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: e.time,
            requestor: e.requestor,
            selection: e.selection,
            target: e.target,
            property: if given { property } else { NONE },
        };
        self.conn.send_event(false, e.requestor, EventMask::NO_EVENT, answer)?;
        self.conn.flush()?;
        Ok(())
    }
}

/// Whether this is the answer to a question for `target` asked about the change
/// at `time`. Programs repeat the time; a careless one leaves it out.
fn answers(e: &SelectionNotifyEvent, target: Atom, time: Timestamp) -> bool {
    e.target == target && (e.time == time || e.time == CURRENT_TIME)
}

/// For programs that know nothing newer: what does not fit is a question mark.
fn latin1(text: &str) -> Vec<u8> {
    text.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect()
}

/// `latin1`: the old format for plain text.
fn text(bytes: Vec<u8>, latin1: bool) -> Option<String> {
    if bytes.is_empty() || bytes.len() > MAX_CLIP {
        return None;
    }
    if latin1 && !bytes.is_ascii() {
        return Some(bytes.iter().map(|&b| char::from(b)).collect());
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_answers() {
        let e = |target, time| SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time, requestor: 1, selection: 2, target, property: 3 };
        assert!(answers(&e(10, 500), 10, 500));
        // Formats that were asked for about the change before.
        assert!(!answers(&e(10, 400), 10, 500));
        // The list of formats while the text is waited for.
        assert!(!answers(&e(10, 500), 11, 500));
        assert!(answers(&e(10, CURRENT_TIME), 10, 500));
    }

    #[test]
    fn decoding() {
        assert_eq!(text(b"abc".to_vec(), false).as_deref(), Some("abc"));
        assert_eq!(text("žluť".as_bytes().to_vec(), false).as_deref(), Some("žluť"));
        assert_eq!(text(vec![0xe9], true).as_deref(), Some("é"));
        assert_eq!(latin1("né ž"), [b'n', 0xe9, b' ', b'?']);
        assert_eq!(text(vec![0xff, 0xfe], false), None);
        assert_eq!(text(Vec::new(), false), None);
    }
}
