//! Clipboard watcher and setter, on Wayland built on the data-control
//! protocols (`ext-data-control-v1`, falling back to
//! `wlr-data-control-unstable-v1`). Where a desktop has neither, see
//! `clipboard_x11`.
//!
//! Runs on its own thread. Only text is synced.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    path::PathBuf,
    sync::{mpsc, Arc},
    thread,
};

use anyhow::{anyhow, bail, Context, Result};
use wayland_client::{
    backend::ObjectId,
    event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_registry, wl_seat},
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::ext::data_control::v1::client as ext;
use wayland_protocols_wlr::data_control::v1::client as wlr;

use crate::{clipboard_x11, proto::MAX_CLIP};

/// Offered alongside our own selections so they are not read back.
const OWN_MIME: &str = "application/x-androlinx-own";
/// Set by password managers; such selections are never synced.
const SECRET_MIMES: &[&str] = &["x-kde-passwordManagerHint"];
const TEXT_MIMES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];

pub struct Clipboard {
    tx: mpsc::Sender<String>,
    wake: File,
}

type OnChange = Arc<dyn Fn(String) + Send + Sync>;

impl Clipboard {
    /// Starts the clipboard thread. `on_change` is called with every new text
    /// selection made by another client. Fails if neither the compositor (with
    /// the protocols) nor an X11 display can be reached; after that first
    /// success the thread reconnects by itself when the compositor restarts.
    pub fn spawn(on_change: impl Fn(String) + Send + Sync + 'static) -> Result<Self> {
        let on_change: OnChange = Arc::new(on_change);
        let mut session = match connect(on_change.clone()) {
            Ok(s) => Some(s),
            // Through X11 only copies of X11 programs would be seen when the
            // compositor could not be reached: better to say that it does not
            // work than to miss the rest silently.
            Err(e) if !lacks_protocols(&e) && wayland_session() => return Err(e.context("the Wayland desktop cannot be reached; is WAYLAND_DISPLAY passed on to this service?")),
            Err(wayland) => {
                log::info!("clipboard: not through Wayland: {wayland:#}");
                return Self::spawn_x11(on_change).map_err(|x11| {
                    log::info!("clipboard: not through X11: {x11:#}");
                    if wayland_session() {
                        wayland.context("this desktop does not let background programs use the clipboard, and there is no Xwayland")
                    } else {
                        x11.context("no desktop session was found")
                    }
                });
            }
        };

        let (mut wake_r, wake_w) = wake_pipe()?;
        let (tx, rx) = mpsc::channel::<String>();

        thread::Builder::new().name("clipboard".into()).spawn(move || loop {
            let (conn, queue, state) = match session.take().map(Ok).unwrap_or_else(|| connect(on_change.clone())) {
                Ok(s) => s,
                Err(_) => {
                    thread::sleep(std::time::Duration::from_secs(3));
                    continue;
                }
            };
            if let Err(e) = run(conn, queue, state, &rx, &mut wake_r) {
                log::warn!("clipboard: {e:#}; reconnecting");
            }
            thread::sleep(std::time::Duration::from_secs(1));
        })?;
        Ok(Self { tx, wake: wake_w })
    }

    fn spawn_x11(on_change: OnChange) -> Result<Self> {
        let mut session = Some(clipboard_x11::connect()?);
        log::info!("clipboard: through X11");
        let (mut wake_r, wake_w) = wake_pipe()?;
        let (tx, rx) = mpsc::channel::<String>();
        thread::Builder::new().name("clipboard".into()).spawn(move || loop {
            let s = match session.take().map(Ok).unwrap_or_else(clipboard_x11::connect) {
                Ok(s) => s,
                Err(_) => {
                    thread::sleep(std::time::Duration::from_secs(3));
                    continue;
                }
            };
            if let Err(e) = clipboard_x11::run(s, &*on_change, &rx, &mut wake_r) {
                log::warn!("clipboard: {e:#}; reconnecting");
            }
            thread::sleep(std::time::Duration::from_secs(1));
        })?;
        Ok(Self { tx, wake: wake_w })
    }

    pub fn set(&self, text: String) {
        if self.tx.send(text).is_ok() {
            let _ = (&self.wake).write(&[1]);
        }
    }
}

