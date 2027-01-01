//! What is in a folder.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::Metadata;
use std::io::{BufRead as _, Read as _};
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use gio::prelude::*;
use rustix::fs::{Access, OFlags, access};

use crate::entry::{Link, Trashed};
use crate::fold::fold;
use crate::{Entry, Error, Guard, Kind, Location, Result, favorites, launcher, owners, pins};

const FOLDER_TYPE: &str = "inode/directory";
const ATTRIBUTES: &str = "standard::*,time::modified,time::modified-usec,time::created,\
    time::access,unix::mode,owner::user,owner::group,\
    trash::orig-path,trash::deletion-date,access::can-read,access::can-write,\
    metadata::pinned-to-top";
const CAN_READ: &str = "access::can-read";
const CAN_WRITE: &str = "access::can-write";

/// The entries of `folder`, in no particular order. Blocks, and for a remote folder perhaps for
/// long: `cancellable` ends it from another thread.
pub fn list(folder: &Location, cancellable: &gio::Cancellable) -> Result<Vec<Entry>> {
    match folder {
        Location::Local(path) => list_local(path, cancellable),
        Location::Remote(_) if folder.is_favorites() => favorites::list(cancellable),
        Location::Remote(_) => list_remote(folder, cancellable),
    }
}

/// One file or folder.
pub fn entry(location: &Location, cancellable: &gio::Cancellable) -> Result<Entry> {
    match location {
        Location::Local(path) => {
            let name = path.file_name().unwrap_or(OsStr::new("/"));
            let entry = local_entry(
                location.clone(),
                name,
                &HashSet::new(),
                &mut Types::default(),
            );
            let mut entry = [entry?];
            let above = path.parent();
            compare(&mut entry, || above.is_some_and(can_write));
            let [entry] = entry;
            Ok(Entry {
                pinned: pins::is_pinned(path),
                ..entry
            })
        }
        Location::Remote(_) if location.is_favorites() => {
            let name = OsString::from(location.label());
            let types = &mut Types::default();
            Ok(unknown_entry(
                location.clone(),
                &name,
                true,
                &HashSet::new(),
                types,
            ))
        }
        Location::Remote(uri) => {
            let info = location
                .file()
                .query_info(ATTRIBUTES, gio::FileQueryInfoFlags::NONE, Some(cancellable))
                .map_err(|error| explain(error, uri))?;
            Ok(remote_entry(location.clone(), &info))
        }
    }
}

/// How many entries a local folder has, hidden ones left out; `None` when it cannot be read.
pub fn count(folder: &Path) -> Option<usize> {
    let entries = std::fs::read_dir(folder).ok()?;
    Some(
        entries
            .flatten()
            .filter(|entry| !entry.file_name().as_encoded_bytes().starts_with(b"."))
            .count(),
    )
}

const FREE: &str = "filesystem::free";

/// The bytes left for the user where `folder` is; `None` where nobody can tell.
pub fn free_space(folder: &Location) -> Option<u64> {
    if let Some(path) = folder.path() {
        let disk = rustix::fs::statvfs(path).ok()?;
        return disk.f_bavail.checked_mul(disk.f_frsize);
    }
    let info = folder
        .file()
        .query_filesystem_info(FREE, gio::Cancellable::NONE)
        .ok()?;
    info.has_attribute(FREE)
        .then(|| info.attribute_uint64(FREE))
}

fn list_local(folder: &Path, cancellable: &gio::Cancellable) -> Result<Vec<Entry>> {
    // GIO goes through the whole folder for the pins, so that is done meanwhile.
    let (entries, pinned) = std::thread::scope(|scope| {
        let pinned = scope.spawn(|| pins::names(folder, cancellable));
        let entries = read_local(folder, cancellable);
        (entries, pinned.join().unwrap_or_default())
    });
    let mut entries = entries?;
    if !pinned.is_empty() {
        for entry in &mut entries {
            let name = entry.location.path().and_then(Path::file_name);
            entry.pinned = name.is_some_and(|name| pinned.contains(name));
        }
    }
    Ok(entries)
}

