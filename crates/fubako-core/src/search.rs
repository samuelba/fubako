//! Finding files by name in a folder and everything below it.

use std::collections::VecDeque;
use std::path::Path;
use std::time::{Duration, Instant};

use gio::prelude::CancellableExt as _;

use crate::fold::fold;
use crate::{Entry, Error, Location, Result, list};

/// The most files found. Nobody looks through more, and they take memory.
pub const MOST: usize = 5000;
/// How often what was found is told.
const PAUSE: Duration = Duration::from_millis(100);
/// Folders of the system that hold no files, but many names, and the one that shows those of
/// servers and phones, which are slow and have places of their own.
const NO_FILES: [&str; 4] = ["/proc", "/sys", "/dev", "/run/user"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Text {
    /// Each is somewhere in the name.
    Words(Vec<String>),
    /// The whole name is like this, with `*` and `?` in it.
    Pattern(String),
}

/// What the names must be like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    text: Text,
    /// Hidden files count, and what is in hidden folders.
    hidden: bool,
}

impl Query {
    /// `None` if there is nothing to look for.
    pub fn new(text: &str, hidden: bool) -> Option<Self> {
        let text = fold(text);
        let text = if text.contains(['*', '?']) {
            Text::Pattern(text.trim().to_owned())
        } else {
            let words: Vec<String> = text.split_whitespace().map(Into::into).collect();
            if words.is_empty() {
                return None;
            }
            Text::Words(words)
        };
        Some(Self { text, hidden })
    }

    /// Whether a [folded](fold) name is one that is looked for.
    fn fits(&self, name: &str) -> bool {
        match &self.text {
            Text::Words(words) => words.iter().all(|word| name.contains(word.as_str())),
            Text::Pattern(pattern) => is_like(name, pattern),
        }
    }

    fn finds(&self, entry: &Entry) -> bool {
        self.fits(&entry.folded) || self.fits(&entry.folded_name())
    }
}

/// Whether all of `name` is like `pattern`, where `*` stands for any text and `?` for a letter.
fn is_like(name: &str, pattern: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    let (mut at, mut next) = (0, 0);
    // The last `*`, and where in the name what follows it was last tried.
    let mut star: Option<(usize, usize)> = None;
    while at < name.len() {
        match pattern.get(next) {
            Some('*') => {
                star = Some((next, at));
                next += 1;
            }
            Some(letter) if *letter == '?' || *letter == name[at] => {
                at += 1;
                next += 1;
            }
            _ => {
                let Some((place, tried)) = star else {
                    return false;
                };
                star = Some((place, tried + 1));
                at = tried + 1;
                next = place + 1;
            }
        }
    }
    pattern[next..].iter().all(|letter| *letter == '*')
}

/// How a search ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Folders that could not be read.
    pub closed: usize,
    /// There are more than [`MOST`] files.
    pub cut: bool,
}

/// The folders to look through to find a file wherever it is on this computer: `home` first.
pub fn everywhere(home: &Location) -> Vec<Location> {
    let path = home.path().and_then(|home| home.canonicalize().ok());
    let mut folders = vec![path.map_or_else(|| home.clone(), Location::Local)];
    let all = Location::local("/");
    if folders[0] != all {
        folders.push(all);
    }
    folders
}

/// Looks through one after another of `folders` and all below, the nearest first, and tells what
/// is `found` as it goes. Links are found but not followed. It fails if the first cannot be read.
pub fn search(
    folders: &[Location],
    query: &Query,
    cancellable: &gio::Cancellable,
    mut found: impl FnMut(Vec<Entry>),
) -> Result<Outcome> {
    let mut outcome = Outcome::default();
    let mut starts = folders.iter();
    let Some(first) = starts.next() else {
        return Ok(outcome);
    };
    let is_new = |folder: &Location| !folders.contains(folder);
    let (mut batch, below) = look(first, query, MOST, cancellable)?;
    let mut waiting: VecDeque<_> = below.into_iter().filter(is_new).collect();
    let (mut count, mut told) = (batch.len(), Instant::now());
    while count <= MOST
        && let Some(folder) = waiting.pop_front().or_else(|| starts.next().cloned())
    {
        if cancellable.is_cancelled() {
            return Err(Error::Cancelled);
        }
        match look(&folder, query, MOST - count, cancellable) {
            Ok((fitting, below)) => {
                count += fitting.len();
                batch.extend(fitting);
                waiting.extend(below.into_iter().filter(is_new));
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) => outcome.closed += 1,
        }
        if count <= MOST && !batch.is_empty() && told.elapsed() >= PAUSE {
            found(std::mem::take(&mut batch));
            told = Instant::now();
        }
    }
    if count > MOST {
        batch.truncate(batch.len().saturating_sub(count - MOST));
        outcome.cut = true;
    }
    if !batch.is_empty() {
        found(batch);
    }
    Ok(outcome)
}

