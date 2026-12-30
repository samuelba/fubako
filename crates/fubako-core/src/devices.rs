//! Drives, phones and servers that are connected or can be.

use std::sync::mpsc;

use futures::channel::mpsc as stream;
use gio::prelude::*;

use crate::mount::{Ask, with_operation};
use crate::watch::on_loop;
use crate::{Error, Location, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Disk,
    Usb,
    Disc,
    Phone,
    Camera,
    Server,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Stays the same as long as it is there.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Where its files are, if it is mounted.
    pub folder: Option<Location>,
    /// The top of what is mounted, which can be above that.
    pub root: Option<Location>,
    /// It can be unmounted or ejected.
    pub removable: bool,
}

/// Something GIO knows. It only knows it on the thread of its main loop.
enum Found {
    Volume(gio::Volume),
    Mount(gio::Mount),
}

impl Found {
    /// All there are, those that are part of the computer first.
    fn all(monitor: &gio::VolumeMonitor) -> Vec<Self> {
        let volumes = monitor.volumes().into_iter();
        let volumes = volumes.filter(|volume| volume.can_mount() || volume.get_mount().is_some());
        let mounts = monitor.mounts().into_iter();
        // Those of volumes are there already, and shadowed ones are other views of one.
        let mounts = mounts.filter(|mount| mount.volume().is_none() && !mount.is_shadowed());
        let mounts = mounts.filter(|mount| !mount.root().has_uri_scheme("admin"));
        volumes
            .map(Self::Volume)
            .chain(mounts.map(Self::Mount))
            .collect()
    }

    fn find(monitor: &gio::VolumeMonitor, id: &str) -> Option<Self> {
        Self::all(monitor)
            .into_iter()
            .find(|found| found.id() == id)
    }

    fn id(&self) -> String {
        match self {
            Self::Volume(volume) => {
                // The next stick gets the same device file, so that alone is not enough.
                let mut known: Vec<_> = ["unix-device", "uuid"]
                    .into_iter()
                    .filter_map(|kind| volume.identifier(kind))
                    .collect();
                if known.is_empty() {
                    let root = volume.activation_root().map(|root| root.uri());
                    known.push(root.unwrap_or_else(|| volume.name()));
                }
                format!("volume:{}", known.join(" "))
            }
            Self::Mount(mount) => format!("mount:{}", mount.root().uri()),
        }
    }

    fn mount(&self) -> Option<gio::Mount> {
        match self {
            Self::Volume(volume) => volume.get_mount(),
            Self::Mount(mount) => Some(mount.clone()),
        }
    }

    fn describe(&self) -> Device {
        let mount = self.mount();
        let (name, icon) = match self {
            Self::Volume(volume) => (volume.name(), volume.icon()),
            Self::Mount(mount) => (mount.name(), mount.icon()),
        };
        let folder = mount.as_ref().map(folder);
        let names = icon.downcast::<gio::ThemedIcon>();
        let names = names.map(|icon| icon.names()).unwrap_or_default();
        Device {
            id: self.id(),
            name: name.into(),
            kind: kind(names.iter().map(glib::GString::as_str), folder.as_ref()),
            folder,
            root: mount.as_ref().map(|it| Location::of_file(&it.root())),
            removable: mount.is_some_and(|mount| mount.can_unmount() || mount.can_eject()),
        }
    }
}

fn described(monitor: &gio::VolumeMonitor) -> Vec<Device> {
    Found::all(monitor).iter().map(Found::describe).collect()
}

fn folder(mount: &gio::Mount) -> Location {
    Location::of_file(&mount.default_location())
}

/// What it is by the names of its icon.
fn kind<'a>(icons: impl Iterator<Item = &'a str>, folder: Option<&Location>) -> Kind {
    let known = icons.filter_map(|name| {
        let has = |part: &str| name.contains(part);
        match () {
            () if has("optical") => Some(Kind::Disc),
            () if has("phone") || has("multimedia-player") || has("tablet") => Some(Kind::Phone),
            () if has("camera") => Some(Kind::Camera),
            () if has("remote") || has("network") || has("server") => Some(Kind::Server),
            () if has("usb") || has("removable") || has("flash") => Some(Kind::Usb),
            () => None,
        }
    });
    let remote = folder.is_some_and(|folder| !folder.is_local());
    let otherwise = if remote { Kind::Server } else { Kind::Disk };
    known.into_iter().next().unwrap_or(otherwise)
}