fn read_local(folder: &Path, cancellable: &gio::Cancellable) -> Result<Vec<Entry>> {
    let hidden = hidden_names(folder);
    let mut types = Types::default();
    let mut entries = Vec::new();
    for found in std::fs::read_dir(folder)? {
        if cancellable.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let found = found?;
        let name = found.file_name();
        let location = Location::Local(folder.join(&name));
        match local_entry(location.clone(), &name, &hidden, &mut types) {
            Ok(entry) => entries.push(entry),
            // It is gone since the folder was read.
            Err(Error::NotFound) => {}
            Err(error) => {
                let folder = found.file_type().is_ok_and(|kind| kind.is_dir());
                entries.push(Entry {
                    guard: (error == Error::Denied).then_some(Guard::Closed),
                    ..unknown_entry(location, &name, folder, &hidden, &mut types)
                });
            }
        }
    }
    compare(&mut entries, || can_write(folder));
    Ok(entries)
}

/// What keeps the user from a file, or from what a link leads to.
fn guard_of(path: &Path, is_folder: bool) -> Option<Guard> {
    let enter = if is_folder {
        Access::EXEC_OK
    } else {
        Access::empty()
    };
    let may = |what| access(path, what | enter).is_ok();
    if may(Access::READ_OK | Access::WRITE_OK) {
        None
    } else if may(Access::READ_OK) {
        Some(Guard::ReadOnly)
    } else {
        Some(Guard::Closed)
    }
}

fn can_write(folder: &Path) -> bool {
    access(folder, Access::WRITE_OK).is_ok()
}

/// Forgets that files can only be read if nothing in their folder can be changed.
fn compare(entries: &mut [Entry], can_write: impl FnOnce() -> bool) {
    let read_only = |entry: &&mut Entry| entry.guard == Some(Guard::ReadOnly);
    let mut read_only = entries.iter_mut().filter(read_only).peekable();
    if read_only.peek().is_some() && !can_write() {
        read_only.for_each(|entry| entry.guard = None);
    }
}

/// The names a `.hidden` file asks to hide, a line each.
fn hidden_names(folder: &Path) -> HashSet<String> {
    let Ok(file) = open_file(&folder.join(".hidden")) else {
        return HashSet::new();
    };
    std::io::BufReader::new(file.take(1024 * 1024))
        .lines()
        .map_while(std::io::Result::ok)
        .filter(|line| !line.is_empty())
        .collect()
}

