//! The columns of the list.

use fubako_core::Entry;
use fubako_core::sort::SortBy;

use super::format;
use super::geometry::BAR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    /// Where a file in the trash was.
    From,
    Size,
    Kind,
    Modified,
}

impl Column {
    pub fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::From => "Original location",
            Self::Size => "Size",
            Self::Kind => "Type",
            Self::Modified => "Modified",
        }
    }

    pub fn sort(self) -> Option<SortBy> {
        match self {
            Self::Name => Some(SortBy::Name),
            Self::From => None,
            Self::Size => Some(SortBy::Size),
            Self::Kind => Some(SortBy::Type),
            Self::Modified => Some(SortBy::Modified),
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Name => 0.0,
            Self::From => 220.0,
            Self::Size => 92.0,
            Self::Kind => 168.0,
            Self::Modified => 156.0,
        }
    }

    /// What it says about `entry`.
    pub fn value(self, entry: &Entry) -> String {
        match self {
            Self::Name => entry.name.clone(),
            Self::From => entry.trashed.as_ref().map_or_else(String::new, |trashed| {
                let folder = trashed.from.parent().unwrap_or(&trashed.from);
                fubako_core::Location::local(folder).display()
            }),
            Self::Size => entry.size.map_or_else(String::new, format::size),
            Self::Kind => format::kind(entry),
            Self::Modified => entry.modified.map_or_else(String::new, format::date),
        }
    }
}

/// The columns that fit into `width`, each with its own; the name takes what the others leave.
pub fn fitting(width: f32, trash: bool) -> Vec<(Column, f32)> {
    const LEAST_NAME: f32 = 220.0;
    let width = width - BAR - 8.0;
    // In the order they are kept when space runs out.
    let mut kept = Vec::new();
    let mut left = width - LEAST_NAME;
    for column in [Column::Size, Column::Modified, Column::From, Column::Kind] {
        let wanted = column != Column::From || trash;
        if wanted && column.width() <= left {
            left -= column.width();
            kept.push(column);
        }
    }
    let order = [Column::From, Column::Size, Column::Kind, Column::Modified];
    let others = order.into_iter().filter(|column| kept.contains(column));
    let taken: f32 = kept.iter().map(|column| column.width()).sum();
    std::iter::once((Column::Name, width - taken))
        .chain(others.map(|column| (column, column.width())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(width: f32, trash: bool) -> Vec<Column> {
        let columns = fitting(width, trash);
        columns.into_iter().map(|(column, _)| column).collect()
    }

    #[test]
    fn a_narrow_list_drops_what_matters_least() {
        use Column::{From, Kind, Modified, Name, Size};
        assert_eq!(shown(900.0, false), [Name, Size, Kind, Modified]);
        assert_eq!(shown(560.0, false), [Name, Size, Modified]);
        assert_eq!(shown(340.0, false), [Name, Size]);
        assert_eq!(shown(200.0, false), [Name]);
        assert_eq!(shown(900.0, true), [Name, From, Size, Kind, Modified]);
    }

    #[test]
    fn the_columns_fill_the_width() {
        for width in [340.0, 700.0, 1400.0] {
            let total: f32 = fitting(width, false).iter().map(|(_, width)| width).sum();
            assert!((total + BAR + 8.0 - width).abs() < 0.01);
        }
    }
}
