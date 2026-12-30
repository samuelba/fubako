//! What is different when files are changed with the rights of root.
//!
//! GVfs does that by path. Whoever may change a folder on the way can put a link in its place
//! while an operation runs, and lead it elsewhere. So it stays out of folders of other users.

use gio::prelude::*;

use crate::{Entry, Error, Location, Result};

const NOFOLLOW: gio::FileQueryInfoFlags = gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS;
const STICKY: u32 = 0o1000;
/// What a file from elsewhere may keep: nobody else gets to write to what root owns, and it does
/// not run with the rights of root.
const KEPT: u32 = 0o775;

pub(super) fn is_root(location: &Location) -> bool {
    location.scheme() == "admin"
}

/// An error if someone else could swap `folder` or a folder it is in. Only for those of root.
pub(super) fn guard(folder: &Location, cancellable: &gio::Cancellable) -> Result<()> {
    if !is_root(folder) {
        return Ok(());
    }
    let mut way = folder.ancestry();
    way.reverse();
    way.iter().try_for_each(|it| check(it, cancellable))
}

/// The same for what is directly in `folder`.
pub(super) fn guard_inside(folder: &Location, cancellable: &gio::Cancellable) -> Result<()> {
    if !is_root(folder) {
        return Ok(());
    }
    check(folder, cancellable)
}

fn check(folder: &Location, cancellable: &gio::Cancellable) -> Result<()> {
    const ATTRIBUTES: &str = "standard::type,unix::uid,unix::mode";
    let query = |flags| {
        let info = folder
            .file()
            .query_info(ATTRIBUTES, flags, Some(cancellable));
        info.map_err(Error::from)
    };
    let user = rustix::process::getuid().as_raw();
    let safe = |info: &gio::FileInfo| {
        // A link has no permissions of its own.
        let mode = if info.file_type() == gio::FileType::SymbolicLink {
            0
        } else {
            info.attribute_uint32("unix::mode")
        };
        info.has_attribute("unix::uid") && is_safe(info.attribute_uint32("unix::uid"), mode, user)
    };
    let info = query(NOFOLLOW)?;
    let is_link = info.file_type() == gio::FileType::SymbolicLink;
    if safe(&info) && (!is_link || safe(&query(gio::FileQueryInfoFlags::NONE)?)) {
        return Ok(());
    }
    Err(Error::Other(format!(
        "Others may change “{}”, and could lead this to other files while it runs as root",
        folder.label()
    )))
}

fn is_safe(owner: u32, mode: u32, user: u32) -> bool {
    (owner == 0 || owner == user) && (mode & 0o002 == 0 || mode & STICKY != 0)
}

/// Copies a file that is not root's to a place that is. It belongs to root, or to whom the file
/// it `replaces` belongs to.
pub(super) fn bring(
    entry: &Entry,
    place: &Location,
    replaces: Option<&Location>,
    cancellable: &gio::Cancellable,
    tell: &mut dyn FnMut(i64, i64),
) -> Result<()> {
    let file = place.file();
    let mut flags =
        gio::FileCopyFlags::NOFOLLOW_SYMLINKS | gio::FileCopyFlags::TARGET_DEFAULT_PERMS;
    if entry.link.is_none() {
        // Nobody reads it before it has the permissions it is to have.
        file.create(gio::FileCreateFlags::PRIVATE, Some(cancellable))?
            .close(Some(cancellable))?;
        flags |= gio::FileCopyFlags::OVERWRITE;
    }
    let source = entry.location.file();
    source.copy(&file, flags, Some(cancellable), Some(tell))?;
    if entry.link.is_some() {
        return Ok(());
    }
    let before = replaces.and_then(|file| Before::of(file, cancellable));
    match before {
        Some(before) => before.give(place, cancellable),
        None => set(place, "unix::mode", kept(entry), cancellable),
    }
}

/// Gives a folder copied to a place of root the permissions it may keep.
pub(super) fn settle(
    entry: &Entry,
    place: &Location,
    cancellable: &gio::Cancellable,
) -> Result<()> {
    set(place, "unix::mode", kept(entry), cancellable)
}

fn kept(entry: &Entry) -> u32 {
    let usual = if entry.is_folder() { 0o755 } else { 0o644 };
    entry.mode.unwrap_or(usual) & KEPT
}