/// A pipe to wake the clipboard thread: its reading and its writing end.
fn wake_pipe() -> Result<(File, File)> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) })
}

const NO_PROTOCOLS: &str = "compositor supports neither ext-data-control-v1 nor wlr-data-control-unstable-v1";

fn lacks_protocols(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.to_string() == NO_PROTOCOLS)
}

/// Whether a Wayland compositor runs this session, as far as can be told
/// without reaching it.
fn wayland_session() -> bool {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    if var("XDG_SESSION_TYPE") == "x11" {
        return false;
    }
    // A service may not have been told the kind of session, and what it was
    // told ("wayland", and which display) can be from the last one: what counts
    // is a compositor that answers.
    let answers = |at: PathBuf| std::os::unix::net::UnixStream::connect(at).is_ok();
    let (dir, display) = (PathBuf::from(var("XDG_RUNTIME_DIR")), var("WAYLAND_DISPLAY"));
    !display.is_empty() && answers(dir.join(display))
        || std::fs::read_dir(&dir).into_iter().flatten().flatten().any(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            name.starts_with("wayland-") && !name.ends_with(".lock") && answers(f.path())
        })
}

fn connect(on_change: OnChange) -> Result<(Connection, EventQueue<State>, State)> {
    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).context("no wl_seat")?;

    let (manager, device) =
        if let Ok(m) = globals.bind::<ext::ext_data_control_manager_v1::ExtDataControlManagerV1, _, _>(&qh, 1..=1, ()) {
            let d = m.get_data_device(&seat, &qh, ());
            (Manager::Ext(m), Device::Ext(d))
        } else if let Ok(m) = globals.bind::<wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, _, _>(&qh, 1..=2, ()) {
            let d = m.get_data_device(&seat, &qh, ());
            (Manager::Wlr(m), Device::Wlr(d))
        } else {
            bail!(NO_PROTOCOLS);
        };
    let state = State { manager, device, offers: HashMap::new(), on_change, qh };
    Ok((conn, queue, state))
}

enum Manager {
    Ext(ext::ext_data_control_manager_v1::ExtDataControlManagerV1),
    Wlr(wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1),
}

enum Device {
    Ext(ext::ext_data_control_device_v1::ExtDataControlDeviceV1),
    Wlr(wlr::zwlr_data_control_device_v1::ZwlrDataControlDeviceV1),
}

struct State {
    manager: Manager,
    device: Device,
    /// Mime types announced so far for each live offer.
    offers: HashMap<ObjectId, Vec<String>>,
    on_change: OnChange,
    qh: QueueHandle<State>,
}

impl State {
    fn set_selection(&mut self, text: String) {
        let data = Arc::new(text.into_bytes());
        match (&self.manager, &self.device) {
            (Manager::Ext(m), Device::Ext(d)) => {
                let s = m.create_data_source(&self.qh, data);
                for mime in TEXT_MIMES.iter().chain([&OWN_MIME]) {
                    s.offer(mime.to_string());
                }
                d.set_selection(Some(&s));
            }
            (Manager::Wlr(m), Device::Wlr(d)) => {
                let s = m.create_data_source(&self.qh, data);
                for mime in TEXT_MIMES.iter().chain([&OWN_MIME]) {
                    s.offer(mime.to_string());
                }
                d.set_selection(Some(&s));
            }
            _ => unreachable!(),
        }
    }

    /// Picks the mime type to read from a new selection, if it should be synced.
    fn pick(&mut self, id: &ObjectId) -> Option<String> {
        let mimes = self.offers.remove(id)?;
        if mimes.iter().any(|m| m == OWN_MIME || SECRET_MIMES.contains(&m.as_str())) {
            return None;
        }
        TEXT_MIMES.iter().find(|t| mimes.iter().any(|m| m == *t)).map(|t| t.to_string())
    }

    /// Reads the pipe on a helper thread: the source may be slow, and it may
    /// even be this process.
    fn read_async(&self, read_end: OwnedFd) {
        let cb = self.on_change.clone();
        thread::spawn(move || {
            let mut buf = Vec::new();
            let mut f = File::from(read_end).take(MAX_CLIP as u64 + 1);
            if f.read_to_end(&mut buf).is_err() || buf.is_empty() || buf.len() > MAX_CLIP {
                return;
            }
            if let Ok(text) = String::from_utf8(buf) {
                cb(text);
            }
        });
    }
}

