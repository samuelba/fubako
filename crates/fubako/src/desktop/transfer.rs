//! Files dragged into, out of and across the window, and files on the clipboard.
//!
//! winit, under iced, takes no drops on Wayland, starts no drags and puts only text on the
//! clipboard. So Fubako does that itself: it joins the window's own Wayland connection with an
//! event queue and a data device of its own, as smithay-clipboard does for the clipboard.
//!
//! GNOME sends drops, and the clipboard, to only the data device a client made last, and the
//! clipboard iced keeps makes one too. So the window [renews](Device::renew) its device each
//! time it loses the keyboard, before anything can be dragged onto it, and as it starts a drag.
//!
//! A drag and an offer to the clipboard both need the serial of a recent input: the device
//! listens to the pointer and keyboard for it.

mod token;

use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fubako_core::Location;
use iced::Point;
use iced::futures::Stream;
use iced::futures::channel::mpsc;
use rustix::event::EventfdFlags;
use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_pointer::{self, ButtonState, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

pub use token::Pending;

use super::hold::{self, Offered};
use super::uri_list::{self, Copied, GNOME_COPIED, KDE_CUT, URI_LIST};
use super::wayland;

/// Lists of files larger than this are not read.
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// A source quiet for this long has stopped sending.
const STALL_SECONDS: i64 = 5;
/// How long a text field waits for what is pasted into it.
const TEXT_PATIENCE: Duration = Duration::from_secs(1);

/// What a drop does with the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Copy,
    Move,
}

impl Action {
    fn wanted(self) -> DndAction {
        match self {
            Self::Copy => DndAction::Copy,
            Self::Move => DndAction::Move,
        }
    }

    fn settled(action: DndAction) -> Option<Self> {
        if action.contains(DndAction::Move) {
            Some(Self::Move)
        } else if action.contains(DndAction::Copy) {
            Some(Self::Copy)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The device is ready; it is handed over once, before anything else.
    Ready(Device),
    /// Files are dragged over the window, now at this point of it.
    Over(Point),
    /// What they are, where their source tells before they are dropped.
    Held(Vec<Location>),
    /// They left, or were let go where they cannot be dropped.
    Left,
    Dropped {
        files: Vec<Location>,
        action: Action,
        at: Point,
        /// They were dragged from this window.
        own: bool,
    },
    /// A drag this window started is over; `None` when nobody took it.
    Ended(Option<Action>),
    /// The clipboard changed: it holds files, or not.
    Clipboard { files: bool },
}

/// A picture that follows the pointer, as premultiplied BGRA.
#[derive(Debug, Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    pub pixels: Vec<u8>,
    /// Shown instead while letting go would copy the files.
    pub copying: Vec<u8>,
}

/// The window's data device, shared with the thread that listens to it.
#[derive(Clone)]
pub struct Device {
    shared: Arc<Mutex<Shared>>,
    listener: Arc<Listener>,
}

/// The thread that listens to the compositor.
struct Listener {
    /// Written to wake it for the last time.
    wake: OwnedFd,
    /// Closed once it is gone.
    gone: Mutex<Receiver<()>>,
}

impl std::fmt::Debug for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Device").finish_non_exhaustive()
    }
}

/// What this window put on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Own {
    Files(Copied),
    Text(String),
}

impl Own {
    fn as_text(&self) -> String {
        match self {
            Self::Files(copied) => copied.as_text(),
            Self::Text(text) => text.clone(),
        }
    }

    fn offered(&self) -> Offered {
        let mut offered = Vec::new();
        if let Self::Files(copied) = self {
            offered.push((GNOME_COPIED, copied.write_gnome()));
            offered.push((URI_LIST, uri_list::write(&copied.files)));
            if copied.cut {
                offered.push((KDE_CUT, "1".to_owned()));
            }
        }
        for kind in ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"] {
            offered.push((kind, self.as_text()));
        }
        let owned = offered
            .into_iter()
            .map(|(kind, text)| (kind.to_owned(), text));
        Arc::new(owned.collect())
    }
}

