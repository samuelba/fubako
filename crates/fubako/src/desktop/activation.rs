//! Bringing the window to the front with an XDG activation token.
//!
//! On Wayland a launcher hands the app it starts a token in `XDG_ACTIVATION_TOKEN` and shows a
//! busy cursor until a window is activated with it. iced has no way to use one, so Fubako joins
//! the window's own Wayland connection and asks the compositor itself. Another Fubako passes its
//! token on over D-Bus.

use std::sync::{Mutex, PoisonError};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

use super::wayland;

/// The variable a launcher puts the token in.
const ENV: &str = "XDG_ACTIVATION_TOKEN";

/// The token this Fubako was started with, if any.
pub fn from_env() -> Option<String> {
    std::env::var(ENV).ok().filter(|token| !token.is_empty())
}

/// Asks the compositor to bring `window` to the front with `token`. False when it cannot be
/// asked: not on Wayland, or without the activation protocol.
pub fn activate(window: &dyn iced::window::Window, token: &str) -> bool {
    request(window, token)
        .inspect_err(|error| tracing::debug!(%error, "cannot activate the window with a token"))
        .is_ok()
}

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore XdgActivationV1);

/// The compositor's activation protocol, bound on a joined display.
struct Joined {
    display: usize,
    connection: Connection,
    activation: XdgActivationV1,
    _queue: EventQueue<State>,
}

impl Joined {
    fn new(display: usize) -> Result<Self, String> {
        let connection = wayland::join(display);
        let (globals, queue) =
            registry_queue_init::<State>(&connection).map_err(|error| error.to_string())?;
        let activation = globals
            .bind(&queue.handle(), 1..=1, ())
            .map_err(|error| error.to_string())?;
        Ok(Self {
            display,
            connection,
            activation,
            _queue: queue,
        })
    }
}

/// Joined once, on the first activation, and kept for the next.
static JOINED: Mutex<Option<Joined>> = Mutex::new(None);

fn request(window: &dyn iced::window::Window, token: &str) -> Result<(), String> {
    let display = wayland::display(window).ok_or("not on Wayland")?;
    let mut kept = JOINED.lock().unwrap_or_else(PoisonError::into_inner);
    let joined = match kept.take() {
        Some(joined) if joined.display == display => joined,
        _ => Joined::new(display)?,
    };
    let surface = wayland::surface(window, &joined.connection)?;
    joined.activation.activate(token.to_owned(), &surface);
    joined
        .connection
        .flush()
        .map_err(|error| error.to_string())?;
    *kept = Some(joined);
    Ok(())
}