/// The files in one folder that fit, and the folders in it. It ends once there are more than
/// `most` files.
fn look(
    folder: &Location,
    query: &Query,
    most: usize,
    cancellable: &gio::Cancellable,
) -> Result<(Vec<Entry>, Vec<Location>)> {
    let Some(path) = folder.path() else {
        return look_remote(folder, query, cancellable);
    };
    let (mut fitting, mut below) = (Vec::new(), Vec::new());
    for found in std::fs::read_dir(path)? {
        if cancellable.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let Ok(found) = found else {
            continue;
        };
        let name = found.file_name();
        if !query.hidden && name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let location = Location::Local(found.path());
        // Only what fits is looked at closer, as that takes far longer than reading names.
        // A launcher may be called otherwise than its file.
        let may_fit = name.as_encoded_bytes().ends_with(b".desktop")
            || query.fits(&fold(&name.to_string_lossy()));
        if may_fit
            && let Ok(entry) = list::entry(&location, cancellable)
            && query.finds(&entry)
        {
            fitting.push(entry);
            if fitting.len() > most {
                break;
            }
        }
        if found.file_type().is_ok_and(|kind| kind.is_dir()) && has_files(&found.path()) {
            below.push(location);
        }
    }
    Ok((fitting, below))
}

fn has_files(folder: &Path) -> bool {
    !NO_FILES.iter().any(|other| folder == Path::new(other))
}

fn look_remote(
    folder: &Location,
    query: &Query,
    cancellable: &gio::Cancellable,
) -> Result<(Vec<Entry>, Vec<Location>)> {
    let mut entries = list::list(folder, cancellable)?;
    entries.retain(|entry| query.hidden || !entry.hidden);
    let below = entries
        .iter()
        .filter(|entry| entry.is_folder() && entry.link.is_none() && entry.target.is_none())
        .map(|entry| entry.location.clone())
        .collect();
    entries.retain(|entry| query.finds(entry));
    Ok((entries, below))
}

