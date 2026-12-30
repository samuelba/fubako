//! Connecting what has to be mounted before its files can be read.

use std::sync::mpsc;

use gio::prelude::*;

use crate::watch::on_loop;
use crate::{Error, Location, Result};

/// Whether this system can open addresses like `scheme://`.
pub fn supports(scheme: &str) -> bool {
    let schemes = gio::Vfs::default().supported_uri_schemes();
    schemes.iter().any(|known| known == scheme)
}

/// `location` with the rights of root. `None` if it is not on this computer.
pub fn as_root(location: &Location) -> Option<Location> {
    let uri = location.path().map(|_| location.uri())?;
    Location::from_uri(&uri.replacen("file://", "admin://", 1))
}

/// Where a `location` opened with [`as_root`] is for the user. `None` for all others.
pub fn as_user(location: &Location) -> Option<Location> {
    let path = location.uri();
    Location::from_uri(&format!("file://{}", path.strip_prefix("admin://")?))
}

/// Mounts what `location` is on. For `admin://` the desktop asks for the password meanwhile.
/// Blocks until that is done.
pub fn mount(location: &Location, cancellable: &gio::Cancellable) -> Result<()> {
    let (sender, receiver) = mpsc::channel();
    let (location, cancellable) = (location.clone(), cancellable.clone());
    on_loop(move || {
        location.file().mount_enclosing_volume(
            gio::MountMountFlags::NONE,
            gio::MountOperation::NONE,
            Some(&cancellable),
            move |done| {
                let _ = sender.send(done);
            },
        );
    });
    let done = receiver
        .recv()
        .map_err(|_| Error::Other("It could not be connected".to_owned()))?;
    match done {
        Err(error) if error.matches(gio::IOErrorEnum::AlreadyMounted) => Ok(()),
        // The user closed the password dialog, and was told so by it.
        Err(error) if error.matches(gio::IOErrorEnum::FailedHandled) => Err(Error::Denied),
        done => Ok(done?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_folders_have_an_address_for_root() {
        let root = as_root(&Location::local("/etc/a b")).unwrap();
        assert_eq!(root.uri(), "admin:///etc/a%20b");
        assert_eq!(as_root(&Location::local("/")).unwrap().uri(), "admin:///");
        assert_eq!(as_root(&root), None);
        assert_eq!(as_user(&root), Some(Location::local("/etc/a b")));
        assert_eq!(as_user(&Location::local("/etc")), None);
    }

    #[test]
    fn what_cannot_be_mounted_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let there = Location::local(folder.path().join("missing"));
        assert!(mount(&there, &gio::Cancellable::new()).is_err());
        assert!(supports("file"));
        assert!(!supports("no-such-scheme"));
    }
}
