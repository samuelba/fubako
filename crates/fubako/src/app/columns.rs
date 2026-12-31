//! The columns of the list.

use fubako_core::sort::SortBy;
use fubako_core::{Entry, Location};

use super::folder::Folder;
use super::format;
use super::geometry::BAR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    /// Where a file in the trash was.
    From,
    /// Where a file found is, below the folder that was searched.
    Within,
    Size,
    Kind,
    Modified,
}

impl Column {
    pub fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::From => "Original location",
            Self::Within => "Folder",
            Self::Size => "Size",
            Self::Kind => "Type",
            Self::Modified => "Modified",
        }
    }

    pub fn sort(self) -> Option<SortBy> {
        match self {
            Self::Name => Some(SortBy::Name),
            Self::From | Self::Within => None,
            Self::Size => Some(SortBy::Size),
            Self::Kind => Some(SortBy::Type),
            Self::Modified => Some(SortBy::Modified),
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Name => 0.0,
            Self::From | Self::Within => 220.0,
            Self::Size => 92.0,
            Self::Kind => 168.0,
            Self::Modified => 156.0,
        }
    }

    /// What it says about `entry`, which is `here` or below.
    pub fn value(self, entry: &Entry, here: &Location) -> String {
        match self {
            Self::Name => entry.name.clone(),
            Self::From => entry.trashed.as_ref().map_or_else(String::new, |trashed| {
                let folder = trashed.from.parent().unwrap_or(&trashed.from);
                Location::local(folder).display()
            }),
            Self::Within => within(&entry.location, here),
            Self::Size => entry.size.map_or_else(String::new, format::size),
            Self::Kind => format::kind(entry),
            Self::Modified => entry.modified.map_or_else(String::new, format::date),
        }
    }
}

/// The way from `here` to the folder that `file` is in; nothing if that is `here`, and all of it
/// if that is elsewhere.
fn within(file: &Location, here: &Location) -> String {
    let Some(folder) = file.parent() else {
        return String::new();
    };
    let (folder, here) = (folder.display(), here.display());
    match folder.strip_prefix(&here) {
        Some(below) => below.trim_start_matches('/').to_owned(),
        None => folder,
    }
}

/// The columns for the files of `folder` that fit into `width`.
pub fn of(folder: &Folder, width: f32) -> Vec<(Column, f32)> {
    let place = if folder.location.is_trash() {
        Some(Column::From)
    } else {
        folder.gathers().then_some(Column::Within)
    };
    fitting(width, place)
}

/// The columns that fit into `width`, each with its own; the name takes what the others leave.
/// `place` is the one that tells where the files are, or were.
fn fitting(width: f32, place: Option<Column>) -> Vec<(Column, f32)> {
    const LEAST_NAME: f32 = 220.0;
    let width = width - BAR - 8.0;
    // In the order they are kept when space runs out.
    let mut kept = Vec::new();
    let mut left = width - LEAST_NAME;
    let found = place.filter(|place| *place == Column::Within);
    let others = [Some(Column::Size), Some(Column::Modified)];
    let last = [place.filter(|_| found.is_none()), Some(Column::Kind)];
    let wanted = std::iter::once(found).chain(others).chain(last).flatten();
    for column in wanted {
        if column.width() <= left {
            left -= column.width();
            kept.push(column);
        }
    }
    let order = [
        Column::From,
        Column::Within,
        Column::Size,
        Column::Kind,
        Column::Modified,
    ];
    let others = order.into_iter().filter(|column| kept.contains(column));
    let taken: f32 = kept.iter().map(|column| column.width()).sum();
    std::iter::once((Column::Name, width - taken))
        .chain(others.map(|column| (column, column.width())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(width: f32, place: Option<Column>) -> Vec<Column> {
        let columns = fitting(width, place);
        columns.into_iter().map(|(column, _)| column).collect()
    }

    #[test]
    fn a_narrow_list_drops_what_matters_least() {
        use Column::{From, Kind, Modified, Name, Size, Within};
        assert_eq!(shown(900.0, None), [Name, Size, Kind, Modified]);
        assert_eq!(shown(560.0, None), [Name, Size, Modified]);
        assert_eq!(shown(340.0, None), [Name, Size]);
        assert_eq!(shown(200.0, None), [Name]);
        let trash = [Name, From, Size, Kind, Modified];
        assert_eq!(shown(900.0, Some(From)), trash);
        assert_eq!(shown(560.0, Some(From)), [Name, Size, Modified]);
        assert_eq!(shown(560.0, Some(Within)), [Name, Within, Size]);
    }

    #[test]
    fn files_found_say_where_they_are_below_the_folder() {
        let at = |path: &str| Location::local(path);
        assert_eq!(within(&at("/a/b/c/x"), &at("/a")), "b/c");
        assert_eq!(within(&at("/a/x"), &at("/a")), "");
        assert_eq!(within(&at("/b/x"), &at("/")), "b");
        let favorites = Location::from_uri("favorites:///").unwrap();
        assert_eq!(within(&at("/a/b/x"), &favorites), "/a/b");
        let remote = |uri| Location::from_uri(uri).unwrap();
        let found = remote("smb://nas/files/my%20own/x");
        assert_eq!(within(&found, &remote("smb://nas/files")), "my own");
    }

    #[test]
    fn the_columns_fill_the_width() {
        for width in [340.0, 700.0, 1400.0] {
            let total: f32 = fitting(width, None).iter().map(|(_, width)| width).sum();
            assert!((total + BAR + 8.0 - width).abs() < 0.01);
        }
    }
}