struct Shared {
    connection: Connection,
    handle: QueueHandle<State>,
    manager: Option<WlDataDeviceManager>,
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    activation: Option<XdgActivationV1>,
    seats: Vec<Seat>,
    /// What is on the clipboard, with the types it is offered as.
    selection: Option<(WlDataOffer, Vec<String>)>,
    /// What this window put on the clipboard, until something else is copied.
    own: Option<(WlDataSource, Own)>,
    /// What was copied can be left to a process without a window.
    can_leave: bool,
    /// The serial of the window's latest input.
    serial: Option<u32>,
    /// The serial of the button held down in the window.
    pressed: Option<u32>,
    /// What is dragged over the window.
    over: Option<Over>,
    /// The drag this window started.
    drag: Option<Drag>,
}

struct Over {
    offer: WlDataOffer,
    serial: u32,
    at: Point,
    action: Option<Action>,
    /// What was last asked of the compositor, to ask only for changes.
    asked: Asked,
    /// It comes from this window.
    own: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Nothing,
    Refusal,
    For(Action),
}

struct Drag {
    source: WlDataSource,
    /// A type only this drag is offered as, to know it again over the window.
    mark: String,
    files: Vec<Location>,
    icon: Option<DragIcon>,
    action: Option<Action>,
}

/// The picture beside the pointer.
struct DragIcon {
    surface: WlSurface,
    usual: WlBuffer,
    copying: WlBuffer,
}

impl DragIcon {
    fn show(&self, copying: bool) {
        let buffer = if copying { &self.copying } else { &self.usual };
        self.surface.attach(Some(buffer), 0, 0);
        self.surface.damage(0, 0, i32::MAX, i32::MAX);
    }
}

impl Drag {
    /// Takes over what the compositor says letting go would do. True if the picture changed.
    fn settle(&mut self, action: Option<Action>) -> bool {
        let copied = |action| action == Some(Action::Copy);
        let changed = copied(self.action) != copied(action);
        self.action = action;
        let Some(icon) = self.icon.as_ref().filter(|_| changed) else {
            return false;
        };
        icon.show(copied(action));
        icon.surface.commit();
        true
    }

    fn end(self) {
        self.source.destroy();
        if let Some(icon) = self.icon {
            icon.surface.destroy();
            icon.usual.destroy();
            icon.copying.destroy();
        }
    }
}

struct Seat {
    proxy: WlSeat,
    device: Option<WlDataDevice>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
}

impl Shared {
    /// Gives every seat a data device once there is a manager to make them.
    fn attach(&mut self) {
        let Some(manager) = &self.manager else {
            return;
        };
        for seat in &mut self.seats {
            if seat.device.is_none() {
                seat.device = Some(manager.get_data_device(&seat.proxy, &self.handle, ()));
            }
        }
    }

    fn forget_selection(&mut self) {
        if let Some((offer, _)) = self.selection.take() {
            offer.destroy();
        }
    }

    fn device(&self) -> Result<&WlDataDevice, String> {
        self.seats
            .iter()
            .find_map(|seat| seat.device.as_ref())
            .ok_or_else(|| "the window has no seat".to_owned())
    }

    fn flush(&self) -> Result<(), String> {
        self.connection
            .flush()
            .map_err(|error| format!("cannot reach the compositor: {error}"))
    }

    /// A surface showing `picture`, for the compositor to draw beside the pointer.
    fn icon(&self, picture: &Picture) -> Option<DragIcon> {
        let (compositor, shm) = (self.compositor.as_ref()?, self.shm.as_ref()?);
        let (width, height) = (
            i32::try_from(picture.width).ok()?,
            i32::try_from(picture.height).ok()?,
        );
        let size = i32::try_from(picture.pixels.len()).ok()?;
        let alike = picture.copying.len() == picture.pixels.len();
        if size == 0 || size != width * height * 4 || !alike {
            return None;
        }
        let memory = rustix::fs::memfd_create("fubako-drag", rustix::fs::MemfdFlags::CLOEXEC)
            .map(std::fs::File::from)
            .ok()?;
        for pixels in [&picture.pixels, &picture.copying] {
            std::io::Write::write_all(&mut &memory, pixels).ok()?;
        }
        let pool = shm.create_pool(memory.as_fd(), size.checked_mul(2)?, &self.handle, ());
        let format = wl_shm::Format::Argb8888;
        let buffer =
            |start| pool.create_buffer(start, width, height, width * 4, format, &self.handle, ());
        let (usual, copying) = (buffer(0), buffer(size));
        pool.destroy();
        Some(DragIcon {
            surface: compositor.create_surface(&self.handle, ()),
            usual,
            copying,
        })
    }
}

