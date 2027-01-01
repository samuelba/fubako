//! The columns of the list.

use fubako_core::sort::SortBy;
use fubako_core::{Entry, Location};

use super::folder::Folder;
use super::format;
use super::geometry::BAR;
use crate::storage::views::Columns;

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
    Created,
    Accessed,
    Owner,
    Group,
    Permissions,
    Octal,
}

impl Column {
    /// The one that sorts by this.
    pub fn by(by: SortBy) -> Self {
        match by {
            SortBy::Name => Self::Name,
            SortBy::Size => Self::Size,
            SortBy::Type => Self::Kind,
            SortBy::Modified => Self::Modified,
            SortBy::Created => Self::Created,
            SortBy::Accessed => Self::Accessed,
            SortBy::Owner => Self::Owner,
            SortBy::Group => Self::Group,
            SortBy::Permissions => Self::Permissions,
            SortBy::Octal => Self::Octal,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::From => "Original location",
            Self::Within => "Folder",
            Self::Size => "Size",
            Self::Kind => "Type",
            Self::Modified => "Modified",
            Self::Created => "Created",
            Self::Accessed => "Accessed",
            Self::Owner => "Owner",
            Self::Group => "Group",
            Self::Permissions => "Permissions",
            Self::Octal => "Octal permissions",
        }
    }

    pub fn sort(self) -> Option<SortBy> {
        match self {
            Self::Name => Some(SortBy::Name),
            Self::From | Self::Within => None,
            Self::Size => Some(SortBy::Size),
            Self::Kind => Some(SortBy::Type),
            Self::Modified => Some(SortBy::Modified),
            Self::Created => Some(SortBy::Created),
            Self::Accessed => Some(SortBy::Accessed),
            Self::Owner => Some(SortBy::Owner),
            Self::Group => Some(SortBy::Group),
            Self::Permissions => Some(SortBy::Permissions),
            Self::Octal => Some(SortBy::Octal),
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Name => 0.0,
            Self::From | Self::Within => 220.0,
            Self::Size => 92.0,
            Self::Kind => 168.0,
            Self::Modified | Self::Created | Self::Accessed => 156.0,
            Self::Owner | Self::Group => 104.0,
            Self::Permissions => 112.0,
            Self::Octal => 136.0,
        }
    }

    /// What it says about `entry`, which is in `common` or below, if there is such a folder.
    pub fn value(self, entry: &Entry, common: Option<&Location>) -> String {
        match self {
            Self::Name => entry.title().to_owned(),
            Self::From => entry.trashed.as_ref().map_or_else(String::new, |trashed| {
                let folder = trashed.from.parent().unwrap_or(&trashed.from);
                Location::local(folder).display()
            }),
            Self::Within => within(&entry.location, common),
            Self::Size => entry.size.map_or_else(String::new, format::size),
            Self::Kind => format::kind(entry),
            Self::Modified => entry.modified.map_or_else(String::new, format::date),
            Self::Created => entry.created.map_or_else(String::new, format::date),
            Self::Accessed => entry.accessed.map_or_else(String::new, format::date),
            Self::Owner => entry.owner.as_deref().unwrap_or_default().to_owned(),
            Self::Group => entry.group.as_deref().unwrap_or_default().to_owned(),
            Self::Permissions => entry.mode.map_or_else(String::new, format::permissions),
            Self::Octal => entry.mode.map_or_else(String::new, format::octal),
        }
    }
}

