//! New names for many files at once.

use std::collections::{HashMap, HashSet};

use crate::entry::split_extension;
use crate::ops::names;
use crate::{Entry, Location};

/// Stands for the old name in a pattern.
pub const NAME: &str = "{name}";
/// Stands for a number that counts the files.
pub const NUMBER: &str = "{n}";

/// How the new names come from the old ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// Puts other text in place of some, also in the extension if so wished.
    Replace {
        find: String,
        with: String,
        extension: bool,
    },
    /// Names all files alike, with [`NAME`] and [`NUMBER`] filled in. The extensions stay.
    Pattern { text: String, start: u64 },
}

impl Rule {
    /// The new name of the file with this `index` among `count`.
    fn name(&self, file: &File, index: usize, count: usize) -> String {
        let (stem, extension) = if file.folder {
            (file.name.as_str(), "")
        } else {
            split_extension(&file.name)
        };
        match self {
            Self::Replace { find, .. } if find.is_empty() => file.name.clone(),
            Self::Replace {
                find,
                with,
                extension: true,
            } => file.name.replace(find, with),
            Self::Replace { find, with, .. } => {
                format!("{}{extension}", stem.replace(find, with))
            }
            Self::Pattern { text, start } => {
                let number = |index: usize| start.saturating_add(index as u64);
                // All are as wide as the last, so that they sort as they count.
                let width = number(count.saturating_sub(1)).to_string().len();
                let number = format!("{:0width$}", number(index));
                // The old name goes in last, as it could have a `{n}` in it.
                let parts: Vec<String> = text
                    .split(NAME)
                    .map(|part| part.replace(NUMBER, &number))
                    .collect();
                format!("{}{extension}", parts.join(stem))
            }
        }
    }
}

/// A file that is to get another name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub location: Location,
    pub name: String,
    folder: bool,
    /// Its name is no text, so that some of it would get lost in a new one.
    garbled: bool,
}

impl From<&Entry> for File {
    fn from(entry: &Entry) -> Self {
        Self {
            location: entry.location.clone(),
            name: entry.name.clone(),
            folder: entry.is_folder(),
            garbled: entry
                .location
                .file_name()
                .is_some_and(|name| name.to_str().is_none()),
        }
    }
}

/// A new name, and why it cannot be, if so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub objection: Option<&'static str>,
}

/// The names of files that stay, by the folder they are in.
pub type Taken = HashSet<(Option<Location>, String)>;

/// The new names of `files` by `rule`.
pub fn names(files: &[File], rule: &Rule, taken: &Taken) -> Vec<Named> {
    let places: Vec<(Option<Location>, String)> = files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let name = rule.name(file, index, files.len());
            (file.location.parent(), name)
        })
        .collect();
    let mut wanted: HashMap<&(Option<Location>, String), usize> = HashMap::new();
    for place in &places {
        *wanted.entry(place).or_default() += 1;
    }
    let objections: Vec<Option<&'static str>> = files
        .iter()
        .zip(&places)
        .map(|(file, place)| {
            if wanted[place] > 1 {
                return Some("Several files would get this name");
            }
            if place.1 == file.name {
                return None;
            }
            if file.garbled {
                return Some("Its name has unreadable characters: rename it on its own");
            }
            names::objection(&place.1).or_else(|| {
                let there = taken.contains(place);
                there.then_some("Something with that name already exists")
            })
        })
        .collect();
    places
        .into_iter()
        .zip(objections)
        .map(|((_, name), objection)| Named { name, objection })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<File> {
        let folder = Location::local("/x");
        let file = |name: &&str| File {
            location: folder.join(name.trim_end_matches('/')),
            name: name.trim_end_matches('/').to_owned(),
            folder: name.ends_with('/'),
            garbled: false,
        };
        names.iter().map(file).collect()
    }

    fn new(old: &[&str], rule: &Rule) -> Vec<String> {
        let named = names(&files(old), rule, &Taken::new());
        named.into_iter().map(|named| named.name).collect()
    }

    fn replace(find: &str, with: &str, extension: bool) -> Rule {
        Rule::Replace {
            find: find.to_owned(),
            with: with.to_owned(),
            extension,
        }
    }

    fn pattern(text: &str, start: u64) -> Rule {
        Rule::Pattern {
            text: text.to_owned(),
            start,
        }
    }

    #[test]
    fn text_is_replaced_and_extensions_stay_unless_asked_for() {
        let old = ["a txt.txt", "b.txt", "c.txt/"];
        assert_eq!(
            new(&old, &replace("txt", "md", false)),
            ["a md.txt", "b.txt", "c.md"]
        );
        assert_eq!(
            new(&old, &replace("txt", "md", true)),
            ["a md.md", "b.md", "c.md"]
        );
        assert_eq!(
            new(&old, &replace("", "md", true)),
            ["a txt.txt", "b.txt", "c.txt"]
        );
    }

    #[test]
    fn names_that_are_no_text_are_left_alone() {
        use std::os::unix::ffi::OsStrExt as _;
        let folder = tempfile::tempdir().unwrap();
        let path = folder
            .path()
            .join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
        std::fs::write(&path, "").unwrap();
        let entry = crate::list::entry(&Location::local(path), &gio::Cancellable::new()).unwrap();
        let named = |rule: &Rule| names(&[File::from(&entry)], rule, &Taken::new());
        assert!(named(&pattern("{name} {n}", 1))[0].objection.is_some());
        assert_eq!(
            named(&replace("x", "y", false))[0].objection,
            None,
            "it stays"
        );
    }

    #[test]
    fn numbers_are_all_as_wide_as_the_last() {
        let old = ["x.jpg", "{n}.tar.gz", "z"];
        assert_eq!(
            new(&old, &pattern("Trip {n}", 9)),
            ["Trip 09.jpg", "Trip 10.tar.gz", "Trip 11"]
        );
        assert_eq!(
            new(&old, &pattern("{n}-{name}", 1)),
            ["1-x.jpg", "2-{n}.tar.gz", "3-z"]
        );
        assert_eq!(
            new(&["a"], &pattern("{n}", u64::MAX)),
            [u64::MAX.to_string()]
        );
    }

    #[test]
    fn names_that_cannot_be_say_why() {
        let objections = |old: &[&str], rule: &Rule| -> Vec<bool> {
            let taken = Taken::from([(Some(Location::local("/x")), "there.txt".to_owned())]);
            let named = names(&files(old), rule, &taken);
            named
                .iter()
                .map(|named| named.objection.is_some())
                .collect()
        };
        assert_eq!(objections(&["a", "b"], &pattern("same", 1)), [true, true]);
        assert_eq!(
            objections(&["a.x", "b.y"], &pattern("same", 1)),
            [false, false]
        );
        assert_eq!(
            objections(&["here.txt", "b"], &replace("here", "there", false)),
            [true, false]
        );
        assert_eq!(
            objections(&["a", "b"], &replace("a", "/", false)),
            [true, false]
        );
        assert_eq!(
            objections(&["a", "b"], &replace("a", "b", false)),
            [true, true]
        );
        // What moves away is not in the way.
        assert_eq!(objections(&["1", "2"], &pattern("{n}", 2)), [false, false]);
    }
}
