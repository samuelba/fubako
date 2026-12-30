//! Looks into files, off the window's thread.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fubako_archive::{Error, Item, Kind, Progress, Watch};
use fubako_core::content::{audio, color, text};
use fubako_core::entry::plain;
use fubako_core::thumbs::{self, Size, Thumbnails};
use fubako_core::{Entry, details};
use gio::prelude::*;
use iced::widget::markdown;

use super::{Content, Listing, Row};
use crate::app::thumbs::Thumb;

/// How much of a text is read, in bytes, and how many lines of it are shown.
const MOST_TEXT: usize = 64 * 1024;
const MOST_LINES: usize = 1000;
/// The largest photo that is fetched from a server, in bytes.
const MOST_FETCHED: u64 = 24 << 20;
/// The rows shown of an archive.
const MOST_ROWS: usize = 400;
/// How long an archive may take. Some have to be unpacked to know what is in them.
const PATIENCE: Duration = Duration::from_secs(8);
/// The least time between two reports of how much is in a folder.
const PAUSE: Duration = Duration::from_millis(120);

pub struct Look {
    pub dark: bool,
    /// The longer side of a picture, in pixels.
    pub side: u32,
    pub thumbnails: Option<Arc<Thumbnails>>,
    pub cancellable: gio::Cancellable,
}

impl Look {
    /// Tells what is in the file, several times if it takes long.
    pub fn into(self, entry: &Entry, mut told: impl FnMut(Content)) {
        if entry.is_folder() {
            self.count(entry, told);
        } else {
            told(self.file(entry));
        }
    }

    fn count(&self, folder: &Entry, mut told: impl FnMut(Content)) {
        let mut last = Instant::now();
        let folder = [folder.destination().clone()];
        let amount = details::measure(&folder, &self.cancellable, |amount| {
            if last.elapsed() >= PAUSE {
                last = Instant::now();
                told(Content::Folder(amount, false));
            }
        });
        match amount {
            Ok(amount) => told(Content::Folder(amount, true)),
            Err(error) => told(Content::Failed(error.to_string())),
        }
    }

    fn file(&self, entry: &Entry) -> Content {
        let kind = entry.content_type.as_ref();
        if entry.link.as_ref().is_some_and(|link| link.broken) {
            return Content::Nothing;
        }
        if thumbs::is_picture(kind) {
            return self.photo(entry);
        }
        if kind.starts_with("audio/")
            && let Some(path) = entry.destination().path()
            && let Ok(mut audio) = audio::read(path, self.side)
        {
            let cover = audio.cover.take();
            let cover = cover.map(|cover| Thumb::new(cover, self.side));
            return Content::Audio(Box::new(audio), cover);
        }
        if text::is_text(kind) {
            return self.text(entry);
        }
        if let Some(thumb) = self.thumbnail(entry) {
            return Content::Picture(thumb, None);
        }
        if fubako_archive::is_archive(&entry.name)
            && let Some(path) = entry.destination().path()
        {
            return self.archive(path);
        }
        Content::Nothing
    }

    fn thumbnail(&self, entry: &Entry) -> Option<Thumb> {
        #[allow(clippy::cast_precision_loss)] // at most some thousands
        let size = Size::filling(self.side as f32);
        let maker = self.thumbnails.as_ref()?;
        let picture = maker.get(entry, size, &self.cancellable)?;
        Some(Thumb::new(picture, size.side()))
    }

    fn photo(&self, entry: &Entry) -> Content {
        let (file, kind) = (entry.destination(), entry.content_type.as_ref());
        let (picture, dimensions) = if let Some(path) = file.path() {
            let dimensions = thumbs::dimensions(path, kind);
            (
                thumbs::picture(path, kind, self.side, &self.cancellable),
                dimensions,
            )
        } else if entry.size.is_some_and(|size| size <= MOST_FETCHED) {
            let bytes = file.file().load_contents(Some(&self.cancellable));
            let bytes = bytes.map_err(|error| error.to_string());
            let decoded = bytes.and_then(|(bytes, _)| thumbs::decode(&bytes, self.side));
            (decoded, None)
        } else {
            (Err("The picture is too large to fetch".to_owned()), None)
        };
        match (picture, self.thumbnail(entry)) {
            (Ok(picture), _) => Content::Picture(Thumb::new(picture, self.side), dimensions),
            (Err(_), Some(thumb)) => Content::Picture(thumb, dimensions),
            (Err(error), None) => {
                tracing::debug!(%error, file = %file.display(), "no preview");
                Content::Failed("The picture cannot be read".to_owned())
            }
        }
    }

    fn text(&self, entry: &Entry) -> Content {
        let read = text::read(entry.destination(), MOST_TEXT, &self.cancellable);
        let text::Text { text, whole } = match read {
            Ok(text) => text,
            Err(error) => return Content::Failed(error.to_string()),
        };
        let end = text.match_indices('\n').nth(MOST_LINES - 1);
        let end = end.map_or(text.len(), |(at, _)| at + 1);
        let whole = whole && end == text.len();
        let text = &text[..end];
        if entry.content_type.as_ref() == "text/markdown" {
            return Content::Markdown {
                items: markdown::parse(text).collect(),
                whole,
            };
        }
        Content::Text {
            pieces: color::color(text, &entry.name, self.dark),
            whole,
        }
    }

