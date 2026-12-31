//! Putting a dialog above the window of another program.
//!
//! The window that asks gets a handle for itself from the compositor, and the dialog names its
//! parent by it (`xdg-foreign`). Like activation, iced knows nothing of this.

use std::sync::{Mutex, PoisonError};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exported_v2::{self, ZxdgExportedV2};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exporter_v2::ZxdgExporterV2;
use wayland_protocols::xdg::foreign::zv2::client::zxdg_imported_v2::{self, ZxdgImportedV2};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2;

use super::wayland;

/// What a portal puts before the handle of a Wayland window.
const WAYLAND: &str = "wayland:";

#[derive(Default)]
struct State {
    handle: Option<String>,
}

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

impl Dispatch<ZxdgExportedV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            state.handle = Some(handle);
        }
    }
}

impl Dispatch<ZxdgImportedV2, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZxdgImportedV2,
        event: zxdg_imported_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_imported_v2::Event::Destroyed = event {
            tracing::debug!("the window that asks is not there");
        }
    }
}

delegate_noop!(State: ignore ZxdgExporterV2);
delegate_noop!(State: ignore ZxdgImporterV2);

/// What a window is to another lasts only as long as these.
enum Kept {
    Exported(ZxdgExportedV2),
    Imported(ZxdgImportedV2),
}

struct Joined {
    display: usize,
    kept: Kept,
    handle: Option<String>,
    connection: Connection,
    _queue: EventQueue<State>,
}

static EXPORTED: Mutex<Option<Joined>> = Mutex::new(None);
static IMPORTED: Mutex<Option<Joined>> = Mutex::new(None);

/// Names `window` for a dialog of another process. `None` when the compositor cannot do that.
pub fn export(window: &dyn iced::window::Window) -> Option<String> {
    let mut kept = EXPORTED.lock().unwrap_or_else(PoisonError::into_inner);
    let display = wayland::display(window)?;
    if let Some(joined) = kept.as_ref().filter(|it| it.display == display) {
        return joined.handle.clone();
    }
    let joined = export_on(window, display)
        .inspect_err(|error| tracing::debug!(%error, "the window has no name for others"))
        .ok()?;
    let handle = joined.handle.clone();
    *kept = Some(joined);
    handle
}

fn export_on(window: &dyn iced::window::Window, display: usize) -> Result<Joined, String> {
    let connection = wayland::join(display);
    let (globals, mut queue) =
        registry_queue_init::<State>(&connection).map_err(|error| error.to_string())?;
    let exporter: ZxdgExporterV2 = globals
        .bind(&queue.handle(), 1..=1, ())
        .map_err(|error| error.to_string())?;
    let surface = wayland::surface(window, &connection)?;
    let exported = exporter.export_toplevel(&surface, &queue.handle(), ());
    let mut state = State::default();
    queue
        .roundtrip(&mut state)
        .map_err(|error| error.to_string())?;
    let handle = state.handle.ok_or("the compositor gave no handle")?;
    Ok(Joined {
        display,
        kept: Kept::Exported(exported),
        handle: Some(format!("{WAYLAND}{handle}")),
        connection,
        _queue: queue,
    })
}

/// Puts `window` above the one that `parent` names, as a portal is told it.
pub fn set_parent(window: &dyn iced::window::Window, parent: &str) {
    let Some(handle) = parent.strip_prefix(WAYLAND).filter(|it| !it.is_empty()) else {
        return;
    };
    match import_on(window, handle) {
        Ok(joined) => {
            *IMPORTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(joined);
        }
        Err(error) => tracing::debug!(%error, "the window has no parent"),
    }
}

fn import_on(window: &dyn iced::window::Window, handle: &str) -> Result<Joined, String> {
    let display = wayland::display(window).ok_or("not on Wayland")?;
    let connection = wayland::join(display);
    let (globals, queue) =
        registry_queue_init::<State>(&connection).map_err(|error| error.to_string())?;
    let importer: ZxdgImporterV2 = globals
        .bind(&queue.handle(), 1..=1, ())
        .map_err(|error| error.to_string())?;
    let surface = wayland::surface(window, &connection)?;
    let imported = importer.import_toplevel(handle.to_owned(), &queue.handle(), ());
    imported.set_parent_of(&surface);
    connection.flush().map_err(|error| error.to_string())?;
    Ok(Joined {
        display,
        kept: Kept::Imported(imported),
        handle: None,
        connection,
        _queue: queue,
    })
}

/// Lets go of other windows while the connection is still there.
pub fn leave() {
    for kept in [&EXPORTED, &IMPORTED] {
        let Some(joined) = kept.lock().unwrap_or_else(PoisonError::into_inner).take() else {
            continue;
        };
        match joined.kept {
            Kept::Exported(exported) => exported.destroy(),
            Kept::Imported(imported) => imported.destroy(),
        }
        let _ = joined.connection.flush();
    }
}