impl Device {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stops listening. To be called before the last window closes, as its display goes with it;
    /// no other clone may be kept.
    pub fn close(self) {
        let Self { shared, listener } = self;
        drop(shared);
        let _ = rustix::io::write(&listener.wake, &1_u64.to_ne_bytes());
        let gone = listener.gone.lock();
        let gone = gone.unwrap_or_else(PoisonError::into_inner);
        if gone.recv_timeout(Duration::from_secs(1)) == Err(RecvTimeoutError::Timeout) {
            tracing::warn!("still listening to the compositor");
        }
    }

    /// Makes the data devices anew, so that they are the client's newest: GNOME sends drops and
    /// the clipboard to that one alone.
    ///
    /// The old devices are kept, not released: GNOME may already have sent one an offer, and
    /// libwayland drops an event for a released object without the offer it makes, after which
    /// the next object the compositor makes breaks the connection.
    pub fn renew(&self) {
        let mut shared = self.lock();
        if shared.drag.is_some() || shared.over.is_some() {
            return;
        }
        shared.forget_selection();
        for seat in &mut shared.seats {
            seat.device = None;
        }
        shared.attach();
        if let Err(error) = shared.flush() {
            tracing::debug!(%error, "cannot renew the data device");
        }
    }

    /// Starts dragging `files` out of `window`, whose button must be held down. From then on
    /// the compositor has the pointer: the window gets [`Event`]s instead of pointer events, and
    /// no release of the button.
    pub fn drag(
        &self,
        window: &dyn iced::window::Window,
        files: Vec<Location>,
        picture: Option<&Picture>,
    ) -> Result<(), String> {
        // The files may be dropped on this very window.
        self.renew();
        let mut shared = self.lock();
        let surface = wayland::surface(window, &shared.connection)?;
        let serial = shared.pressed.ok_or("no button is held down")?;
        let manager = shared
            .manager
            .as_ref()
            .ok_or("the compositor has no drag and drop")?;
        if manager.version() < 3 {
            return Err("the compositor's drag and drop is too old".to_owned());
        }
        let copied = Copied { files, cut: false };
        let mark = mark();
        let offered: Offered = Arc::new(vec![
            (URI_LIST.to_owned(), uri_list::write(&copied.files)),
            ("text/plain;charset=utf-8".to_owned(), copied.as_text()),
            (mark.clone(), String::new()),
        ]);
        let source = manager.create_data_source(&shared.handle, Arc::clone(&offered));
        for (kind, _) in offered.iter() {
            source.offer(kind.clone());
        }
        source.set_actions(DndAction::Copy | DndAction::Move);
        let icon = picture.and_then(|picture| shared.icon(picture));
        shared.device()?.start_drag(
            Some(&source),
            &surface,
            icon.as_ref().map(|icon| &icon.surface),
            serial,
        );
        if let (Some(icon), Some(picture)) = (&icon, picture) {
            let surface = &icon.surface;
            let scale = i32::try_from(picture.scale.max(1)).unwrap_or(1);
            if surface.version() >= 3 {
                surface.set_buffer_scale(scale);
            }
            // Beside the pointer, so it does not cover what is under it.
            icon.show(false);
            if surface.version() >= 5 {
                surface.offset(10, 6);
            }
            surface.commit();
        }
        shared.pressed = None;
        shared.drag = Some(Drag {
            source,
            mark,
            files: copied.files,
            icon,
            action: None,
        });
        shared.flush()
    }

    /// Says what dropping here would do: `None` when nothing can be dropped here. The compositor
    /// has the last word, as it knows the keys held down.
    pub fn propose(&self, action: Option<Action>) {
        let mut shared = self.lock();
        let Some(over) = &mut shared.over else {
            return;
        };
        let asked = action.map_or(Asked::Refusal, Asked::For);
        if over.asked == asked {
            return;
        }
        over.asked = asked;
        if let Some(action) = action {
            over.offer.accept(over.serial, Some(URI_LIST.to_owned()));
            over.offer
                .set_actions(DndAction::Copy | DndAction::Move, action.wanted());
        } else {
            over.offer.accept(over.serial, None);
            over.offer
                .set_actions(DndAction::empty(), DndAction::empty());
        }
        if let Err(error) = shared.flush() {
            tracing::debug!(%error, "cannot answer the drag");
        }
    }

