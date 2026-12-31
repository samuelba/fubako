//! The order of a view.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::Entry;
use crate::fold::natural;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortBy {
    #[default]
    Name,
    Size,
    Type,
    Modified,
    Created,
    Accessed,
    Owner,
    Group,
    Permissions,
    /// The permissions too, for the column that has them as a number.
    Octal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub by: SortBy,
    pub reversed: bool,
    pub folders_first: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            by: SortBy::Name,
            reversed: false,
            folders_first: true,
        }
    }
}

impl Sort {
    /// Sorts by `by`, or the other way round when it already does. Sizes and dates start with
    /// the largest and latest.
    #[must_use]
    pub fn toggled(self, by: SortBy) -> Self {
        Self {
            reversed: if self.by == by {
                !self.reversed
            } else {
                matches!(
                    by,
                    SortBy::Size | SortBy::Modified | SortBy::Created | SortBy::Accessed
                )
            },
            by,
            ..self
        }
    }

    pub fn compare(self, a: &Entry, b: &Entry) -> Ordering {
        let folders = if self.folders_first {
            b.is_folder().cmp(&a.is_folder())
        } else {
            Ordering::Equal
        };
        let names = || natural(bare(&a.folded), bare(&b.folded)).then_with(|| a.name.cmp(&b.name));
        let order = match self.by {
            SortBy::Name => names(),
            SortBy::Size => a.size.cmp(&b.size).then_with(names),
            SortBy::Type => a.content_type.cmp(&b.content_type).then_with(names),
            SortBy::Modified => a.modified.cmp(&b.modified).then_with(names),
            SortBy::Created => a.created.cmp(&b.created).then_with(names),
            SortBy::Accessed => a.accessed.cmp(&b.accessed).then_with(names),
            SortBy::Owner => a.owner.cmp(&b.owner).then_with(names),
            SortBy::Group => a.group.cmp(&b.group).then_with(names),
            SortBy::Permissions | SortBy::Octal => a.mode.cmp(&b.mode).then_with(names),
        };
        folders.then(if self.reversed {
            order.reverse()
        } else {
            order
        })
    }

    pub fn apply(self, entries: &mut [Entry]) {
        entries.sort_by(|a, b| self.compare(a, b));
    }
}

/// The dot of a hidden file does not count for its place.
fn bare(name: &str) -> &str {
    name.trim_start_matches('.')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::entry::tests::entry;

    fn names(sort: Sort, entries: &[Entry]) -> Vec<String> {
        let mut entries = entries.to_vec();
        sort.apply(&mut entries);
        entries.into_iter().map(|entry| entry.name).collect()
    }

    fn sample() -> Vec<Entry> {
        let mut large = entry("b.txt", Kind::File);
        (large.size, large.modified) = (Some(10), Some(1));
        let mut small = entry("A10.txt", Kind::File);
        (small.size, small.modified) = (Some(1), Some(3));
        let mut hidden = entry(".a2.txt", Kind::File);
        (hidden.size, hidden.modified) = (Some(5), Some(2));
        vec![large, small, hidden, entry("z", Kind::Folder)]
    }

    #[test]
    fn folders_lead_whichever_way_the_rest_goes() {
        let sort = Sort::default();
        assert_eq!(names(sort, &sample()), ["z", ".a2.txt", "A10.txt", "b.txt"]);
        let reversed = Sort {
            reversed: true,
            ..sort
        };
        assert_eq!(
            names(reversed, &sample()),
            ["z", "b.txt", "A10.txt", ".a2.txt"]
        );
        let mixed = Sort {
            folders_first: false,
            ..sort
        };
        assert_eq!(
            names(mixed, &sample()),
            [".a2.txt", "A10.txt", "b.txt", "z"]
        );
    }

    #[test]
    fn a_new_column_starts_with_the_largest_or_latest() {
        let by_size = Sort::default().toggled(SortBy::Size);
        assert_eq!(
            names(by_size, &sample()),
            ["z", "b.txt", ".a2.txt", "A10.txt"]
        );
        let turned = by_size.toggled(SortBy::Size);
        assert_eq!(
            names(turned, &sample()),
            ["z", "A10.txt", ".a2.txt", "b.txt"]
        );
        let by_date = Sort::default().toggled(SortBy::Modified);
        assert_eq!(
            names(by_date, &sample()),
            ["z", "A10.txt", ".a2.txt", "b.txt"]
        );
        assert!(!by_date.toggled(SortBy::Name).reversed);
    }

    #[test]
    fn files_of_the_same_owner_go_by_name() {
        let owned = |name: &str, owner: &str, accessed| {
            let mut entry = entry(name, Kind::File);
            (entry.owner, entry.accessed) = (Some(owner.into()), Some(accessed));
            entry
        };
        let files = [
            owned("c", "ada", 1),
            owned("b", "root", 3),
            owned("a", "ada", 2),
        ];
        let by = |by| names(Sort::default().toggled(by), &files);
        assert_eq!(by(SortBy::Owner), ["a", "c", "b"]);
        assert_eq!(by(SortBy::Accessed), ["b", "a", "c"]);
    }
}