/// What is still there of `entries`, as it is now.
pub fn look_again(entries: Vec<Entry>, cancellable: &gio::Cancellable) -> Vec<Entry> {
    let now = |entry: Entry| match list::entry(&entry.location, cancellable) {
        Ok(entry) => Some(entry),
        Err(Error::NotFound) => None,
        Err(_) => Some(entry),
    };
    entries.into_iter().filter_map(now).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    fn found(folder: &Path, text: &str, hidden: bool) -> Vec<String> {
        let query = Query::new(text, hidden).unwrap();
        let mut names = Vec::new();
        let folder = Location::local(folder);
        search(&[folder], &query, &gio::Cancellable::new(), |entries| {
            names.extend(entries.into_iter().map(|entry| entry.name));
        })
        .unwrap();
        names
    }

    #[test]
    fn a_folder_looked_through_first_is_not_again_with_those_around_it() {
        let folder = tree();
        let at = |name: &str| Location::local(folder.path().join(name));
        let query = Query::new("bericht", false).unwrap();
        let mut found = Vec::new();
        let folders = [at("a"), Location::local(folder.path())];
        let none = gio::Cancellable::new();
        search(&folders, &query, &none, |entries| {
            found.extend(entries.into_iter().map(|entry| entry.location));
        })
        .unwrap();
        found[..2].sort_unstable_by_key(Location::display);
        let expected = ["a/b/Bericht alt", "a/b/bericht 2026.pdf", "BERICHT.txt"];
        assert_eq!(found, expected.map(at));
    }

    #[test]
    fn everywhere_is_home_and_then_all_of_the_computer() {
        let folder = tempfile::tempdir().unwrap();
        let (home, link) = (folder.path().join("home"), folder.path().join("link"));
        fs::create_dir(&home).unwrap();
        symlink(&home, &link).unwrap();
        let all = Location::local("/");
        let real = Location::Local(home.canonicalize().unwrap());
        assert_eq!(everywhere(&Location::local(&link)), [real, all.clone()]);
        assert_eq!(everywhere(&all), [all]);
        assert!(has_files(Path::new("/run/media")) && !has_files(Path::new("/run/user")));
    }

    fn tree() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::create_dir_all(at("a/b/Bericht alt")).unwrap();
        fs::create_dir(at(".secret")).unwrap();
        for name in [
            "a/b/bericht 2026.pdf",
            "BERICHT.txt",
            ".secret/bericht",
            "a/other",
        ] {
            fs::write(at(name), "").unwrap();
        }
        symlink(folder.path(), at("a/round")).unwrap();
        folder
    }

    #[test]
    fn everything_below_is_found_nearest_first_and_links_do_not_go_round() {
        let folder = tree();
        let mut names = found(folder.path(), "bericht", false);
        assert_eq!(names.remove(0), "BERICHT.txt");
        names.sort();
        assert_eq!(names, ["Bericht alt", "bericht 2026.pdf"]);
        assert_eq!(found(folder.path(), "round", false), ["round"]);
        assert_eq!(found(folder.path(), "bericht", true).len(), 4);
    }

    #[test]
    fn all_words_must_fit_and_a_pattern_may_have_spaces() {
        let folder = tree();
        let one = ["bericht 2026.pdf"];
        assert_eq!(found(folder.path(), "2026 beri", false), one);
        assert_eq!(found(folder.path(), "*.PDF", false), one);
        assert_eq!(found(folder.path(), "b?r*t.*", false), ["BERICHT.txt"]);
        assert_eq!(found(folder.path(), "bericht 2*", false), one);
        assert_eq!(Query::new("  ", false), None);
    }

    #[test]
    fn launchers_are_found_by_both_their_names() {
        use crate::launcher::tests::{TEXT, write};
        let folder = tempfile::tempdir().unwrap();
        write(&folder.path().join("org.a.desktop"), TEXT, 0o755);
        write(&folder.path().join("org.b.desktop"), TEXT, 0o644);
        assert_eq!(found(folder.path(), "paint", false), ["org.a.desktop"]);
        assert_eq!(found(folder.path(), "org.a", false), ["org.a.desktop"]);
        assert_eq!(found(folder.path(), "*.desktop", false).len(), 2);
    }

    #[test]
    fn patterns_stand_for_whole_names() {
        for (name, pattern, like) in [
            ("abc", "a*c", true),
            ("abcbd", "a*bd", true),
            ("abc", "a?c", true),
            ("abc", "b*", false),
            ("abc", "*", true),
            ("ac", "a?c", false),
            ("", "*", true),
        ] {
            assert_eq!(is_like(name, pattern), like, "{name} {pattern}");
        }
    }

    #[test]
    fn a_search_ends_when_nobody_wants_it_or_the_folder_is_gone() {
        let folder = tree();
        let query = Query::new("a", false).unwrap();
        let cancelled = gio::Cancellable::new();
        cancelled.cancel();
        let here = Location::local(folder.path());
        let ended = search(std::slice::from_ref(&here), &query, &cancelled, |_| {});
        assert_eq!(ended, Err(Error::Cancelled));
        let gone = here.join("no");
        let gone = search(
            std::slice::from_ref(&gone),
            &query,
            &gio::Cancellable::new(),
            |_| {},
        );
        assert_eq!(gone, Err(Error::NotFound));
    }

    #[test]
    fn a_search_stops_at_the_most_there_may_be() {
        let folder = tempfile::tempdir().unwrap();
        for number in 0..=MOST {
            fs::write(folder.path().join(format!("a{number}")), "").unwrap();
        }
        let query = Query::new("a", false).unwrap();
        let mut count = 0;
        let here = Location::local(folder.path());
        let outcome = search(
            std::slice::from_ref(&here),
            &query,
            &gio::Cancellable::new(),
            |more| {
                count += more.len();
            },
        );
        assert_eq!((count, outcome.unwrap().cut), (MOST, true));
    }

    #[test]
    fn what_was_deleted_since_is_left_out() {
        let folder = tree();
        let query = Query::new("bericht", false).unwrap();
        let cancellable = gio::Cancellable::new();
        let mut entries = Vec::new();
        let here = Location::local(folder.path());
        search(std::slice::from_ref(&here), &query, &cancellable, |more| {
            entries.extend(more);
        })
        .unwrap();
        fs::remove_file(folder.path().join("BERICHT.txt")).unwrap();
        assert_eq!(look_again(entries, &cancellable).len(), 2);
    }
}