/// The devices now and after every change. It is meant to be asked for once.
pub fn watch() -> stream::UnboundedReceiver<Vec<Device>> {
    let (sender, receiver) = stream::unbounded();
    on_loop(move || {
        let monitor = gio::VolumeMonitor::get();
        let tell = move |monitor: &gio::VolumeMonitor| {
            let _ = sender.unbounded_send(described(monitor));
        };
        tell(&monitor);
        let told = tell.clone();
        monitor.connect_volume_added(move |monitor, _| told(monitor));
        let told = tell.clone();
        monitor.connect_volume_removed(move |monitor, _| told(monitor));
        let told = tell.clone();
        monitor.connect_volume_changed(move |monitor, _| told(monitor));
        let told = tell.clone();
        monitor.connect_mount_added(move |monitor, _| told(monitor));
        let told = tell.clone();
        monitor.connect_mount_removed(move |monitor, _| told(monitor));
        monitor.connect_mount_changed(move |monitor, _| tell(monitor));
        // It would stop telling once nothing holds it.
        std::mem::forget(monitor);
    });
    receiver
}

/// Mounts the device with this id, and tells where its files are. Blocks until that is done.
pub fn open(id: &str, cancellable: &gio::Cancellable, ask: Ask<'_>) -> Result<Location> {
    let id = id.to_owned();
    with_operation(cancellable, ask, move |operation, cancellable, done| {
        let monitor = gio::VolumeMonitor::get();
        let volume = match Found::find(&monitor, &id) {
            Some(Found::Volume(volume)) => volume,
            Some(Found::Mount(mount)) => return done(Ok(folder(&mount))),
            None => return done(Err(gone())),
        };
        if let Some(mount) = volume.get_mount() {
            return done(Ok(folder(&mount)));
        }
        let mounted = volume.clone();
        let done = move |result: std::result::Result<(), glib::Error>| {
            let mount = result.and_then(|()| mounted.get_mount().ok_or_else(gone));
            done(mount.map(|mount| folder(&mount)));
        };
        let flags = gio::MountMountFlags::NONE;
        volume.mount(flags, Some(operation), Some(cancellable), done);
    })
}

/// Unmounts the device with this id, and ejects it if it can be. Blocks until all that was to be
/// written to it is.
pub fn remove(id: &str, cancellable: &gio::Cancellable, ask: Ask<'_>) -> Result<()> {
    let id = id.to_owned();
    let removed = with_operation(cancellable, ask, move |operation, cancellable, done| {
        let monitor = gio::VolumeMonitor::get();
        let Some(mount) = Found::find(&monitor, &id).and_then(|found| found.mount()) else {
            return done(Err(gone()));
        };
        let flags = gio::MountUnmountFlags::NONE;
        if mount.can_eject() {
            mount.eject_with_operation(flags, Some(operation), Some(cancellable), done);
        } else {
            mount.unmount_with_operation(flags, Some(operation), Some(cancellable), done);
        }
    });
    match removed {
        // Whoever was asked about the programs that use it did not answer.
        Err(Error::Denied) => Err(Error::Busy),
        removed => removed,
    }
}

fn gone() -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::NotFound, "It is not there any more")
}

/// The devices as they are now. Blocks.
pub fn list() -> Vec<Device> {
    let (sender, receiver) = mpsc::channel();
    on_loop(move || {
        let monitor = gio::VolumeMonitor::get();
        let _ = sender.send(described(&monitor));
    });
    receiver.recv().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_told_apart_by_their_icons() {
        let of = |icons: &[&str], folder: Option<&str>| {
            let folder = folder.and_then(Location::from_uri);
            kind(icons.iter().copied(), folder.as_ref())
        };
        let usb = ["drive-harddisk-usb", "drive-harddisk", "drive"];
        assert_eq!(of(&usb, None), Kind::Usb);
        assert_eq!(of(&["media-optical-dvd", "media"], None), Kind::Disc);
        assert_eq!(of(&["drive-harddisk"], Some("file:///mnt")), Kind::Disk);
        assert_eq!(of(&["folder-remote"], None), Kind::Server);
        assert_eq!(of(&["phone"], Some("mtp://x/")), Kind::Phone);
        assert_eq!(of(&["folder"], Some("smb://nas/x")), Kind::Server);
    }

    #[test]
    fn what_is_not_there_cannot_be_opened_or_removed() {
        let cancellable = gio::Cancellable::new();
        let mut ask = |_| unreachable!("there is nothing to ask");
        let opened = open("volume:none", &cancellable, &mut ask);
        assert_eq!(opened, Err(Error::NotFound));
        let removed = remove("volume:none", &cancellable, &mut ask);
        assert_eq!(removed, Err(Error::NotFound));
    }
}
