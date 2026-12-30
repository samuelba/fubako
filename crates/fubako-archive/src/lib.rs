//! Lists, extracts and makes archives.
//!
//! An archive is written by a stranger, so nothing in it is trusted: everything is unpacked into
//! a new folder beside the final place, names cannot lead out of it, and links are only made
//! once all files are written. What was unpacked then gets a name nothing else has.

mod format;
mod make;
mod pace;
mod seven;
mod tar;
mod tool;
mod tree;
mod walk;
mod zip;

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use format::{Codec, Format, New};
pub use make::{compress, extension};
pub use pace::{Progress, Watch};

use pace::{Counted, Pace};
use tree::Tree;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cancelled")]
    Cancelled,
    /// The archive is encrypted. `wrong` tells that a password was given.
    #[error("{}", if *wrong { "The password is wrong" } else { "A password is needed" })]
    Password { wrong: bool },
    #[error("The archive is damaged: {0}")]
    Damaged(String),
    #[error("This kind of archive is not supported: {0}")]
    Unsupported(String),
    /// Only another program can read it, and that is not installed.
    #[error("Install {0} to open this kind of archive")]
    NoTool(&'static str),
    #[error("“{0}” would be written outside the folder")]
    Unsafe(String),
    #[error("There is nothing in the archive")]
    Empty,
    #[error("There is not enough space")]
    NoSpace,
    /// The kind of archive cannot hold such a name.
    #[error("“{0}” has a name this kind of archive cannot hold")]
    Name(String),
    #[error("{}: {error}", .path.display())]
    File { path: PathBuf, error: io::Error },
    #[error(transparent)]
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::NoSpace,
            io::ErrorKind::InvalidData
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::UnexpectedEof => Self::Damaged(error.to_string()),
            _ => Self::Io(error),
        }
    }
}

/// An error from reading an archive. What does not come from the system is about what is in it.
fn unreadable(error: io::Error) -> Error {
    if error.raw_os_error().is_none() && error.kind() == io::ErrorKind::Other {
        return Error::Damaged(error.to_string());
    }
    error.into()
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// Where it leads.
    Link(PathBuf),
    /// The same file as another in the archive.
    Same(PathBuf),
    /// A device, a pipe or the like.
    Special,
}

/// Something in an archive, under the name it has there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: Option<u32>,
}

/// What came of extracting or making an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The file or folder that is new.
    pub path: PathBuf,
    /// How many items were left out, as they are devices or have no possible place.
    pub skipped: usize,
}

/// Is given each item of an archive with what is in it.
type Sink<'a> = dyn FnMut(Item, &mut dyn Read) -> Result<()> + 'a;

/// What is in the archive, in its order. Reads all of it if it is a compressed `tar`.
pub fn list(archive: &Path, password: Option<&str>, watch: &mut dyn Watch) -> Result<Vec<Item>> {
    let format = format_of(archive)?;
    let pace = Pace::new(watch);
    let result = match format {
        Format::Zip => zip::list(open(archive, &pace)?),
        Format::Seven => seven::list(open(archive, &pace)?, password),
        Format::Tar(codec) => {
            let mut items = Vec::new();
            tar::read(open(archive, &pace)?, codec, &mut |item, _| {
                items.push(item);
                Ok(())
            })
            .map(|()| items)
        }
        Format::Single(_) => Ok(vec![Item {
            path: format::stem(name_of(archive)).into(),
            kind: Kind::File,
            size: 0,
            modified: None,
            mode: None,
        }]),
        Format::Foreign => tool::list(archive, password, &pace),
    };
    pace.outcome(result)
}

/// Unpacks the archive into the folder `into`. A single file or folder in it goes there itself,
/// and several into a new folder with the name of the archive.
pub fn extract(
    archive: &Path,
    into: &Path,
    password: Option<&str>,
    watch: &mut dyn Watch,
) -> Result<Outcome> {
    let format = format_of(archive)?;
    let stem = format::stem(name_of(archive));
    let mut tree = Tree::new(into)?;
    let pace = Pace::new(watch);
    let result = match format {
        Format::Zip => zip::read(open(archive, &pace)?, password, into, &mut |item, data| {
            tree.add(item, data, &pace)
        }),
        Format::Seven => seven::read(open(archive, &pace)?, password, into, &mut |item, data| {
            tree.add(item, data, &pace)
        }),
        Format::Tar(codec) => tar::read(open(archive, &pace)?, codec, &mut |item, data| {
            tree.add(item, data, &pace)
        }),
        Format::Single(codec) => {
            let item = Item {
                path: stem.clone().into(),
                kind: Kind::File,
                size: 0,
                modified: std::fs::metadata(archive)?.modified().ok(),
                mode: None,
            };
            let mut data = codec.reader(open(archive, &pace)?)?;
            tree.add(item, &mut data, &pace)
        }
        Format::Foreign => {
            let links = tool::extract(archive, tree.root(), password, &pace);
            // Also after a failure, so that all of it can be removed.
            let opened = tree.open_folders();
            links.and_then(|links| {
                opened?;
                tree.link_later(links)
            })
        }
    };
    pace.outcome(result)?;
    let settled = tree.settle(&stem, &pace);
    pace.outcome(settled)
}

/// Whether a file with this name can be listed and extracted.
pub fn is_archive(name: &str) -> bool {
    Format::of(OsStr::new(name)).is_some()
}

fn format_of(archive: &Path) -> Result<Format> {
    let name = name_of(archive);
    Format::of(name).ok_or_else(|| Error::Unsupported(name.to_string_lossy().into_owned()))
}

fn name_of(path: &Path) -> &OsStr {
    path.file_name().unwrap_or_default()
}

fn open<'a, 'w>(archive: &Path, pace: &'a Pace<'w>) -> Result<Counted<'a, 'w, File>> {
    let file = File::open(archive)?;
    pace.expect(file.metadata()?.len());
    Ok(Counted::new(file, pace))
}

/// Tells if `bytes` more certainly do not fit on the disk of `folder`.
fn check_space(folder: &Path, bytes: u64) -> Result<()> {
    let Ok(disk) = rustix::fs::statvfs(folder) else {
        return Ok(());
    };
    let free = disk.f_bavail.saturating_mul(disk.f_frsize);
    // Remote folders may tell nothing.
    if disk.f_blocks > 0 && bytes > free {
        return Err(Error::NoSpace);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
