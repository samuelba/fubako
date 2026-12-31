//! Removing files for good.

use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd as _, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use gio::prelude::*;
use rustix::fs::{AtFlags, Dir, Mode, OFlags, StatxFlags, openat, statx, unlinkat};
use rustix::io::Errno;

use super::{Stop, Work, root};
use crate::{Error, Location, list, pins};

/// A folder open for removing what is in it. Everything below goes through such folders, so a
/// folder swapped for a link meanwhile is not followed.
struct Open {
    folder: OwnedFd,
    names: Vec<OsString>,
}

impl Work<'_> {
    pub(super) fn delete_all(&mut self, files: &[Location]) -> Result<(), Stop> {
        for file in files {
            self.delete(file)?;
        }
        Ok(())
    }

    /// Removes `file` and all that is in it. False if something had to stay.
    pub(super) fn delete(&mut self, file: &Location) -> Result<bool, Stop> {
        let Location::Local(path) = file else {
            let (cancellable, folder) = (self.cancellable, file.parent());
            let guarded = self.attempt(file, |_| match &folder {
                Some(folder) => root::guard(folder, cancellable),
                None => Ok(()),
            })?;
            return match guarded {
                Some(()) => self.delete_remote(file),
                None => Ok(false),
            };
        };
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(false);
        };
        let opened = self.attempt(file, |_| {
            Ok(open(rustix::fs::CWD, folder.as_os_str(), true)?)
        })?;
        match opened {
            Some(folder) => {
                let gone = self.delete_in(folder.as_fd(), name, path)?;
                if gone {
                    pins::forget(path);
                }
                Ok(gone)
            }
            None => Ok(false),
        }
    }

    fn delete_in(
        &mut self,
        folder: BorrowedFd<'_>,
        name: &OsStr,
        path: &Path,
    ) -> Result<bool, Stop> {
        let file = Location::Local(path.to_owned());
        self.begin(&file);
        let opened = self.attempt(&file, |_| {
            match unlinkat(folder, name, AtFlags::empty()) {
                Ok(()) | Err(Errno::NOENT) => return Ok(None),
                Err(Errno::ISDIR) => {}
                Err(error) => return Err(std::io::Error::from(error).into()),
            }
            // An empty folder needs no permission to look into it.
            if unlinkat(folder, name, AtFlags::REMOVEDIR).is_ok() {
                return Ok(None);
            }
            let inside = open(folder, name, false)?;
            if mount(folder)? != mount(inside.as_fd())? {
                let words = "Another disk or server is mounted there";
                return Err(Error::Other(words.to_owned()));
            }
            Ok(Some(Open {
                names: names(&inside)?,
                folder: inside,
            }))
        })?;
        let Some(opened) = opened else {
            return Ok(false);
        };
        if let Some(inside) = opened {
            let mut empty = true;
            for name in &inside.names {
                empty &= self.delete_in(inside.folder.as_fd(), name, &path.join(name))?;
            }
            // What had to stay keeps its folder.
            if !empty {
                return Ok(false);
            }
            let removed = self.attempt(&file, |_| {
                match unlinkat(folder, name, AtFlags::REMOVEDIR) {
                    Ok(()) | Err(Errno::NOENT) => Ok(()),
                    Err(error) => Err(std::io::Error::from(error).into()),
                }
            })?;
            if removed.is_none() {
                return Ok(false);
            }
        }
        self.progress.files += 1;
        Ok(true)
    }

    fn delete_remote(&mut self, file: &Location) -> Result<bool, Stop> {
        self.begin(file);
        let cancellable = self.cancellable;
        let tree = self.attempt(file, |_| {
            let kind = file.file().query_file_type(
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                Some(cancellable),
            );
            Ok(kind == gio::FileType::Directory)
        })?;
        // The trash removes its files whole.
        if tree == Some(true) && !file.is_trash() {
            let inside = self.attempt(file, |_| {
                root::guard_inside(file, cancellable)?;
                list::list(file, cancellable)
            })?;
            let Some(inside) = inside else {
                return Ok(false);
            };
            let mut empty = true;
            let done = self.inside(|work| {
                for entry in inside {
                    empty &= work.delete_remote(&entry.location)?;
                }
                Ok(())
            })?;
            if let Err(error) = done {
                self.ask(file, error, false)?;
                empty = false;
            }
            if !empty {
                return Ok(false);
            }
        }
        let removed = self.attempt(file, |_| match file.file().delete(Some(cancellable)) {
            Err(error) if !error.matches(gio::IOErrorEnum::NotFound) => Err(error.into()),
            _ => Ok(()),
        })?;
        self.progress.files += u64::from(removed.is_some());
        Ok(removed.is_some())
    }
}

/// Opens a folder in another; only the user's own way to it may lead through a link.
fn open(at: BorrowedFd<'_>, name: &OsStr, follow: bool) -> std::io::Result<OwnedFd> {
    let mut flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    if !follow {
        flags |= OFlags::NOFOLLOW;
    }
    Ok(openat(at, name, flags, Mode::empty())?)
}

/// What tells apart the disks and servers mounted. Subvolumes of one disk have the same.
fn mount(folder: BorrowedFd<'_>) -> std::io::Result<u64> {
    let status = statx(folder, "", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)?;
    Ok(status.stx_mnt_id)
}

fn names(folder: &OwnedFd) -> std::io::Result<Vec<OsString>> {
    let mut names = Vec::new();
    for entry in Dir::read_from(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if name != b"." && name != b".." {
            names.push(OsStr::from_bytes(name).to_owned());
        }
    }
    Ok(names)
}
