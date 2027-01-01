//! Small pictures of files, shared with other programs through `~/.cache/thumbnails` as the
//! freedesktop.org specification has it.

mod apart;
mod appimage;
mod draw;
mod makers;
mod store;

use std::path::{Path, PathBuf};

use gio::prelude::*;

use crate::Entry;
pub use apart::{DRAW, draw_here};
pub use appimage::TYPE as APPIMAGE;
use makers::Makers;
use store::Store;

/// Colors of a picture, four bytes for each of its pixels.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} × {})", self.width, self.height)
    }
}

/// The sizes the cache has, by the longer side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Size {
    Normal,
    Large,
    ExtraLarge,
}

impl Size {
    /// The smallest that fills `side` pixels.
    pub fn filling(side: f32) -> Self {
        if side <= 128.0 {
            Self::Normal
        } else if side <= 256.0 {
            Self::Large
        } else {
            Self::ExtraLarge
        }
    }

    pub fn side(self) -> u32 {
        match self {
            Self::Normal => 128,
            Self::Large => 256,
            Self::ExtraLarge => 512,
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Large => "large",
            Self::ExtraLarge => "x-large",
        }
    }
}

/// Finds thumbnails, and makes those that are missing.
#[derive(Debug)]
pub struct Thumbnails {
    store: Store,
    makers: Makers,
}

impl Thumbnails {
    /// With the user's cache and the thumbnailers of the system.
    pub fn new() -> Self {
        let mut folders = vec![glib::user_data_dir()];
        folders.extend(glib::system_data_dirs());
        let folders = folders.iter().map(|folder| folder.join("thumbnailers"));
        Self::with(glib::user_cache_dir().join("thumbnails"), folders)
    }

    /// With this cache, and the thumbnailers described in these folders.
    pub fn with(cache: PathBuf, thumbnailers: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            store: Store::new(cache),
            makers: Makers::load(thumbnailers),
        }
    }

    /// Whether there may be a picture of files of this kind.
    pub fn can_show(&self, content_type: &str) -> bool {
        draw::can_draw(content_type)
            || content_type == appimage::TYPE
            || self.makers.find(content_type).is_some()
    }

    /// The picture of a file, `None` if there is none. Blocks, for some seconds with a large
    /// video.
    pub fn get(
        &self,
        entry: &Entry,
        size: Size,
        cancellable: &gio::Cancellable,
    ) -> Option<Picture> {
        let (file, modified) = (entry.destination(), entry.modified?);
        if entry.is_folder() || !self.can_show(&entry.content_type) {
            return None;
        }
        let uri = file.file().uri();
        if let Some(picture) = self.store.find(&uri, modified, size) {
            return Some(picture);
        }
        // From a server the whole file would have to come here first.
        let path = file.path()?;
        if self.store.holds(path) || self.store.has_failed(&uri, modified) {
            return None;
        }
        let made = self.make(path, &entry.content_type, size, cancellable);
        if cancellable.is_cancelled() {
            return None;
        }
        // One that is still being written gets its picture once it is whole.
        if modified_now(path) != Some(modified) {
            return made;
        }
        let saved = match &made {
            Some(picture) => self.store.save(&uri, modified, size, picture),
            None => self.store.save_failure(&uri, modified),
        };
        if let Err(error) = saved {
            tracing::debug!(%error, "a thumbnail was not saved");
        }
        made
    }

    fn make(
        &self,
        path: &Path,
        content_type: &str,
        size: Size,
        cancellable: &gio::Cancellable,
    ) -> Option<Picture> {
        let made = if draw::can_draw(content_type) {
            draw::draw(path, content_type, size.side(), cancellable)
        } else if content_type == appimage::TYPE {
            draw::open(path).and_then(|file| apart::drawing(file, size.side(), cancellable))
        } else {
            let maker = self.makers.find(content_type)?;
            maker.make(path, size.side(), cancellable)
        };
        made.inspect_err(|error| tracing::debug!(%error, file = %path.display(), "no thumbnail"))
            .ok()
    }
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self::new()
    }
}

fn modified_now(path: &Path) -> Option<i64> {
    use std::os::unix::fs::MetadataExt as _;
    Some(path.metadata().ok()?.mtime())
}

/// The picture in a file, no larger than `side`, of the kinds [`is_picture`] tells.
pub fn picture(
    path: &Path,
    content_type: &str,
    side: u32,
    cancellable: &gio::Cancellable,
) -> Result<Picture, String> {
    draw::draw(path, content_type, side, cancellable)
}

/// The picture these bytes stand for, no larger than `side`, whatever its format.
pub fn decode(bytes: &[u8], side: u32) -> Result<Picture, String> {
    draw::decode(bytes, side)
}

/// The width and height of the photo in a file, as it is to be seen. Not for drawings, which
/// have no pixels.
pub fn dimensions(path: &Path, content_type: &str) -> Option<(u32, u32)> {
    draw::dimensions(path, content_type)
}

/// True for photos, drawings and icons that [`picture`] can read.
pub fn is_picture(content_type: &str) -> bool {
    draw::can_draw(content_type)
}

#[cfg(test)]
mod tests;
