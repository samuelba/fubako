//! What was copied, on the clipboard for longer than the window is open.
//!
//! On Wayland the program that copied something hands it over each time it is pasted, so it is
//! gone once that program ends. As a window closes, it leaves what it copied to a process of its
//! own, which has no window and ends once something else is copied.
//!
//! Without a window, that takes the compositor's data control, which COSMIC and KDE have. GNOME
//! has not: it keeps copied text by itself, but no files.

use std::fs::File;
use std::io::{Read, Seek as _, Write as _};
use std::os::fd::OwnedFd;
use std::process::Command;
use std::sync::Arc;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{
    Connection, Dispatch, Proxy as _, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
    self, ExtDataControlDeviceV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::ExtDataControlOfferV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::{
    self, ExtDataControlSourceV1,
};

use super::launch;

/// The argument that makes a Fubako hold what its input says.
const HOLD: &str = "--hold-clipboard";

/// What is copied, by the types it is offered as.
pub type Offered = Arc<Vec<(String, String)>>;

/// Whether a compositor with this global lets a program without a window copy.
pub fn is_manager(interface: &str) -> bool {
    interface == ExtDataControlManagerV1::interface().name
}

/// Leaves what is `offered` to a process that outlives this one.
pub fn leave(offered: &Offered) -> std::io::Result<()> {
    let mut command = Command::new(launch::exe()?);
    // In the folder Fubako was started in, it would keep a drive from being unmounted.
    command.arg(HOLD).current_dir("/");
    launch::spawn_reading(command, input(offered)?)
}

/// `offered` in a file of its own, as this process may end before a pipe is read.
fn input(offered: &Offered) -> std::io::Result<File> {
    let words = ron::to_string(offered.as_ref()).map_err(std::io::Error::other)?;
    let memory = rustix::fs::memfd_create("fubako-copied", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = File::from(memory);
    file.write_all(words.as_bytes())?;
    file.rewind()?;
    Ok(file)
}

fn read(mut input: impl Read) -> anyhow::Result<Offered> {
    let mut words = String::new();
    input.read_to_string(&mut words)?;
    Ok(Arc::new(ron::from_str(&words)?))
}

/// Writes what is asked for, on a thread of its own: a reader as slow as it likes must not hold
/// up the queue.
pub fn send(offered: &Offered, kind: String, pipe: OwnedFd) {
    let offered = Arc::clone(offered);
    let spawned = std::thread::Builder::new()
        .name("fubako-copy".into())
        .spawn(move || {
            let Some((_, text)) = offered.iter().find(|(offered, _)| *offered == kind) else {
                return;
            };
            if let Err(error) = File::from(pipe).write_all(text.as_bytes()) {
                tracing::debug!(%error, "cannot hand over what was copied");
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "cannot hand over what was copied");
    }
}

/// Puts what the input says on the clipboard, until something else is copied.
pub fn run() -> anyhow::Result<()> {
    let offered = read(std::io::stdin())?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Holder>(&connection)?;
    let handle = queue.handle();
    let manager: ExtDataControlManagerV1 = globals.bind(&handle, 1..=1, ())?;
    let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
    let source = manager.create_data_source(&handle, Arc::clone(&offered));
    for (kind, _) in offered.iter() {
        source.offer(kind.clone());
    }
    let device = manager.get_data_device(&seat, &handle, ());
    device.set_selection(Some(&source));
    let mut holder = Holder { holds: true };
    while holder.holds {
        queue.blocking_dispatch(&mut holder)?;
    }
    Ok(())
}

struct Holder {
    holds: bool,
}

impl Dispatch<ExtDataControlSourceV1, Offered> for Holder {
    fn event(
        holder: &mut Self,
        _: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        offered: &Offered,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                send(offered, mime_type, fd);
            }
            ext_data_control_source_v1::Event::Cancelled => holder.holds = false,
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for Holder {
    fn event(
        holder: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_data_control_device_v1::Event;
        match event {
            // One comes with every text selected anywhere, for as long as this runs.
            Event::Selection { id: Some(offer) } | Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            Event::Finished => holder.holds = false,
            _ => {}
        }
    }

    event_created_child!(Holder, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<WlRegistry, GlobalListContents> for Holder {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Holder: ignore WlSeat);
delegate_noop!(Holder: ignore ExtDataControlManagerV1);
delegate_noop!(Holder: ignore ExtDataControlOfferV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_is_read_back() {
        let list = "copy\nfile:///tmp/%22a%22\r\n".to_owned();
        let offered: Offered = Arc::new(vec![
            ("text/uri-list".to_owned(), list),
            ("text/plain".to_owned(), "/tmp/\"ü\"\\".to_owned()),
        ]);
        assert_eq!(read(input(&offered).unwrap()).unwrap(), offered);
        assert!(read(&b"nonsense"[..]).is_err());
    }

    #[test]
    fn only_what_is_asked_for_is_sent() {
        let offered: Offered = Arc::new(vec![("text/plain".to_owned(), "a".to_owned())]);
        let sent = |kind: &str| {
            let (read, write) = rustix::pipe::pipe().unwrap();
            send(&offered, kind.to_owned(), write);
            std::io::read_to_string(File::from(read)).unwrap()
        };
        assert_eq!(sent("text/plain"), "a");
        assert_eq!(sent("image/png"), "");
    }
}