    /// Puts files on the clipboard. The window must have the keyboard.
    pub fn copy(&self, copied: Copied) -> Result<(), String> {
        self.put(Own::Files(copied))
    }

    /// Puts text on the clipboard, as [`Self::copy`] does files.
    pub fn copy_text(&self, text: String) -> Result<(), String> {
        self.put(Own::Text(text))
    }

    /// Keeps what this window copied on the clipboard after it closed, where the compositor lets
    /// it. To be called before it closes.
    pub fn leave_copied(&self) {
        let shared = self.lock();
        let Some((_, own)) = shared.own.as_ref().filter(|_| shared.can_leave) else {
            return;
        };
        if let Err(error) = hold::leave(&own.offered()) {
            tracing::warn!(%error, "what was copied is gone with the window");
        }
    }

    fn put(&self, own: Own) -> Result<(), String> {
        let mut shared = self.lock();
        let manager = shared
            .manager
            .as_ref()
            .ok_or("the compositor has no clipboard")?;
        let serial = shared.serial.ok_or("the window has had no input yet")?;
        let offered = own.offered();
        let source = manager.create_data_source(&shared.handle, Arc::clone(&offered));
        for (kind, _) in offered.iter() {
            source.offer(kind.clone());
        }
        shared.device()?.set_selection(Some(&source), serial);
        shared.flush()?;
        shared.own = Some((source, own));
        Ok(())
    }

    /// Takes back what this window put on the clipboard, as after pasting cut files.
    pub fn forget(&self) {
        let mut shared = self.lock();
        let Some((source, _)) = shared.own.take() else {
            return;
        };
        if let (Ok(device), Some(serial)) = (shared.device(), shared.serial) {
            device.set_selection(None, serial);
        }
        source.destroy();
        let _ = shared.flush();
    }

    /// Asks for the files on the clipboard.
    pub fn paste(&self) -> Pasted {
        let shared = self.lock();
        match &shared.own {
            Some((_, Own::Files(copied))) => return Pasted::Own(Some(copied.clone())),
            Some((_, Own::Text(_))) => return Pasted::Own(None),
            None => {}
        }
        let ask = |kind: &str| {
            let (offer, types) = shared.selection.as_ref()?;
            types.iter().find(|offered| *offered == kind)?;
            request(&shared.connection, offer, kind)
                .inspect_err(|error| tracing::warn!(%error, "cannot ask for the clipboard"))
                .ok()
        };
        Pasted::Sent {
            gnome: ask(GNOME_COPIED),
            list: ask(URI_LIST),
            cut: ask(KDE_CUT),
        }
    }

    /// The text on the clipboard, for the window's text fields. Waits only shortly for its source,
    /// as the window waits too.
    pub fn paste_text(&self) -> Option<String> {
        let asked = {
            let shared = self.lock();
            if let Some((_, own)) = &shared.own {
                return Some(own.as_text());
            }
            let (offer, types) = shared.selection.as_ref()?;
            request(&shared.connection, offer, text_type(types)?).ok()?
        };
        let (sender, text) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("fubako-paste".into())
            .spawn(move || {
                let _ = sender.send(read_all(asked));
            })
            .ok()?;
        let bytes = text.recv_timeout(TEXT_PATIENCE).ok()?;
        let bytes = bytes
            .inspect_err(|error| tracing::warn!(%error, "cannot read the clipboard"))
            .ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The files this window cut, which show dimmed until they are pasted.
    pub fn cut_files(&self) -> Vec<Location> {
        match &self.lock().own {
            Some((_, Own::Files(copied))) if copied.cut => copied.files.clone(),
            _ => Vec::new(),
        }
    }
}

/// The best of the offered `types` to read text as.
fn text_type(types: &[String]) -> Option<&'static str> {
    let known = [
        "text/plain;charset=utf-8",
        "UTF8_STRING",
        "text/plain",
        "STRING",
    ];
    known
        .into_iter()
        .find(|known| types.iter().any(|offered| offered == known))
}

/// A MIME type no other drag has.
fn mark() -> String {
    static DRAGS: AtomicU32 = AtomicU32::new(0);
    let number = DRAGS.fetch_add(1, Ordering::Relaxed);
    format!("application/x-fubako-drag-{}-{number}", std::process::id())
}