/// The way from the folder `common` to the one that `file` is in, or else all of its path.
fn within(file: &Location, common: Option<&Location>) -> String {
    let Some(folder) = file.parent() else {
        return String::new();
    };
    let folder = folder.display();
    match common.and_then(|common| folder.strip_prefix(&common.display())) {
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
    fitting(width, place, folder.view.columns)
}

/// The columns that fit into `width`, each with its own; the name takes what the others leave.
/// `place` is the one that tells where the files are, or were, and is there beside those `chosen`.
fn fitting(width: f32, place: Option<Column>, chosen: Columns) -> Vec<(Column, f32)> {
    const LEAST_NAME: f32 = 220.0;
    let width = width - BAR - 8.0;
    // In the order they are kept when space runs out.
    let mut kept = Vec::new();
    let mut left = width - LEAST_NAME;
    let found = place.filter(|place| *place == Column::Within);
    let first = [
        found,
        Some(Column::Size),
        Some(Column::Modified),
        place.filter(|_| found.is_none()),
    ];
    // These are only there when they were asked for, so the type, which is wide, gives way to them.
    let asked_for = [
        Column::Created,
        Column::Accessed,
        Column::Owner,
        Column::Group,
        Column::Permissions,
        Column::Octal,
    ];
    let wanted = first.into_iter().flatten().chain(asked_for);
    let wanted = wanted.chain([Column::Kind]);
    for column in wanted.filter(|it| it.sort().is_none_or(|by| chosen.has(by))) {
        if column.width() <= left {
            left -= column.width();
            kept.push(column);
        }
    }
    let order = [Column::From, Column::Within].into_iter();
    let order = order.chain(Columns::ALL.map(Column::by));
    let others = order.filter(|column| kept.contains(column));
    let taken: f32 = kept.iter().map(|column| column.width()).sum();
    std::iter::once((Column::Name, width - taken))
        .chain(others.map(|column| (column, column.width())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(width: f32, place: Option<Column>) -> Vec<Column> {
        shown_of(width, place, Columns::default())
    }

    fn shown_of(width: f32, place: Option<Column>, chosen: Columns) -> Vec<Column> {
        let columns = fitting(width, place, chosen);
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
    fn only_the_columns_chosen_show() {
        use Column::{From, Modified, Name, Owner, Permissions, Size};
        let chosen = Columns::default()
            .toggled(SortBy::Type)
            .toggled(SortBy::Permissions)
            .toggled(SortBy::Owner);
        let all = [Name, Size, Modified, Owner, Permissions];
        assert_eq!(shown_of(900.0, None, chosen), all);
        assert_eq!(shown_of(340.0, None, chosen), [Name, Size]);
        let none = Columns::from(Vec::new());
        assert_eq!(shown_of(900.0, None, none), [Name]);
        assert_eq!(shown_of(900.0, Some(From), none), [Name, From]);
    }

    #[test]
    fn a_column_asked_for_goes_before_the_type() {
        use Column::{Modified, Name, Owner, Size};
        let chosen = Columns::default().toggled(SortBy::Owner);
        assert_eq!(shown_of(720.0, None, chosen), [Name, Size, Modified, Owner]);
    }

    #[test]
    fn each_column_is_known_by_what_it_sorts_by() {
        for by in Columns::ALL.into_iter().chain([SortBy::Name]) {
            assert_eq!(Column::by(by).sort(), Some(by));
        }
    }

    #[test]
    fn files_found_say_where_they_are_below_the_folder() {
        let at = |path: &str| Location::local(path);
        assert_eq!(within(&at("/a/b/c/x"), Some(&at("/a"))), "b/c");
        assert_eq!(within(&at("/a/x"), Some(&at("/a"))), "");
        assert_eq!(within(&at("/b/x"), Some(&at("/"))), "b");
        assert_eq!(within(&at("/a/b/x"), None), "/a/b");
        let remote = |uri| Location::from_uri(uri).unwrap();
        let found = remote("smb://nas/files/my%20own/x");
        assert_eq!(within(&found, Some(&remote("smb://nas/files"))), "my own");
    }

    #[test]
    fn the_columns_fill_the_width() {
        for width in [340.0, 700.0, 1400.0] {
            let total: f32 = fitting(width, None, Columns::default())
                .iter()
                .map(|(_, width)| width)
                .sum();
            assert!((total + BAR + 8.0 - width).abs() < 0.01);
        }
    }
}