/// Opens a file to read, but nothing else: opening a pipe would wait for its other end, perhaps
/// forever, and opening a device may do things to it.
pub(crate) fn open_file(path: &Path) -> std::io::Result<std::fs::File> {
    let flags = OFlags::NONBLOCK | OFlags::NOCTTY;
    let file = std::fs::File::options()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

/// A file of which only the name can be told, as in a folder that may be read but not entered,
/// or where a server went away.
fn unknown_entry(
    location: Location,
    file_name: &OsStr,
    folder: bool,
    hidden: &HashSet<String>,
    types: &mut Types,
) -> Entry {
    let name = file_name.to_string_lossy().into_owned();
    let content_type = if folder {
        types.keep(FOLDER_TYPE)
    } else {
        types.keep(&gio::content_type_guess(Some(&name), None::<&[u8]>).0)
    };
    Entry {
        folded: fold(&name),
        content_type,
        kind: if folder { Kind::Folder } else { Kind::File },
        size: None,
        modified: None,
        created: None,
        accessed: None,
        hidden: name.starts_with('.') || hidden.contains(&name),
        link: None,
        mode: None,
        owner: None,
        group: None,
        guard: None,
        pinned: false,
        target: None,
        trashed: None,
        launcher: None,
        name,
        location,
    }
}

/// A file of this MIME type that cannot be looked at, as what it is on is not there.
pub(crate) fn absent(location: Location, content_type: &str) -> Entry {
    let name = OsString::from(location.label());
    let link = Link {
        target: PathBuf::from(location.display()),
        broken: true,
    };
    let types = &mut Types::default();
    let folder = content_type == FOLDER_TYPE;
    Entry {
        content_type: types.keep(content_type),
        link: location.is_local().then_some(link),
        ..unknown_entry(location, &name, folder, &HashSet::new(), types)
    }
}

fn local_entry(
    location: Location,
    file_name: &OsStr,
    hidden: &HashSet<String>,
    types: &mut Types,
) -> Result<Entry> {
    let path = location.path().ok_or(Error::NotFound)?;
    let own = std::fs::symlink_metadata(path)?;
    let (link, metadata) = if own.is_symlink() {
        let followed = std::fs::metadata(path).ok();
        let link = Link {
            target: std::fs::read_link(path)?,
            broken: followed.is_none(),
        };
        (Some(link), followed.unwrap_or(own))
    } else {
        (None, own)
    };
    let name = file_name.to_string_lossy().into_owned();
    let kind = if metadata.is_dir() {
        Kind::Folder
    } else {
        Kind::File
    };
    let (owner, group) = owners::of(path, &metadata);
    let content_type = types.of(path, &name, &metadata);
    let launcher = (*content_type == *launcher::TYPE)
        .then(|| launcher::trusted(path).map(Box::new))
        .flatten();
    Ok(Entry {
        folded: fold(launcher.as_ref().map_or(&name, |it| &it.name)),
        content_type,
        kind,
        size: metadata.is_file().then_some(metadata.len()),
        modified: Some(metadata.mtime()),
        created: created(&metadata),
        accessed: Some(metadata.atime()),
        hidden: name.starts_with('.') || hidden.contains(&name),
        link,
        mode: Some(metadata.mode() & 0o7777),
        owner: Some(owner),
        group: Some(group),
        guard: if metadata.is_symlink() {
            None
        } else {
            guard_of(path, metadata.is_dir())
        },
        pinned: false,
        target: None,
        trashed: None,
        launcher,
        name,
        location,
    })
}

fn created(metadata: &Metadata) -> Option<i64> {
    let since = metadata.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let seconds = i64::try_from(since.as_secs()).ok()?;
    (seconds > 0).then_some(seconds)
}

/// The MIME types of the files in a folder, each kept once.
#[derive(Default)]
struct Types(HashSet<Arc<str>>);

impl Types {
    fn of(&mut self, path: &Path, name: &str, metadata: &Metadata) -> Arc<str> {
        use std::os::unix::fs::FileTypeExt as _;
        let kind = metadata.file_type();
        let special = if kind.is_dir() {
            Some(FOLDER_TYPE)
        } else if kind.is_symlink() {
            Some("inode/symlink")
        } else if kind.is_fifo() {
            Some("inode/fifo")
        } else if kind.is_socket() {
            Some("inode/socket")
        } else if kind.is_block_device() {
            Some("inode/blockdevice")
        } else if kind.is_char_device() {
            Some("inode/chardevice")
        } else if metadata.len() == 0 && !name.contains('.') {
            Some("inode/x-empty")
        } else {
            None
        };
        if let Some(special) = special {
            self.keep(special)
        } else {
            let guessed = guess(path, name, metadata.len());
            self.keep(&guessed)
        }
    }

    fn keep(&mut self, kind: &str) -> Arc<str> {
        if let Some(kept) = self.0.get(kind) {
            return Arc::clone(kept);
        }
        let kept: Arc<str> = Arc::from(kind);
        self.0.insert(Arc::clone(&kept));
        kept
    }
}

/// The MIME type of a file from its name, or from its first bytes when the name does not tell.
fn guess(path: &Path, name: &str, size: u64) -> glib::GString {
    let (kind, uncertain) = gio::content_type_guess(Some(name), None::<&[u8]>);
    // An empty file has nothing more to tell than its name.
    if !uncertain || size == 0 {
        return kind;
    }
    let mut start = Vec::with_capacity(4096);
    let read = open_file(path).and_then(|file| file.take(4096).read_to_end(&mut start));
    match read {
        Ok(_) => gio::content_type_guess(Some(name), Some(start.as_slice())).0,
        Err(_) => kind,
    }
}

fn list_remote(folder: &Location, cancellable: &gio::Cancellable) -> Result<Vec<Entry>> {
    let file = folder.file();
    let explain = |error| explain(error, &folder.uri());
    let children = file
        .enumerate_children(ATTRIBUTES, gio::FileQueryInfoFlags::NONE, Some(cancellable))
        .map_err(explain)?;
    let mut entries = Vec::new();
    while let Some(info) = children.next_file(Some(cancellable)).map_err(explain)? {
        let location = Location::of_file(&children.child(&info));
        entries.push(remote_entry(location, &info));
    }
    compare(&mut entries, || {
        let none = gio::FileQueryInfoFlags::NONE;
        let info = file.query_info(CAN_WRITE, none, Some(cancellable));
        info.is_ok_and(|info| info.boolean(CAN_WRITE))
    });
    Ok(entries)
}

/// What a server says keeps the user from a file. Root is kept from none, and nothing in the
/// trash is to be changed.
fn remote_guard(location: &Location, info: &gio::FileInfo) -> Option<Guard> {
    let denied = |what| info.has_attribute(what) && !info.boolean(what);
    if matches!(location.scheme(), "admin" | "trash") {
        None
    } else if denied(CAN_READ) {
        Some(Guard::Closed)
    } else {
        denied(CAN_WRITE).then_some(Guard::ReadOnly)
    }
}

/// The path in a text where GIO wrote all but plain ASCII as `\xc3`. Asked for as it is, the
/// attribute would have to be UTF-8, which a path need not be.
fn unescape(text: &str) -> PathBuf {
    let mut bytes = Vec::with_capacity(text.len());
    let mut parts = text.split("\\x");
    bytes.extend_from_slice(parts.next().unwrap_or_default().as_bytes());
    for part in parts {
        let byte = part.get(..2).map(|hex| u8::from_str_radix(hex, 16));
        if let Some(Ok(byte)) = byte {
            bytes.push(byte);
            bytes.extend_from_slice(&part.as_bytes()[2..]);
        } else {
            bytes.extend_from_slice(b"\\x");
            bytes.extend_from_slice(part.as_bytes());
        }
    }
    OsString::from_vec(bytes).into()
}

fn explain(error: glib::Error, uri: &str) -> Error {
    if error.matches(gio::IOErrorEnum::NotSupported) {
        let scheme = uri.split("://").next().unwrap_or_default();
        return Error::Unsupported(scheme.to_owned());
    }
    error.into()
}

fn remote_entry(location: Location, info: &gio::FileInfo) -> Entry {
    let name = info.display_name().to_string();
    let target = info
        .attribute_string("standard::target-uri")
        .and_then(|uri| Location::from_uri(&uri));
    let leads = matches!(
        info.file_type(),
        gio::FileType::Directory | gio::FileType::Mountable | gio::FileType::Shortcut
    );
    let kind = if leads { Kind::Folder } else { Kind::File };
    let content_type = info
        .has_attribute("standard::content-type")
        .then(|| info.content_type())
        .flatten();
    let time = |name| {
        let seconds = info
            .has_attribute(name)
            .then(|| info.attribute_uint64(name));
        seconds.and_then(|seconds| i64::try_from(seconds).ok())
    };
    let text = |name| {
        let text = info.attribute_string(name);
        text.map(|text| Arc::from(text.as_str()))
    };
    Entry {
        guard: remote_guard(&location, info),
        pinned: pins::is_marked(info),
        folded: fold(&name),
        kind,
        content_type: match (kind, content_type) {
            (Kind::Folder, _) => Arc::from(FOLDER_TYPE),
            (Kind::File, Some(kind)) => Arc::from(kind.as_str()),
            (Kind::File, None) => Arc::from("application/octet-stream"),
        },
        size: (kind == Kind::File && info.has_attribute("standard::size"))
            .then(|| u64::try_from(info.size()).unwrap_or(0)),
        modified: time("time::modified"),
        created: time("time::created").filter(|seconds| *seconds > 0),
        accessed: time("time::access").filter(|seconds| *seconds > 0),
        hidden: info.boolean("standard::is-hidden") || name.starts_with('.'),
        link: (info.boolean("standard::is-symlink"))
            .then(|| info.symlink_target())
            .flatten()
            .map(|target| Link {
                target,
                broken: info.file_type() == gio::FileType::SymbolicLink,
            }),
        mode: info
            .has_attribute("unix::mode")
            .then(|| info.attribute_uint32("unix::mode") & 0o7777),
        owner: text(owners::USER),
        group: text(owners::GROUP),
        target,
        trashed: info
            .attribute_as_string("trash::orig-path")
            .map(|from| Trashed {
                from: unescape(&from),
                at: info.deletion_date().map(|time| time.to_unix()),
            }),
        launcher: None,
        name,
        location,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt as _;

    use super::*;

    fn named<'a>(entries: &'a [Entry], name: &str) -> &'a Entry {
        entries.iter().find(|entry| entry.name == name).unwrap()
    }

    fn listed(folder: &Path) -> Vec<Entry> {
        list(&Location::local(folder), &gio::Cancellable::new()).unwrap()
    }

    #[test]
    fn a_pipe_where_a_file_is_expected_does_not_hold_up_the_listing() {
        let folder = tempfile::tempdir().unwrap();
        for name in [".hidden", "pipe"] {
            let made = std::process::Command::new("mkfifo")
                .arg(folder.path().join(name))
                .status();
            assert!(made.unwrap().success());
        }
        let path = folder.path().to_owned();
        let (done, listed) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send((
                self::listed(&path).len(),
                open_file(&path.join("pipe")).is_err(),
            ));
        });
        let listed = listed.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(listed, Ok((2, true)));
    }

    #[test]
    fn files_that_tell_nothing_are_still_listed() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let closed = folder.path().join("closed");
        std::fs::create_dir_all(closed.join("sub")).unwrap();
        std::fs::write(closed.join("a.txt"), "x").unwrap();
        let allow = |mode| {
            let permissions = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&closed, permissions).unwrap();
        };
        allow(0o600);
        let entries = listed(&closed);
        allow(0o700);
        assert!(named(&entries, "sub").is_folder());
        let file = named(&entries, "a.txt");
        assert_eq!(&*file.content_type, "text/plain");
        // Root may enter any folder.
        assert!(file.size.is_none() || rustix::process::getuid().is_root());
    }

    #[test]
    fn files_kept_from_the_user_are_told_apart() {
        use std::os::unix::fs::PermissionsExt as _;
        if rustix::process::getuid().is_root() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let allow = |path: &Path, mode| {
            let permissions = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(path, permissions).unwrap();
        };
        for (name, mode) in [("own", 0o600), ("read", 0o400), ("closed", 0o000)] {
            std::fs::write(at(name), "x").unwrap();
            allow(&at(name), mode);
            let sub = at(&format!("{name}.d"));
            std::fs::create_dir(&sub).unwrap();
            allow(&sub, mode | (mode >> 2 & 0o100));
        }
        std::os::unix::fs::symlink("closed", at("link")).unwrap();
        std::os::unix::fs::symlink("gone", at("broken")).unwrap();
        let guards = || {
            let entries = listed(folder.path());
            for listed in &entries {
                let alone = entry(&listed.location, &gio::Cancellable::new()).unwrap();
                assert_eq!(alone.guard, listed.guard, "{}", listed.name);
            }
            let names = [
                "own", "own.d", "read", "read.d", "closed", "closed.d", "link", "broken",
            ];
            names.map(|name| named(&entries, name).guard)
        };
        let (read_only, closed) = (Some(Guard::ReadOnly), Some(Guard::Closed));
        let found = guards();
        allow(folder.path(), 0o500);
        let in_read_only = guards();
        allow(folder.path(), 0o700);
        assert_eq!(
            found,
            [
                None, None, read_only, read_only, closed, closed, closed, None
            ]
        );
        assert_eq!(
            in_read_only,
            [None, None, None, None, closed, closed, closed, None],
            "nothing in there can be changed"
        );
        allow(&at("closed.d"), 0o700);
    }

    #[test]
    fn servers_tell_what_they_allow() {
        let guard = |uri: &str, read: Option<bool>, write: Option<bool>| {
            let info = gio::FileInfo::new();
            info.set_display_name("a");
            info.set_file_type(gio::FileType::Regular);
            for (what, allowed) in [(CAN_READ, read), (CAN_WRITE, write)] {
                if let Some(allowed) = allowed {
                    info.set_attribute_boolean(what, allowed);
                }
            }
            remote_entry(Location::from_uri(uri).unwrap(), &info).guard
        };
        let nas = "smb://nas/a";
        assert_eq!(guard(nas, None, None), None, "it does not say");
        assert_eq!(guard(nas, Some(true), Some(true)), None);
        assert_eq!(guard(nas, Some(true), Some(false)), Some(Guard::ReadOnly));
        assert_eq!(guard(nas, Some(false), Some(false)), Some(Guard::Closed));
        assert_eq!(guard("trash:///a", Some(true), Some(false)), None);
        assert_eq!(guard("admin:///a", Some(false), Some(false)), None);
    }

    #[test]
    fn paths_in_the_trash_need_not_be_text() {
        let info = gio::FileInfo::new();
        let path = "/a/\u{fc} \\x.txt";
        info.set_attribute_byte_string("trash::orig-path", path);
        let text = info.attribute_as_string("trash::orig-path").unwrap();
        assert_eq!(unescape(&text), Path::new(path));
        let odd = unescape("/a/\\xff.txt");
        assert_eq!(odd.as_os_str().as_bytes(), b"/a/\xff.txt");
    }

    #[test]
    fn a_folder_lists_files_folders_and_links() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::write(at("a.txt"), "hello").unwrap();
        std::fs::write(at(".secret"), "").unwrap();
        std::fs::write(at("backup"), "").unwrap();
        std::fs::write(at(".hidden"), "backup\n").unwrap();
        std::fs::create_dir(at("sub")).unwrap();
        std::os::unix::fs::symlink("sub", at("to-sub")).unwrap();
        std::os::unix::fs::symlink("gone", at("broken")).unwrap();

        let entries = listed(folder.path());
        assert_eq!(entries.len(), 7);
        let text = named(&entries, "a.txt");
        assert_eq!((text.kind, text.size), (Kind::File, Some(5)));
        let details = crate::details::details(&text.location).unwrap();
        assert_eq!(text.created, details.created);
        assert!(text.accessed.is_some());
        assert_eq!(text.mode, details.mode);
        assert!(text.owner.is_some() && text.group.is_some());
        assert_eq!(&*text.content_type, "text/plain");
        assert!(!text.hidden && named(&entries, ".secret").hidden);
        assert!(named(&entries, "backup").hidden);
        assert_eq!(named(&entries, "sub").size, None);
        let link = named(&entries, "to-sub");
        assert!(link.is_folder() && !link.link.as_ref().unwrap().broken);
        assert!(named(&entries, "broken").link.as_ref().unwrap().broken);
        assert_eq!(count(folder.path()), Some(5));
    }

    #[test]
    fn only_trusted_launchers_are_called_as_their_program() {
        use crate::launcher::tests::{TEXT, write};
        let folder = tempfile::tempdir().unwrap();
        for (name, mode) in [("a.desktop", 0o755), ("b.desktop", 0o644), ("c.txt", 0o755)] {
            write(&folder.path().join(name), TEXT, mode);
        }
        let entries = listed(folder.path());
        for (name, title) in [
            ("a.desktop", "Paint"),
            ("b.desktop", "b.desktop"),
            ("c.txt", "c.txt"),
        ] {
            let entry = named(&entries, name);
            assert_eq!(entry.title(), title);
            assert_eq!(entry.folded, fold(title));
        }
    }

    #[test]
    fn a_file_without_extension_is_known_by_its_content() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("script"), "#!/bin/sh\necho hi\n").unwrap();
        let entries = listed(folder.path());
        // `application/` or `text/`, depending on the version of the MIME database.
        assert!(entries[0].content_type.ends_with("/x-shellscript"));
    }

    #[test]
    fn an_empty_file_is_what_its_name_says() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.png"), "").unwrap();
        assert_eq!(&*listed(folder.path())[0].content_type, "image/png");
    }

    #[test]
    fn names_that_are_no_text_still_lead_to_their_file() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(OsStr::from_bytes(b"\xff.txt")), "x").unwrap();
        let entries = listed(folder.path());
        assert_eq!(entries[0].name, "\u{fffd}.txt");
        assert!(entries[0].location.path().unwrap().exists());
    }

    #[test]
    fn what_cannot_be_listed_says_why() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        std::fs::write(&file, "").unwrap();
        let listed = |path: &Path| list(&Location::local(path), &gio::Cancellable::new());
        assert_eq!(listed(&file).unwrap_err(), Error::NotFolder);
        assert_eq!(
            listed(&folder.path().join("x")).unwrap_err(),
            Error::NotFound
        );
        let cancelled = gio::Cancellable::new();
        cancelled.cancel();
        assert_eq!(
            list(&Location::local(folder.path()), &cancelled).unwrap_err(),
            Error::Cancelled
        );
    }

    #[test]
    fn disks_tell_what_is_left() {
        assert!(free_space(&Location::local("/tmp")).is_some());
        assert_eq!(free_space(&Location::local("/nonexistent")), None);
    }

    #[test]
    fn one_entry_is_the_one_the_folder_lists() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.png"), "x").unwrap();
        let entries = listed(folder.path());
        let alone = entry(&entries[0].location, &gio::Cancellable::new()).unwrap();
        assert_eq!(alone, entries[0]);
    }

    #[test]
    fn infos_from_gvfs_become_entries() {
        let info = gio::FileInfo::new();
        info.set_display_name("nas");
        info.set_file_type(gio::FileType::Mountable);
        info.set_attribute_string("standard::target-uri", "smb://nas/");
        let entry = remote_entry(Location::from_uri("network:///nas").unwrap(), &info);
        assert!(entry.is_folder());
        assert_eq!(
            entry.destination(),
            &Location::from_uri("smb://nas/").unwrap()
        );

        let info = gio::FileInfo::new();
        info.set_display_name("old.txt");
        info.set_file_type(gio::FileType::Regular);
        info.set_content_type("text/plain");
        info.set_size(7);
        info.set_attribute_uint64("time::created", 0);
        info.set_attribute_uint64("time::access", 9);
        info.set_attribute_string("owner::user", "ada");
        let entry = remote_entry(Location::from_uri("trash:///old.txt").unwrap(), &info);
        assert_eq!((entry.size, entry.is_folder()), (Some(7), false));
        assert_eq!((entry.created, entry.accessed), (None, Some(9)));
        assert_eq!((entry.owner.as_deref(), entry.group), (Some("ada"), None));
        assert_eq!(entry.trashed, None);
    }
}
