//! Finds what goes into a new archive. Links are taken as links.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::pace::Pace;
use crate::{Error, Kind, Result};

#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub path: PathBuf,
    /// What it is called in the archive.
    pub name: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub mode: u32,
    pub modified: SystemTime,
}

pub(crate) struct Found {
    pub sources: Vec<Source>,
    pub skipped: usize,
}

/// `files` and all that is in them, each folder before what is in it. The file `except` is left
/// out: it is the archive itself.
pub(crate) fn walk(files: &[PathBuf], except: &Path, pace: &Pace<'_>) -> Result<Found> {
    let mut found = Found {
        sources: Vec::new(),
        skipped: 0,
    };
    let mut open: Vec<(PathBuf, PathBuf)> = files
        .iter()
        .rev()
        .filter_map(|path| Some((path.clone(), path.file_name()?.into())))
        .collect();
    while let Some((path, name)) = open.pop() {
        pace.check()?;
        if path == except {
            continue;
        }
        let failed = |error| Error::File {
            path: path.clone(),
            error,
        };
        let about = fs::symlink_metadata(&path).map_err(failed)?;
        let kind = if about.is_dir() {
            Kind::Folder
        } else if about.is_symlink() {
            Kind::Link(fs::read_link(&path).map_err(failed)?)
        } else if about.is_file() {
            Kind::File
        } else {
            found.skipped += 1;
            continue;
        };
        if kind == Kind::Folder {
            let inside = fs::read_dir(&path).and_then(Iterator::collect::<io::Result<Vec<_>>>);
            let mut inside = inside.map_err(failed)?;
            inside.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
            let inside = inside.into_iter();
            open.extend(inside.map(|entry| (entry.path(), name.join(entry.file_name()))));
        }
        found.sources.push(Source {
            size: if kind == Kind::File { about.len() } else { 0 },
            mode: about.mode() & 0o7777,
            modified: about.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            path,
            name,
            kind,
        });
    }
    Ok(found)
}

/// Reads a file for an archive, as long as it was when it was found: its length is written ahead
/// of it. It is opened by the first read, so that many can wait for their turn.
pub(crate) struct Content<'a, 'w> {
    path: PathBuf,
    file: Option<File>,
    left: u64,
    pace: &'a Pace<'w>,
}

impl<'a, 'w> Content<'a, 'w> {
    pub fn new(source: &Source, pace: &'a Pace<'w>) -> Self {
        Self {
            path: source.path.clone(),
            file: None,
            left: source.size,
            pace,
        }
    }

    fn read_file(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let file = match &mut self.file {
            Some(file) => file,
            none => {
                self.pace.name(&self.path);
                // The file may have become a link or a pipe since it was found.
                let flags = rustix::fs::OFlags::RDONLY
                    | rustix::fs::OFlags::NOFOLLOW
                    | rustix::fs::OFlags::NONBLOCK
                    | rustix::fs::OFlags::CLOEXEC;
                let file = rustix::fs::open(&self.path, flags, rustix::fs::Mode::empty())?;
                none.insert(file.into())
            }
        };
        let most = usize::try_from(self.left).map_or(buffer.len(), |left| left.min(buffer.len()));
        let read = file.read(&mut buffer[..most])?;
        if read == 0 {
            return Err(io::Error::other("the file got shorter while it was read"));
        }
        self.left -= read as u64;
        if self.left == 0 {
            self.file = None;
        }
        Ok(read)
    }
}

impl Read for Content<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.pace.check()?;
        if self.left == 0 || buffer.is_empty() {
            return Ok(0);
        }
        let read = self.read_file(buffer).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", self.path.display()))
        })?;
        self.pace.advance(read as u64);
        Ok(read)
    }
}