pub(super) fn set(
    file: &Location,
    attribute: &str,
    value: u32,
    cancellable: &gio::Cancellable,
) -> Result<()> {
    let file = file.file();
    Ok(file.set_attribute_uint32(attribute, value, NOFOLLOW, Some(cancellable))?)
}

/// Whose a file is and who may use it.
struct Before {
    owner: u32,
    group: u32,
    mode: u32,
}

impl Before {
    fn of(file: &Location, cancellable: &gio::Cancellable) -> Option<Self> {
        const ATTRIBUTES: &str = "standard::type,unix::uid,unix::gid,unix::mode";
        let info = file
            .file()
            .query_info(ATTRIBUTES, NOFOLLOW, Some(cancellable));
        let info = info.ok()?;
        (info.file_type() == gio::FileType::Regular).then(|| Self {
            owner: info.attribute_uint32("unix::uid"),
            group: info.attribute_uint32("unix::gid"),
            mode: info.attribute_uint32("unix::mode") & 0o777,
        })
    }

    fn give(&self, file: &Location, cancellable: &gio::Cancellable) -> Result<()> {
        set(file, "unix::gid", self.group, cancellable)?;
        set(file, "unix::uid", self.owner, cancellable)?;
        set(file, "unix::mode", self.mode, cancellable)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::Path;

    use super::*;
    use crate::list;

    fn mode(path: &Path) -> u32 {
        path.symlink_metadata().unwrap().permissions().mode() & 0o7777
    }

    fn write(path: &Path, text: &str, mode: u32) -> Location {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        Location::local(path)
    }

    fn put(source: &Location, place: &Location, replaces: Option<&Location>) -> Result<()> {
        let cancellable = gio::Cancellable::new();
        let entry = list::entry(source, &cancellable)?;
        bring(&entry, place, replaces, &cancellable, &mut |_, _| {})
    }

    #[test]
    fn folders_of_others_are_not_safe() {
        assert!(is_safe(0, 0o755, 1000) && is_safe(1000, 0o775, 1000));
        assert!(!is_safe(33, 0o755, 1000), "it belongs to someone else");
        assert!(!is_safe(0, 0o777, 1000), "everyone may change it");
        assert!(is_safe(0, 0o1777, 1000), "like /tmp");
    }

    #[test]
    fn the_way_is_checked_link_by_link() {
        let folder = tempfile::tempdir().unwrap();
        let (open, inside) = (
            folder.path().join("open"),
            folder.path().join("open/inside"),
        );
        fs::create_dir_all(&inside).unwrap();
        symlink(&open, folder.path().join("link")).unwrap();
        let cancellable = gio::Cancellable::new();
        let checked = |path: &Path| check(&Location::local(path), &cancellable);
        assert_eq!(checked(&folder.path().join("link")), Ok(()));
        fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(checked(&open).is_err());
        assert!(checked(&folder.path().join("link")).is_err());
        assert_eq!(checked(&inside), Ok(()));
        // Without the rights of root there is nothing to guard.
        assert_eq!(guard(&Location::local(&open), &cancellable), Ok(()));
    }

    #[test]
    fn what_comes_from_elsewhere_brings_no_rights_along() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let source = write(&at("tool"), "new", 0o6777);
        put(&source, &Location::local(at("a")), None).unwrap();
        assert_eq!(fs::read(at("a")).unwrap(), b"new");
        assert_eq!(mode(&at("a")), 0o775);

        let secret = write(&at("secret"), "secret", 0o600);
        put(&secret, &Location::local(at("b")), None).unwrap();
        assert_eq!(mode(&at("b")), 0o600);
        let again = put(&secret, &Location::local(at("a")), None);
        assert_eq!(again, Err(Error::Exists));
        assert_eq!(fs::read(at("a")).unwrap(), b"new");

        symlink("tool", at("link")).unwrap();
        put(
            &Location::local(at("link")),
            &Location::local(at("c")),
            None,
        )
        .unwrap();
        assert_eq!(fs::read_link(at("c")).unwrap(), Path::new("tool"));
    }

    #[test]
    fn a_replaced_file_passes_on_its_permissions() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let source = write(&at("new"), "new", 0o666);
        let old = write(&at("old"), "old", 0o640);
        put(&source, &Location::local(at("part")), Some(&old)).unwrap();
        assert_eq!(mode(&at("part")), 0o640);
        assert_eq!(fs::read(at("old")).unwrap(), b"old");
    }
}