/// What is dragged over the windows of `display`, an address from [`wayland::display`], and what
/// is on the clipboard, for as long as the stream is kept.
pub fn events(display: usize) -> impl Stream<Item = Event> {
    let (sender, receiver) = mpsc::unbounded();
    let spawned = std::thread::Builder::new()
        .name("fubako-transfer".into())
        .spawn(move || {
            let (here, gone) = std::sync::mpsc::channel();
            if let Err(error) = listen(display, sender, gone) {
                tracing::warn!(%error, "no drag and drop or file clipboard");
            }
            drop(here);
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "no drag and drop or file clipboard");
    }
    receiver
}

fn listen(
    display: usize,
    sender: mpsc::UnboundedSender<Event>,
    gone: Receiver<()>,
) -> Result<(), String> {
    let wake = rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)
        .map_err(|error| error.to_string())?;
    let listener = Arc::new(Listener {
        wake,
        gone: Mutex::new(gone),
    });
    let connection = wayland::join(display);
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    connection.display().get_registry(&handle, ());
    let shared = Arc::new(Mutex::new(Shared {
        connection: connection.clone(),
        handle,
        manager: None,
        compositor: None,
        shm: None,
        activation: None,
        seats: Vec::new(),
        selection: None,
        own: None,
        can_leave: false,
        serial: None,
        pressed: None,
        over: None,
        drag: None,
    }));
    let device = Device {
        shared,
        listener: Arc::clone(&listener),
    };
    let mut state = State {
        connection,
        sender,
        device: device.clone(),
        offers: HashMap::new(),
    };
    queue
        .roundtrip(&mut state)
        .map_err(|error| error.to_string())?;
    if device.lock().manager.is_none() {
        return Err("the compositor has no drag and drop".to_owned());
    }
    state.send(Event::Ready(device));
    while !state.sender.is_closed() && next_events(&mut queue, &mut state, &listener.wake)? {}
    Ok(())
}

/// Waits for events and handles them. False once `wake` was written to.
fn next_events(
    queue: &mut EventQueue<State>,
    state: &mut State,
    wake: &OwnedFd,
) -> Result<bool, String> {
    use rustix::event::{PollFd, PollFlags, poll};
    let words = |error: &dyn std::fmt::Display| error.to_string();
    queue.dispatch_pending(state).map_err(|e| words(&e))?;
    queue.flush().map_err(|e| words(&e))?;
    // Another thread may have read events for this one since.
    let Some(guard) = queue.prepare_read() else {
        return Ok(true);
    };
    let socket = guard.connection_fd();
    let mut ready = [
        PollFd::new(&socket, PollFlags::IN | PollFlags::ERR),
        PollFd::new(wake, PollFlags::IN),
    ];
    match poll(&mut ready, None) {
        Ok(_) => {}
        Err(rustix::io::Errno::INTR) => return Ok(true),
        Err(error) => return Err(words(&error)),
    }
    if !ready[1].revents().is_empty() {
        return Ok(false);
    }
    match guard.read() {
        Ok(_) => Ok(true),
        Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(true),
        Err(error) => Err(words(&error)),
    }
}

struct State {
    connection: Connection,
    sender: mpsc::UnboundedSender<Event>,
    device: Device,
    /// The types of the offers made so far.
    offers: HashMap<ObjectId, Vec<String>>,
}

impl State {
    fn send(&self, event: Event) {
        let _ = self.sender.unbounded_send(event);
    }

    /// Reads what was dropped, on a thread of its own as the source may be slow, and hands it on.
    fn take(&self, over: Over) {
        let Some(action) = over.action.filter(|_| matches!(over.asked, Asked::For(_))) else {
            over.offer.destroy();
            self.flush();
            self.send(Event::Left);
            return;
        };
        let at = over.at;
        // This thread also answers for our own source, so an own drag must not be read from it.
        let own = self.device.lock().drag.as_ref().map(|it| it.files.clone());
        if let Some(files) = own.filter(|_| over.own) {
            over.offer.finish();
            over.offer.destroy();
            self.flush();
            self.send(Event::Dropped {
                files,
                action,
                at,
                own: true,
            });
            return;
        }
        let sender = self.sender.clone();
        let asked = request(&self.connection, &over.offer, URI_LIST);
        let spawned = std::thread::Builder::new()
            .name("fubako-drop".into())
            .spawn(move || {
                let read = asked.and_then(read_all);
                if read.is_ok() {
                    over.offer.finish();
                }
                over.offer.destroy();
                // The window may have closed meanwhile.
                if let Some(backend) = over.offer.backend().upgrade() {
                    let _ = backend.flush();
                }
                let event = match read {
                    Ok(bytes) => Event::Dropped {
                        files: uri_list::read(&String::from_utf8_lossy(&bytes)),
                        action,
                        at,
                        own: false,
                    },
                    Err(error) => {
                        tracing::warn!(%error, "cannot read what was dropped");
                        Event::Left
                    }
                };
                let _ = sender.unbounded_send(event);
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "cannot read what was dropped");
            self.send(Event::Left);
        }
    }

