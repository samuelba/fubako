//! Whether files are the same on all computers, as the programs that sync them tell.

mod error;
mod syncthing;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use futures::stream::BoxStream;

pub use error::Error;
pub use syncthing::Syncthing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Synced,
    Syncing,
    /// It has to be synced, but nothing goes on.
    Waiting,
    Error,
    Paused,
    /// It is meant to stay on this computer.
    Ignored,
    /// It was changed where changes are not sent on, or there is no other computer.
    Local,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Synced => "Up to date",
            Self::Syncing => "Syncing",
            Self::Waiting => "Waiting to sync",
            Self::Error => "Could not be synced",
            Self::Paused => "Paused",
            Self::Ignored => "Not synced",
            Self::Local => "Only on this computer",
        }
    }
}

/// Another computer that a folder is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub connected: bool,
    /// How many files it still has to get, if that is known.
    pub needs: Option<u64>,
}

/// A folder that is synced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// `None` until it is known.
    pub status: Option<Status>,
    /// How much of it is here, in percent, while the rest is fetched.
    pub percent: Option<u8>,
    /// How many files are still to come.
    pub needs: u64,
    /// How many changes stay on this computer.
    pub local: u64,
    /// The first files that failed, and why.
    pub errors: Vec<String>,
    pub devices: Vec<Device>,
}

impl Folder {
    /// Where `path` is in this folder: empty for the folder itself, `None` outside.
    pub fn place_of<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        path.strip_prefix(&self.path).ok()
    }
}

/// A file whose status is wanted, as it is on the disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The path within the synced folder, empty for that folder itself.
    pub place: String,
    /// It is a folder, which is as far as the files in it.
    pub is_folder: bool,
    /// It is so new that the other program may not have seen it yet.
    pub is_new: bool,
    pub size: Option<u64>,
    /// Seconds since 1970.
    pub modified: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// All synced folders. There are none while the program does not run.
    Folders(Arc<[Folder]>),
    /// Files in the folder with this ID may have another status now.
    Changed(String),
}

/// The status of a file. It can be asked for again after an error.
pub type Answer = Result<Option<Status>, Error>;

/// A program that syncs folders.
pub trait Provider: std::fmt::Debug + Send + Sync {
    /// What happens, for as long as someone listens. It is meant to be listened to once.
    fn news(&self) -> BoxStream<'static, News>;

    /// The status of files in the folder with this ID, in the same order. `None` where there is
    /// nothing to tell, or nothing certain.
    fn statuses(&self, folder: String, files: Vec<Asked>) -> BoxFuture<'static, Vec<Answer>>;

    /// Looks for changes in the folder, or only at this place in it.
    fn rescan(
        &self,
        folder: String,
        place: Option<String>,
    ) -> BoxFuture<'static, Result<(), Error>>;

    fn pause(&self, folder: String, paused: bool) -> BoxFuture<'static, Result<(), Error>>;

    /// The address of its own page, while it runs.
    fn page(&self) -> Option<String>;
}
