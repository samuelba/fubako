//! The bookmarks shared with GTK's file managers and dialogs: `~/.config/gtk-3.0/bookmarks`,
//! a URI and perhaps a name a line.

use std::path::{Path, PathBuf};

use crate::{Location, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub location: Location,
    /// The name given to it; without one it goes by its folder's.
    pub name: Option<String>,
}

impl Bookmark {
    pub fn new(location: Location) -> Self {
        Self {
            location,
            name: None,
        }
    }

    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.location.label())
    }

    fn read(line: &[u8]) -> Option<Self> {
        let line = std::str::from_utf8(line).ok()?.trim_end();
        let (uri, name) = match line.split_once(' ') {
            Some((uri, name)) => (uri, Some(name.trim()).filter(|name| !name.is_empty())),
            None => (line, None),
        };
        Some(Self {
            location: Location::from_uri(uri)?,
            name: name.map(str::to_owned),
        })
    }
}

pub fn path() -> PathBuf {
    glib::user_config_dir().join("gtk-3.0/bookmarks")
}

pub fn load(path: &Path) -> Result<Vec<Bookmark>> {
    let file = read(path)?;
    Ok(lines(&file).filter_map(Bookmark::read).collect())
}

/// Bookmarks `location`, or takes its bookmark away. True if it is bookmarked now. All other
/// lines stay as they are, also those that make no sense here.
pub fn toggle(path: &Path, location: &Location) -> Result<bool> {
    let file = read(path)?;
    let about = |line: &&[u8]| Bookmark::read(line).is_some_and(|it| it.location == *location);
    let mut left: Vec<u8> = lines(&file)
        .filter(|line| !about(line))
        .flatten()
        .copied()
        .collect();
    let added = !lines(&file).any(|line| about(&line));
    if added {
        if left.last().is_some_and(|last| *last != b'\n') {
            left.push(b'\n');
        }
        left.extend_from_slice(location.uri().as_bytes());
        left.push(b'\n');
    }
    crate::replace::write(path, left)?;
    Ok(added)
}

/// Puts the bookmarks of the folders in `order` in that order, in the lines they have now. All
/// other lines stay where they are: which bookmarks Nemo shows as places goes by their line.
pub fn arrange(path: &Path, order: &[Location]) -> Result<()> {
    let file = read(path)?;
    let mut all: Vec<Vec<u8>> = lines(&file).map(<[u8]>::to_vec).collect();
    if let Some(last) = all.last_mut().filter(|line| !line.ends_with(b"\n")) {
        last.push(b'\n');
    }
    let rank = |line: &Vec<u8>| {
        let bookmark = Bookmark::read(line)?;
        order.iter().position(|it| *it == bookmark.location)
    };
    let places: Vec<usize> = (0..all.len())
        .filter(|line| rank(&all[*line]).is_some())
        .collect();
    let mut sorted: Vec<_> = places.iter().map(|line| all[*line].clone()).collect();
    sorted.sort_by_key(rank);
    for (place, line) in places.into_iter().zip(sorted) {
        all[place] = line;
    }
    Ok(crate::replace::write(path, all.concat())?)
}

/// No file means no bookmarks yet. Any other failure must not look the same, or the next change
/// would write over the bookmarks there are.
fn read(path: &Path) -> Result<Vec<u8>> {
    match std::fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        read => Ok(read?),
    }
}

fn lines(file: &[u8]) -> impl Iterator<Item = &[u8]> {
    file.split_inclusive(|byte| *byte == b'\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &[u8] = b"file:///home/me/My%20Files\nfile:///srv/x Work stuff\n\
                          /not/a/uri\nfile:///caf\xe9 Latin\nsmb://nas/photos Photos";

    #[test]
    fn a_change_leaves_every_other_line_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("bookmarks");
        std::fs::write(&path, FILE).unwrap();
        let labels: Vec<_> = load(&path).unwrap().iter().map(Bookmark::label).collect();
        assert_eq!(labels, ["My Files", "Work stuff", "Photos"]);

        let new = Location::local("/a b");
        assert_eq!(toggle(&path, &new), Ok(true));
        let added = [FILE, b"\nfile:///a%20b\n"].concat();
        assert_eq!(std::fs::read(&path).unwrap(), added);
        assert_eq!(toggle(&path, &new), Ok(false));
        assert_eq!(std::fs::read(&path).unwrap(), [FILE, b"\n"].concat());
    }

    #[test]
    fn another_order_uses_the_same_lines() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("bookmarks");
        std::fs::write(&path, FILE).unwrap();
        let photos = Location::from_uri("smb://nas/photos").unwrap();
        let order = [photos, Location::local("/gone"), Location::local("/srv/x")];
        arrange(&path, &order).unwrap();
        let expected = b"file:///home/me/My%20Files\nsmb://nas/photos Photos\n\
                         /not/a/uri\nfile:///caf\xe9 Latin\nfile:///srv/x Work stuff\n";
        assert_eq!(std::fs::read(&path).unwrap(), expected);
    }

    #[test]
    fn bookmarks_that_cannot_be_read_are_not_written_over() {
        let folder = tempfile::tempdir().unwrap();
        assert!(load(folder.path()).is_err());
        assert!(toggle(folder.path(), &Location::local("/x")).is_err());
        assert!(arrange(folder.path(), &[]).is_err());
    }

    #[test]
    fn no_file_means_no_bookmarks_yet() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("gtk-3.0/bookmarks");
        assert_eq!(load(&path), Ok(Vec::new()));
        toggle(&path, &Location::local("/x")).unwrap();
        assert_eq!(load(&path).unwrap().len(), 1);
    }
}