    /// Asks what is dragged over the window, on a thread of its own as the source may be slow.
    fn look(&self, offer: &WlDataOffer) {
        let Ok(asked) = request(&self.connection, offer, URI_LIST) else {
            return;
        };
        let (sender, offer) = (self.sender.clone(), offer.clone());
        // Only that: the thread must not keep the device from being closed.
        let shared = Arc::downgrade(&self.device.shared);
        let _ = std::thread::Builder::new()
            .name("fubako-look".into())
            .spawn(move || {
                // Not every source answers before the drop.
                let Ok(bytes) = read_all(asked) else {
                    return;
                };
                let files = uri_list::read(&String::from_utf8_lossy(&bytes));
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
                // Meanwhile it may have been dropped, or something else is dragged.
                let still = shared.over.as_ref().is_some_and(|over| over.offer == offer);
                if still && !files.is_empty() {
                    let _ = sender.unbounded_send(Event::Held(files));
                }
            });
    }

    /// Ends the drag this window started, if `source` is its own.
    fn end_drag(&self, source: Option<&WlDataSource>, dropped: bool) -> bool {
        let mut shared = self.device.lock();
        let ended = shared
            .drag
            .take_if(|drag| source.is_none_or(|source| drag.source == *source));
        drop(shared);
        let Some(drag) = ended else {
            return false;
        };
        let action = drag.action.filter(|_| dropped);
        drag.end();
        self.send(Event::Ended(action));
        true
    }

    fn flush(&self) {
        if let Err(error) = self.connection.flush() {
            tracing::debug!(%error, "cannot reach the compositor");
        }
    }
}

/// What was on the clipboard, or what its source is still sending. It keeps nothing of the
/// device, so reading it may take longer than the window is there.
#[derive(Debug)]
pub enum Pasted {
    /// From this window; `None` when that is no files.
    Own(Option<Copied>),
    Sent {
        gnome: Option<File>,
        list: Option<File>,
        cut: Option<File>,
    },
}

impl Pasted {
    /// Blocks until the source has sent all of it.
    pub fn read(self) -> Option<Copied> {
        let (gnome, list, cut) = match self {
            Self::Own(copied) => return copied,
            Self::Sent { gnome, list, cut } => (gnome, list, cut),
        };
        let read = |pipe: Option<File>| {
            read_all(pipe?)
                .inspect_err(|error| tracing::warn!(%error, "cannot read the clipboard"))
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        };
        if let Some(copied) = read(gnome).and_then(|text| Copied::read_gnome(&text)) {
            return Some(copied);
        }
        let files = uri_list::read(&read(list)?);
        let cut = read(cut).is_some_and(|flag| flag.trim() == "1");
        (!files.is_empty()).then_some(Copied { files, cut })
    }
}

/// Asks the source of an `offer` for its data, which it then writes into this pipe.
fn request(connection: &Connection, offer: &WlDataOffer, kind: &str) -> std::io::Result<File> {
    let (read, write) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    offer.receive(kind.to_owned(), write.as_fd());
    connection.flush().map_err(std::io::Error::other)?;
    Ok(File::from(read))
}

/// Everything until the source closes the pipe; a source that stalls or sends too much is cut
/// off with an error.
fn read_all(mut pipe: File) -> std::io::Result<Vec<u8>> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut bytes = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let mut ready = [PollFd::new(&pipe, PollFlags::IN)];
        let wait = Timespec {
            tv_sec: STALL_SECONDS,
            tv_nsec: 0,
        };
        if poll(&mut ready, Some(&wait))? == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the source stopped sending",
            ));
        }
        let read = pipe.read(&mut chunk)?;
        if read == 0 {
            return Ok(bytes);
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.len() > MAX_BYTES {
            return Err(std::io::Error::other("the list of files is too long"));
        }
    }
}

