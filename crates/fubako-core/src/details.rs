//! What there is to know about files beyond what a folder shows, and their permissions.

use std::fmt::Write as _;
use std::fs::Permissions;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::PermissionsExt as _;

use gio::prelude::*;
use rustix::fs::{AtFlags, Mode, OFlags, StatxFlags};

use crate::{Error, Location, Result, list};

/// What a file's properties tell beside its [`Entry`](crate::Entry).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    pub owner: Option<String>,
    pub group: Option<String>,
    /// The Unix permission bits.
    pub mode: Option<u32>,
    /// Seconds since 1970, as the others.
    pub created: Option<i64>,
    pub accessed: Option<i64>,
    /// Whether the user may change the permissions.
    pub may_change: bool,
    pub identity: Identity,
}

/// Tells a file from another that takes its place. Servers may not know it.
pub type Identity = Option<Known>;

/// The number of a file on its disk goes to the next new one once it is deleted, so that alone
/// does not tell them apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Known {
    pub disk: u32,
    pub number: u64,
    /// The bits of the mode that tell a file from a folder or a link.
    pub kind: u32,
    /// Seconds since 1970, where the disk keeps it.
    pub created: Option<i64>,
}

const KIND: u32 = 0o170_000;

const ATTRIBUTES: &str = "owner::user,owner::group,unix::mode,unix::uid,unix::device,unix::inode,\
                          time::created,time::access";

/// Looks at `file` itself, not where it leads.
pub fn details(file: &Location) -> Result<Details> {
    let flags = gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS;
    let info = file
        .file()
        .query_info(ATTRIBUTES, flags, gio::Cancellable::NONE)?;
    let text = |name| info.attribute_string(name).map(Into::into);
    let time = |name| {
        let seconds = info
            .has_attribute(name)
            .then(|| info.attribute_uint64(name));
        seconds.and_then(|seconds| i64::try_from(seconds).ok())
    };
    let whole_mode = info.attribute_uint32("unix::mode");
    let mode = info
        .has_attribute("unix::mode")
        .then_some(whole_mode & 0o7777);
    let created = time("time::created").filter(|seconds| *seconds > 0);
    let uid = info.attribute_uint32("unix::uid");
    let number = info
        .has_attribute("unix::inode")
        .then(|| info.attribute_uint64("unix::inode"));
    let identity = number.map(|number| Known {
        disk: info.attribute_uint32("unix::device"),
        number,
        kind: whole_mode & KIND,
        created,
    });
    let user = rustix::process::geteuid();
    let owned = file.is_local() && (user.is_root() || user.as_raw() == uid);
    Ok(Details {
        owner: text("owner::user"),
        group: text("owner::group"),
        mode,
        created,
        accessed: time("time::access").filter(|seconds| *seconds > 0),
        may_change: mode.is_some() && (owned || file.scheme() == "admin"),
        identity,
    })
}

/// Sets the permission bits in `mask` to those of `mode`, and leaves the others. An error if
/// `file` is not the one of this `identity` any more.
pub fn change_mode(file: &Location, identity: Identity, mode: u32, mask: u32) -> Result<()> {
    let changed = |now: u32| (now & 0o7777 & !mask) | (mode & mask);
    if let Location::Local(path) = file {
        // From here on it is this file, whatever comes to its place.
        let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let opened = rustix::fs::open(path, flags, Mode::empty()).map_err(io)?;
        let wanted = StatxFlags::BASIC_STATS | StatxFlags::BTIME;
        let status = rustix::fs::statx(&opened, "", AtFlags::EMPTY_PATH, wanted).map_err(io)?;
        let has_created = status.stx_mask & StatxFlags::BTIME.bits() != 0;
        let status_mode = u32::from(status.stx_mode);
        let disk = rustix::fs::makedev(status.stx_dev_major, status.stx_dev_minor);
        let found = Known {
            // GIO tells only this much of it.
            #[allow(clippy::cast_possible_truncation)]
            disk: disk as u32,
            number: status.stx_ino,
            kind: status_mode & KIND,
            created: Some(status.stx_btime.tv_sec).filter(|it| has_created && *it > 0),
        };
        if identity != Some(found) {
            return Err(replaced());
        }
        let through = format!("/proc/self/fd/{}", opened.as_raw_fd());
        let mode = Permissions::from_mode(changed(status_mode));
        return Ok(std::fs::set_permissions(through, mode)?);
    }
    let now = details(file)?;
    if now.identity != identity {
        return Err(replaced());
    }
    let mode = changed(now.mode.ok_or(Error::Denied)?);
    file.file().set_attribute_uint32(
        "unix::mode",
        mode,
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        gio::Cancellable::NONE,
    )?;
    Ok(())
}

/// The SHA-256 of what is in `file`, as programs write it. Tells `report` how many bytes were read.
pub fn checksum(
    file: &Location,
    cancellable: &gio::Cancellable,
    mut report: impl FnMut(u64),
) -> Result<String> {
    use sha2::{Digest as _, Sha256};
    let info = file.file().query_info(
        "standard::type",
        gio::FileQueryInfoFlags::NONE,
        Some(cancellable),
    )?;
    // Reading a pipe could wait forever.
    if info.file_type() != gio::FileType::Regular {
        return Err(Error::Other("It is not a file with contents".to_owned()));
    }
    let stream = file.file().read(Some(cancellable))?;
    let (mut sum, mut buffer, mut total) = (Sha256::new(), vec![0; 1 << 20], 0);
    loop {
        let read = stream.read(&mut buffer[..], Some(cancellable))?;
        if read == 0 {
            break;
        }
        sum.update(&buffer[..read]);
        total += read as u64;
        report(total);
    }
    let mut digits = String::new();
    for byte in sum.finalize() {
        let _ = write!(digits, "{byte:02x}");
    }
    Ok(digits)
}

