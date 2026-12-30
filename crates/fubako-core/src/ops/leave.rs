//! The second half of a move to another disk: the source goes once everything is copied.
//!
//! Only what was copied is removed, and only if it is still as it was then. Files that came in
//! or changed meanwhile stay, with the folders they are in.

use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use gio::prelude::*;
use rustix::fs::{Mode, OFlags};

use super::{Remedy, Stop, Work, root};
use crate::{Error, Location, list};

/// A file or folder that was copied.
#[derive(Debug)]
pub(super) struct Copied {
    source: Location,
    /// `None` for a folder.
    stamp: Option<Stamp>,
}

/// Tells whether a file is still the one it was. A server knows only its size and time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Stamp {
    number: Option<(u64, u64)>,
    size: Option<u64>,
    modified: Option<i64>,
    changed: Option<(i64, i64)>,
}

impl Work<'_> {
    pub(super) fn stamp(&self, file: &Location) -> crate::Result<Stamp> {
        match file {
            Location::Local(path) => {
                let status = path.symlink_metadata()?;
                Ok(Stamp {
                    number: Some((status.dev(), status.ino())),
                    size: Some(status.size()),
                    modified: Some(status.mtime()),
                    changed: Some((status.ctime(), status.ctime_nsec())),
                })
            }
            Location::Remote(_) => {
                let entry = list::entry(file, self.cancellable)?;
                Ok(Stamp {
                    size: entry.size,
                    modified: entry.modified,
                    ..Stamp::default()
                })
            }
        }
    }

    /// Notes what a move copied; a copy does not need to know.
    pub(super) fn note(&mut self, source: &Location, stamp: Option<Stamp>) {
        if let Some(copied) = &mut self.copied {
            copied.push(Copied {
                source: source.clone(),
                stamp,
            });
        }
    }

    /// Removes the sources of what was copied to `target`. This is not cancelled: by now all of
    /// it is there, and half a source helps nobody.
    pub(super) fn leave(&mut self, copied: Vec<Copied>, target: &Location) -> Result<(), Stop> {
        if let Some(folder) = target.path().and_then(Path::parent) {
            write_out(folder);
        }
        for Copied { source, stamp } in copied.into_iter().rev() {
            match stamp {
                Some(stamp) => self.leave_file(&source, &stamp)?,
                None => leave_folder(&source),
            }
        }
        Ok(())
    }

    fn leave_file(&mut self, source: &Location, stamp: &Stamp) -> Result<(), Stop> {
        loop {
            let removed = match self.stamp(source) {
                Ok(now) if now == *stamp => self.remove(source),
                Ok(_) => {
                    let words = "It changed while it was moved, so it stays here too";
                    Err(Error::Other(words.to_owned()))
                }
                Err(error) => Err(error),
            };
            let Err(error) = removed else {
                return Ok(());
            };
            if error == Error::NotFound {
                return Ok(());
            }
            if self.ask(source, error, false)? != Remedy::Retry {
                return Ok(());
            }
        }
    }

    fn remove(&self, file: &Location) -> crate::Result<()> {
        if let Location::Local(path) = file {
            return Ok(std::fs::remove_file(path)?);
        }
        if let Some(folder) = file.parent() {
            root::guard_inside(&folder, self.cancellable)?;
        }
        Ok(file.file().delete(gio::Cancellable::NONE)?)
    }
}

/// Removes a folder if nothing is left in it.
fn leave_folder(folder: &Location) {
    let removed = match folder {
        Location::Local(path) => std::fs::remove_dir(path).map_err(Error::from),
        Location::Remote(_) => {
            let deleted = folder.file().delete(gio::Cancellable::NONE);
            deleted.map_err(Error::from)
        }
    };
    if let Err(error) = removed {
        tracing::info!(%error, "a moved folder stays");
    }
}

/// Waits until the disk `folder` is on has everything, as it may be pulled out next.
fn write_out(folder: &Path) {
    let opened = rustix::fs::open(folder, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty());
    if let Err(error) = opened.and_then(rustix::fs::syncfs) {
        tracing::warn!(%error, "cannot tell if all is written");
    }
}