#[allow(clippy::cast_possible_truncation)] // a window is far smaller than f32 can count
fn point(x: f64, y: f64) -> Point {
    Point::new(x as f32, y as f32)
}

fn holds_files(types: &[String]) -> bool {
    types
        .iter()
        .any(|kind| kind == URI_LIST || kind == GNOME_COPIED)
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        let mut shared = state.device.lock();
        match interface.as_str() {
            "wl_data_device_manager" => {
                shared.manager = Some(registry.bind(name, version.min(3), handle, ()));
            }
            "wl_compositor" => {
                shared.compositor = Some(registry.bind(name, version.min(5), handle, ()));
            }
            "wl_shm" => shared.shm = Some(registry.bind(name, 1, handle, ())),
            "xdg_activation_v1" => {
                shared.activation = Some(registry.bind(name, 1, handle, ()));
            }
            interface if hold::is_manager(interface) => shared.can_leave = true,
            "wl_seat" => shared.seats.push(Seat {
                proxy: registry.bind(name, 1, handle, ()),
                device: None,
                pointer: None,
                keyboard: None,
            }),
            _ => return,
        }
        shared.attach();
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        else {
            return;
        };
        let mut shared = state.device.lock();
        let Some(found) = shared.seats.iter_mut().find(|found| found.proxy == *seat) else {
            return;
        };
        if capabilities.contains(Capability::Pointer) && found.pointer.is_none() {
            found.pointer = Some(seat.get_pointer(handle, ()));
        }
        if capabilities.contains(Capability::Keyboard) && found.keyboard.is_none() {
            found.keyboard = Some(seat.get_keyboard(handle, ()));
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The compositor has the pointer during a drag. A button going down means that it never
        // took up the last one, as when that came too late.
        if let wl_pointer::Event::Button {
            state: WEnum::Value(ButtonState::Pressed),
            ..
        } = event
        {
            state.end_drag(None, false);
        }
        let mut shared = state.device.lock();
        match event {
            wl_pointer::Event::Enter { serial, .. } => shared.serial = Some(serial),
            wl_pointer::Event::Leave { .. } => shared.pressed = None,
            wl_pointer::Event::Button {
                serial,
                state: WEnum::Value(button),
                ..
            } => {
                shared.serial = Some(serial);
                shared.pressed = (button == ButtonState::Pressed).then_some(serial);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Enter { serial, .. } | wl_keyboard::Event::Key { serial, .. } =
            event
        {
            state.device.lock().serial = Some(serial);
        }
    }
}

impl Dispatch<WlDataSource, Offered> for State {
    fn event(
        state: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        offered: &Offered,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                hold::send(offered, mime_type, fd);
            }
            wl_data_source::Event::Action {
                dnd_action: WEnum::Value(action),
            } => {
                let mut shared = state.device.lock();
                let drag = shared.drag.as_mut().filter(|drag| drag.source == *source);
                let changed = drag.is_some_and(|drag| drag.settle(Action::settled(action)));
                drop(shared);
                if changed {
                    state.flush();
                }
            }
            wl_data_source::Event::DndFinished => {
                state.end_drag(Some(source), true);
            }
            wl_data_source::Event::Cancelled => {
                if state.end_drag(Some(source), false) {
                    return;
                }
                let mut shared = state.device.lock();
                if shared.own.as_ref().is_some_and(|(own, _)| own == source) {
                    shared.own = None;
                }
                drop(shared);
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            wl_data_device::Event::Enter {
                serial,
                x,
                y,
                id: Some(offer),
                ..
            } => {
                let types = state.offers.get(&offer.id()).map_or(&[][..], Vec::as_slice);
                if offer.version() < 3 || !types.iter().any(|kind| kind == URI_LIST) {
                    offer.accept(serial, None);
                    state.offers.remove(&offer.id());
                    offer.destroy();
                    return;
                }
                let at = point(x, y);
                let mut shared = state.device.lock();
                let held = shared.drag.as_ref();
                let held = held.filter(|drag| types.contains(&drag.mark));
                let held = held.map(|drag| drag.files.clone());
                let old = shared.over.replace(Over {
                    offer: offer.clone(),
                    serial,
                    at,
                    action: None,
                    asked: Asked::Nothing,
                    own: held.is_some(),
                });
                drop(shared);
                if let Some(old) = old {
                    state.offers.remove(&old.offer.id());
                    old.offer.destroy();
                }
                state.send(Event::Over(at));
                match held {
                    Some(files) => state.send(Event::Held(files)),
                    None => state.look(&offer),
                }
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                let at = point(x, y);
                let mut shared = state.device.lock();
                let Some(over) = &mut shared.over else {
                    return;
                };
                over.at = at;
                drop(shared);
                state.send(Event::Over(at));
            }
            wl_data_device::Event::Leave => {
                let over = state.device.lock().over.take();
                if let Some(over) = over {
                    state.offers.remove(&over.offer.id());
                    over.offer.destroy();
                    state.send(Event::Left);
                }
            }
            wl_data_device::Event::Drop => {
                let over = state.device.lock().over.take();
                if let Some(over) = over {
                    state.offers.remove(&over.offer.id());
                    state.take(over);
                }
            }
            wl_data_device::Event::Selection { id } => {
                let types = id
                    .as_ref()
                    .and_then(|offer| state.offers.remove(&offer.id()))
                    .unwrap_or_default();
                let files = holds_files(&types);
                let mut shared = state.device.lock();
                shared.forget_selection();
                shared.selection = id.map(|offer| (offer, types));
                drop(shared);
                state.send(Event::Clipboard { files });
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        state: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } => {
                if let Some(types) = state.offers.get_mut(&offer.id()) {
                    types.push(mime_type);
                }
            }
            wl_data_offer::Event::Action {
                dnd_action: WEnum::Value(action),
            } => {
                let mut shared = state.device.lock();
                if let Some(over) = shared.over.as_mut().filter(|over| over.offer == *offer) {
                    over.action = Action::settled(action);
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WlDataDeviceManager);
delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlBuffer);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipes_are_read_to_the_end() {
        let (read, write) = rustix::pipe::pipe().unwrap();
        let mut write = std::fs::File::from(write);
        std::io::Write::write_all(&mut write, b"file:///tmp/a.png\r\n").unwrap();
        drop(write);
        let bytes = read_all(std::fs::File::from(read)).unwrap();
        assert_eq!(bytes, b"file:///tmp/a.png\r\n");
    }

    #[test]
    fn files_are_offered_as_text_too_and_text_not_as_files() {
        let files = vec![Location::local("/tmp/a b")];
        let kinds = |own: &Own| {
            let offered = own.offered();
            offered
                .iter()
                .map(|(kind, _)| kind.clone())
                .collect::<Vec<_>>()
        };
        let cut = Own::Files(Copied { files, cut: true });
        assert!(holds_files(&kinds(&cut)) && kinds(&cut).iter().any(|kind| kind == KDE_CUT));
        let path = ("UTF8_STRING".to_owned(), "/tmp/a b".to_owned());
        assert!(cut.offered().contains(&path));

        let text = Own::Text("/tmp/a b".to_owned());
        assert!(!holds_files(&kinds(&text)));
        assert!(text.offered().contains(&path));
    }

    #[test]
    fn a_move_wins_only_when_the_compositor_settled_on_it() {
        assert_eq!(Action::settled(DndAction::Move), Some(Action::Move));
        assert_eq!(Action::settled(DndAction::Copy), Some(Action::Copy));
        assert_eq!(Action::settled(DndAction::empty()), None);
    }

    #[test]
    fn only_lists_of_files_count_as_files() {
        assert!(holds_files(&["text/plain".into(), URI_LIST.into()]));
        assert!(holds_files(&[GNOME_COPIED.into()]));
        assert!(!holds_files(&["text/plain".into()]));
    }

    #[test]
    fn text_is_read_as_unicode_if_it_can_be() {
        let types = ["STRING", "text/plain", "text/plain;charset=utf-8"].map(str::to_owned);
        assert_eq!(text_type(&types), Some("text/plain;charset=utf-8"));
        assert_eq!(text_type(&types[..1]), Some("STRING"));
        assert_eq!(text_type(&["image/png".to_owned()]), None);
    }
}