/// What is said when a file is not the one that was looked at.
pub fn replaced() -> Error {
    Error::Other("Another file has taken its place".to_owned())
}

fn io(error: rustix::io::Errno) -> Error {
    std::io::Error::from(error).into()
}

/// How much there is in some files and folders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Amount {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// Folders that could not be read.
    pub closed: u64,
}

/// Counts what is in `files`, without following links. `told` hears now and then how much it is
/// so far.
pub fn measure(
    files: &[Location],
    cancellable: &gio::Cancellable,
    mut told: impl FnMut(Amount),
) -> Result<Amount> {
    let mut amount = Amount::default();
    let mut folders = Vec::new();
    for file in files {
        let entry = list::entry(file, cancellable)?;
        count(&mut amount, &mut folders, entry);
    }
    while let Some(folder) = folders.pop() {
        match list::list(&folder, cancellable) {
            Ok(entries) => {
                for entry in entries {
                    count(&mut amount, &mut folders, entry);
                }
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) => amount.closed += 1,
        }
        if cancellable.is_cancelled() {
            return Err(Error::Cancelled);
        }
        told(amount);
    }
    Ok(amount)
}

fn count(amount: &mut Amount, folders: &mut Vec<Location>, entry: crate::Entry) {
    if entry.is_folder() && entry.link.is_none() {
        amount.folders += 1;
        folders.push(entry.location);
    } else {
        amount.files += 1;
        // The size of a link is that of the file it leads to, which is elsewhere.
        let size = entry.size.filter(|_| entry.link.is_none());
        amount.bytes += size.unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_checksum_is_of_what_is_in_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        std::fs::write(&path, "abc").unwrap();
        let (file, cancellable) = (Location::local(&path), gio::Cancellable::new());
        let mut read = 0;
        let sum = checksum(&file, &cancellable, |bytes| read = bytes).unwrap();
        let known = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!((sum.as_str(), read), (known, 3));
        let folder = Location::local(folder.path());
        assert!(checksum(&folder, &cancellable, |_| ()).is_err());
        cancellable.cancel();
        assert_eq!(checksum(&file, &cancellable, |_| ()), Err(Error::Cancelled));
    }

    #[test]
    fn permissions_change_only_where_asked() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        fs::write(&path, "x").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let file = Location::local(&path);
        let before = details(&file).unwrap();
        assert_eq!((before.mode, before.may_change), (Some(0o640), true));
        assert!(before.owner.is_some());
        change_mode(&file, before.identity, 0o111, 0o111).unwrap();
        assert_eq!(details(&file).unwrap().mode, Some(0o751));
        change_mode(&file, before.identity, 0o004, 0o007).unwrap();
        assert_eq!(details(&file).unwrap().mode, Some(0o754));
        assert_eq!(
            details(&Location::local(folder.path().join("b"))),
            Err(Error::NotFound)
        );
    }

    #[test]
    fn permissions_change_only_for_the_file_looked_at() {
        let folder = tempfile::tempdir().unwrap();
        let (path, other) = (folder.path().join("a"), folder.path().join("b"));
        fs::write(&path, "x").unwrap();
        fs::write(&other, "y").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o600)).unwrap();
        let file = Location::local(&path);
        let identity = details(&file).unwrap().identity;
        assert!(identity.is_some());
        let later = identity.map(|known| Known {
            created: known.created.map(|created| created - 1),
            ..known
        });
        if later != identity {
            assert_eq!(change_mode(&file, later, 0o777, 0o777), Err(replaced()));
        }
        fs::remove_file(&path).unwrap();
        symlink(&other, &path).unwrap();
        assert_eq!(change_mode(&file, identity, 0o777, 0o777), Err(replaced()));
        fs::rename(&other, &path).unwrap();
        assert_eq!(change_mode(&file, identity, 0o777, 0o777), Err(replaced()));
        assert_eq!(details(&file).unwrap().mode, Some(0o600));
    }

    #[test]
    fn everything_inside_counts_and_links_are_not_followed() {
        let folder = tempfile::tempdir().unwrap();
        let top = folder.path().join("top");
        fs::create_dir_all(top.join("a/b")).unwrap();
        fs::write(top.join("one"), [0; 10]).unwrap();
        fs::write(top.join("a/b/.two"), [0; 32]).unwrap();
        symlink(folder.path(), top.join("round")).unwrap();
        let files = [Location::local(&top)];
        let mut told = 0;
        let amount = measure(&files, &gio::Cancellable::new(), |_| told += 1).unwrap();
        let expected = Amount {
            files: 3,
            folders: 3,
            bytes: 42,
            closed: 0,
        };
        assert_eq!((amount, told), (expected, 3));
        let cancelled = gio::Cancellable::new();
        cancelled.cancel();
        let stopped = measure(&files, &cancelled, |_| {});
        assert_eq!(stopped, Err(Error::Cancelled));
    }
}