fn pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn serve(data: Arc<Vec<u8>>, fd: OwnedFd) {
    thread::spawn(move || {
        let _ = File::from(fd).write_all(&data);
    });
}

fn run(conn: Connection, mut queue: EventQueue<State>, mut state: State, rx: &mpsc::Receiver<String>, wake: &mut File) -> Result<()> {
    loop {
        queue.dispatch_pending(&mut state)?;
        conn.flush()?;
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [
            libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e.into());
        }
        if fds[0].revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            return Err(anyhow!("Wayland connection closed"));
        }
        if fds[0].revents & libc::POLLIN != 0 {
            guard.read()?;
        } else {
            drop(guard);
        }
        if fds[1].revents & libc::POLLIN != 0 {
            let mut buf = [0u8; 64];
            let _ = wake.read(&mut buf);
            // Only the newest pending text matters.
            if let Some(text) = rx.try_iter().last() {
                state.set_selection(text);
            }
        }
    }
}

macro_rules! data_control {
    ($m:ident, $manager:ident, $Manager:ident, $device:ident, $Device:ident, $offer:ident, $Offer:ident, $source:ident, $Source:ident) => {
        impl Dispatch<$m::$manager::$Manager, ()> for State {
            fn event(_: &mut Self, _: &$m::$manager::$Manager, _: <$m::$manager::$Manager as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }

        impl Dispatch<$m::$device::$Device, ()> for State {
            fn event(state: &mut Self, _: &$m::$device::$Device, event: <$m::$device::$Device as Proxy>::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
                use $m::$device::Event;
                match event {
                    Event::DataOffer { id } => {
                        state.offers.insert(id.id(), Vec::new());
                    }
                    Event::Selection { id: Some(offer) } => {
                        if let Some(mime) = state.pick(&offer.id()) {
                            if let Ok((r, w)) = pipe() {
                                offer.receive(mime, w.as_fd());
                                // The fd must be on the wire before our copy is closed.
                                let _ = conn.flush();
                                drop(w);
                                state.read_async(r);
                            }
                        }
                        offer.destroy();
                    }
                    Event::PrimarySelection { id: Some(offer) } => {
                        state.offers.remove(&offer.id());
                        offer.destroy();
                    }
                    _ => {}
                }
            }

            event_created_child!(State, $m::$device::$Device, [
                $m::$device::EVT_DATA_OFFER_OPCODE => ($m::$offer::$Offer, ()),
            ]);
        }

        impl Dispatch<$m::$offer::$Offer, ()> for State {
            fn event(state: &mut Self, offer: &$m::$offer::$Offer, event: <$m::$offer::$Offer as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                if let $m::$offer::Event::Offer { mime_type } = event {
                    if let Some(v) = state.offers.get_mut(&offer.id()) {
                        v.push(mime_type);
                    }
                }
            }
        }

        impl Dispatch<$m::$source::$Source, Arc<Vec<u8>>> for State {
            fn event(_: &mut Self, source: &$m::$source::$Source, event: <$m::$source::$Source as Proxy>::Event, data: &Arc<Vec<u8>>, _: &Connection, _: &QueueHandle<Self>) {
                use $m::$source::Event;
                match event {
                    Event::Send { mime_type, fd } => {
                        if mime_type != OWN_MIME {
                            serve(data.clone(), fd);
                        }
                    }
                    Event::Cancelled => source.destroy(),
                    _ => {}
                }
            }
        }
    };
}

data_control!(
    ext,
    ext_data_control_manager_v1,
    ExtDataControlManagerV1,
    ext_data_control_device_v1,
    ExtDataControlDeviceV1,
    ext_data_control_offer_v1,
    ExtDataControlOfferV1,
    ext_data_control_source_v1,
    ExtDataControlSourceV1
);
data_control!(
    wlr,
    zwlr_data_control_manager_v1,
    ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1,
    ZwlrDataControlDeviceV1,
    zwlr_data_control_offer_v1,
    ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1,
    ZwlrDataControlSourceV1
);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