    fn archive(&self, path: &Path) -> Content {
        let mut patience = Patience {
            end: Instant::now() + PATIENCE,
            cancellable: self.cancellable.clone(),
        };
        match fubako_archive::list(path, None, &mut patience) {
            Ok(items) => Content::Archive(listing(items)),
            Err(Error::Cancelled) => {
                Content::Failed("It takes too long to look into this archive".to_owned())
            }
            Err(Error::Password { .. }) => {
                Content::Failed("What is in it is locked with a password".to_owned())
            }
            Err(error) => Content::Failed(error.to_string()),
        }
    }
}

/// Waits for an archive only so long.
struct Patience {
    end: Instant,
    cancellable: gio::Cancellable,
}

impl Watch for Patience {
    fn progress(&mut self, _: &Progress) {}

    fn is_cancelled(&self) -> bool {
        self.cancellable.is_cancelled() || Instant::now() > self.end
    }
}

/// The items as a tree, with the folders that are only part of a path.
pub fn listing(mut items: Vec<Item>) -> Listing {
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut listing = Listing::default();
    let mut folders = HashSet::new();
    let push = |rows: &mut Vec<Row>, depth, name: &std::ffi::OsStr, folder, size| {
        if rows.len() < MOST_ROWS {
            let name = plain(&name.to_string_lossy()).into_owned();
            rows.push(Row {
                depth,
                name,
                folder,
                size,
            });
        }
    };
    for item in items {
        let names: Vec<_> = item
            .path
            .components()
            .filter_map(|part| match part {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect();
        let is_folder = item.kind == Kind::Folder;
        let above = if is_folder {
            names.len()
        } else {
            names.len().saturating_sub(1)
        };
        let mut path = PathBuf::new();
        for (depth, name) in names[..above].iter().enumerate() {
            path.push(name);
            if folders.insert(path.clone()) {
                push(&mut listing.rows, depth, name, true, 0);
            }
        }
        if let (false, Some(name)) = (is_folder, names.last()) {
            push(&mut listing.rows, above, name, false, item.size);
            listing.files += 1;
            listing.bytes = listing.bytes.saturating_add(item.size);
        }
    }
    listing
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use fubako_core::{Location, list};

    use super::*;

    fn look(path: &Path) -> Vec<Content> {
        let cancellable = gio::Cancellable::new();
        let entry = list::entry(&Location::local(path), &cancellable).unwrap();
        let look = Look {
            dark: true,
            side: 256,
            thumbnails: None,
            cancellable,
        };
        let mut found = Vec::new();
        look.into(&entry, |content| found.push(content));
        found
    }

    #[test]
    fn every_kind_of_file_shows_what_is_in_it() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::write(at("a.rs"), "fn a() {}\n".repeat(MOST_LINES + 1)).unwrap();
        let [Content::Text { pieces, whole }] = &look(&at("a.rs"))[..] else {
            panic!("no text");
        };
        let lines: usize = pieces.iter().map(|it| it.text.matches('\n').count()).sum();
        assert_eq!((lines, *whole), (MOST_LINES, false));

        fs::write(at("b.md"), "# Title\n").unwrap();
        let found = look(&at("b.md"));
        assert!(
            matches!(&found[..], [Content::Markdown { items, whole: true }] if items.len() == 1)
        );

        fs::write(at("c.ppm"), "P3 1 1 255 1 2 3").unwrap();
        assert!(matches!(
            &look(&at("c.ppm"))[..],
            [Content::Picture(_, Some((1, 1)))]
        ));

        fs::write(at("d.png"), "no picture").unwrap();
        assert!(matches!(&look(&at("d.png"))[..], [Content::Failed(_)]));

        symlink("nowhere", at("e")).unwrap();
        assert!(matches!(&look(&at("e"))[..], [Content::Nothing]));

        fs::create_dir(at("f")).unwrap();
        fs::write(at("f/g"), "12345").unwrap();
        let found = look(&at("f"));
        let Some(Content::Folder(amount, true)) = found.last() else {
            panic!("not counted");
        };
        assert_eq!((amount.files, amount.bytes), (1, 5));
    }

    #[test]
    fn an_archive_is_listed_until_patience_ends() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::create_dir(at("a")).unwrap();
        fs::write(at("a/b"), "12345").unwrap();
        let mut patience = Patience {
            end: Instant::now() + PATIENCE,
            cancellable: gio::Cancellable::new(),
        };
        let kind = fubako_archive::New::Tar(None);
        let made = fubako_archive::compress(
            &[at("a")],
            folder.path(),
            "a".as_ref(),
            kind,
            None,
            &mut patience,
        );
        let [Content::Archive(listing)] = &look(&made.unwrap().path)[..] else {
            panic!("not listed");
        };
        assert_eq!((listing.rows.len(), listing.bytes), (2, 5));
        patience.end = Instant::now();
        assert!(patience.is_cancelled());
    }
}
