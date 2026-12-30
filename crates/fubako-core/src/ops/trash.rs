//! The trash. GIO puts files in, by the rules every desktop shares; taking one out again by hand
//! needs to know what it is called in there, which GIO does not tell.

use std::ffi::{OsStr, OsString};
use std::io::Read as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use gio::prelude::*;
use percent_encoding::percent_decode;

use super::copy::{Mode, Placed};
use super::{Remedy, Stop, Work};
use crate::{Error, Location};

/// A file in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub original: PathBuf,
    file: PathBuf,
    /// Says where the file was.
    info: PathBuf,
    /// What is in there, and the number of the file: when the trash is emptied, another file can
    /// get the same name in it.
    said: Vec<u8>,
    number: (u64, u64),
}

impl Item {
    fn is_there(&self) -> bool {
        read(&self.info).is_some_and(|said| said == self.said)
            && number(&self.file) == Some(self.number)
    }
}

impl Work<'_> {
    pub(super) fn trash_all(&mut self, files: &[Location]) -> Result<(), Stop> {
        self.progress.total = Some((files.len() as u64, 0));
        for file in files {
            self.trash(file)?;
        }
        Ok(())
    }

    fn trash(&mut self, file: &Location) -> Result<(), Stop> {
        loop {
            self.check()?;
            self.begin(file);
            let Err(error) = file.file().trash(Some(self.cancellable)) else {
                self.progress.files += 1;
                if let Some(item) = file.path().and_then(find) {
                    self.trashed.push(item);
                }
                return Ok(());
            };
            let untrashable = error.matches(gio::IOErrorEnum::NotSupported);
            let error = match Error::from(error) {
                Error::Cancelled => return Err(Stop),
                // It is gone, as asked.
                Error::NotFound if !self.exists(file) => return Ok(()),
                _ if untrashable => Error::Other("There is no trash for it".to_owned()),
                error => error,
            };
            match self.ask(file, error, untrashable)? {
                Remedy::Retry => {}
                Remedy::Delete => {
                    self.delete(file)?;
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
    }

    /// Takes files back that this Fubako put into the trash.
    pub(super) fn take_out(&mut self, items: Vec<Item>) -> Result<(), Stop> {
        self.progress.total = Some((items.len() as u64, 0));
        for item in items {
            let from = Location::Local(item.file.clone());
            let there = self.attempt(&Location::local(&item.original), |_| {
                let words = || "It is not in the trash anymore".to_owned();
                item.is_there()
                    .then_some(())
                    .ok_or_else(|| Error::Other(words()))
            })?;
            if there.is_none() {
                continue;
            }
            if let Some(place) = self.put_back(&from, &item.original)? {
                if let Err(error) = std::fs::remove_file(&item.info) {
                    tracing::warn!(%error, "the trash still lists a restored file");
                }
                self.made.push(place.clone());
                self.select.push(place);
            }
        }
        // Taking files out of the trash is undone by putting them in again.
        self.moved.clear();
        Ok(())
    }

    /// Takes files out of the trash as it is shown, from `trash:///`.
    pub(super) fn restore_all(&mut self, files: Vec<(Location, PathBuf)>) -> Result<(), Stop> {
        self.progress.total = Some((files.len() as u64, 0));
        for (file, original) in files {
            if let Some(place) = self.put_back(&file, &original)? {
                self.made.push(place.clone());
                self.select.push(place);
            }
        }
        self.moved.clear();
        Ok(())
    }

    fn put_back(&mut self, from: &Location, original: &Path) -> Result<Option<Location>, Stop> {
        let to = Location::Local(original.to_owned());
        if !self.make_room(&to)? {
            return Ok(None);
        }
        match self.put(from, &to, Mode::Move, true)? {
            Placed::At(place) => Ok(Some(place)),
            Placed::Merged | Placed::Not => Ok(None),
        }
    }
}

/// The file last put into the trash from `path`.
fn find(path: &Path) -> Option<Item> {
    let name = path.file_name()?;
    trashes(path)
        .into_iter()
        .flat_map(|(trash, top)| {
            // GIO takes the first name that is free, so there is no need to look at them all.
            (1..)
                .map(move |number| {
                    let name = numbered(name, number);
                    let mut info = name.clone();
                    info.push(".trashinfo");
                    (
                        trash.join("files").join(name),
                        trash.join("info").join(info),
                    )
                })
                .map_while(move |(file, info)| {
                    let time = info.symlink_metadata().ok()?.modified().ok()?;
                    let original = original(&info, &top);
                    Some((time, original, file, info))
                })
        })
        .filter(|(_, original, _, _)| original.as_deref().is_some_and(|it| same(it, path)))
        .max_by_key(|(time, ..)| *time)
        .and_then(|(_, _, file, info)| {
            Some(Item {
                original: path.to_owned(),
                said: read(&info)?,
                number: number(&file)?,
                file,
                info,
            })
        })
}

fn number(file: &Path) -> Option<(u64, u64)> {
    let status = file.symlink_metadata().ok()?;
    Some((status.dev(), status.ino()))
}

fn read(info: &Path) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    let file = std::fs::File::open(info).ok()?;
    file.take(64 * 1024).read_to_end(&mut text).ok()?;
    Some(text)
}

/// The name GIO tries as the `number`th for a file in the trash: `a.txt`, `a.2.txt` and so on.
fn numbered(name: &OsStr, number: u64) -> OsString {
    if number == 1 {
        return name.to_owned();
    }
    let bytes = name.as_bytes();
    let dot = bytes.iter().position(|byte| *byte == b'.');
    let (start, end) = bytes.split_at(dot.unwrap_or(bytes.len()));
    let middle = format!(".{number}");
    OsString::from_vec([start, middle.as_bytes(), end].concat())
}

/// True if both name one file, perhaps through links to its folder.
fn same(a: &Path, b: &Path) -> bool {
    let folder = |path: &Path| path.parent()?.canonicalize().ok();
    a == b || (a.file_name() == b.file_name() && folder(a).is_some_and(|it| folder(b) == Some(it)))
}

/// The trashes a file at `path` may go to, each with the folder its paths are relative to: the
/// home trash, and those at the top of the disk the file is on.
fn trashes(path: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut trashes = vec![(glib::user_data_dir().join("Trash"), PathBuf::from("/"))];
    let user = rustix::process::getuid().as_raw();
    if let Some(top) = path.parent().and_then(top_of_disk) {
        trashes.push((top.join(format!(".Trash/{user}")), top.clone()));
        trashes.push((top.join(format!(".Trash-{user}")), top));
    }
    trashes
}

fn top_of_disk(folder: &Path) -> Option<PathBuf> {
    let disk = folder.metadata().ok()?.dev();
    let same = |folder: &&Path| folder.metadata().is_ok_and(|status| status.dev() == disk);
    folder
        .ancestors()
        .take_while(same)
        .last()
        .map(Path::to_owned)
}

/// Where the file that `info` is about was.
fn original(info: &Path, top: &Path) -> Option<PathBuf> {
    let text = read(info)?;
    let line = text
        .split(|byte| *byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Path="))?;
    let path = OsString::from_vec(percent_decode(line).collect());
    // A relative path is one from the top of its disk; joining keeps an absolute one.
    Some(top.join(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infos_tell_where_a_file_was() {
        let folder = tempfile::tempdir().unwrap();
        let info = folder.path().join("a.trashinfo");
        let said = |text: &str| {
            std::fs::write(&info, text).unwrap();
            original(&info, Path::new("/mnt/usb"))
        };
        let home = said("[Trash Info]\nPath=/home/me/a%20b\nDeletionDate=2026-12-30T17:00:00\n");
        assert_eq!(home, Some("/home/me/a b".into()));
        assert_eq!(
            said("[Trash Info]\nPath=x/y\n"),
            Some("/mnt/usb/x/y".into())
        );
        assert_eq!(said("[Trash Info]\n"), None);
    }

    #[test]
    fn names_in_the_trash_are_numbered_like_gio_does() {
        let named = |name: &str, number| numbered(OsStr::new(name), number);
        assert_eq!(named("a.tar.gz", 1), "a.tar.gz");
        assert_eq!(named("a.tar.gz", 2), "a.2.tar.gz");
        assert_eq!(named("a", 3), "a.3");
    }

    #[test]
    fn the_top_of_a_disk_is_where_it_is_mounted() {
        assert_eq!(top_of_disk(Path::new("/proc/self")), Some("/proc".into()));
        assert_eq!(top_of_disk(Path::new("/nonexistent")), None);
    }
}
