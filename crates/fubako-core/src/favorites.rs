//! Files and folders to have at hand, wherever they are. Nemo and the other programs of Linux Mint
//! keep a list of them in the desktop's settings, which is used if it is there; otherwise there
//! is a file of Fubako's own. Both have the address and the MIME type of each: `uri::type`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use futures::StreamExt as _;
use futures::channel::mpsc;
use futures::stream::{self, BoxStream};
use gio::prelude::*;

use crate::watch::{Watch, on_loop};
use crate::{Entry, Error, Location, Result, list};

const SCHEMA: &str = "org.x.apps.favorites";
const KEY: &str = "list";

/// A file and its MIME type.
pub type Favorite = (Location, Arc<str>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Store {
    Shared,
    Own(PathBuf),
}

impl Store {
    /// The one there is for this user.
    fn usual() -> Self {
        let own = glib::user_config_dir().join("fubako/favorites");
        if !is_shared() {
            return Self::Own(own);
        }
        if own.exists() {
            Self::Shared.adopt(&own);
        }
        Self::Shared
    }

    /// Takes over what was kept in a file until now.
    fn adopt(&self, own: &Path) {
        let moved = Self::Own(own.to_owned())
            .read()
            .and_then(|lines| self.change(|kept| joined(kept, lines)))
            .and_then(|_| Ok(std::fs::remove_file(own)?));
        if let Err(error) = moved {
            tracing::warn!(%error, "the favorites kept before are not taken over");
        }
    }

    fn read(&self) -> Result<Vec<String>> {
        match self {
            Self::Shared => {
                let list = gio::Settings::new(SCHEMA).strv(KEY);
                Ok(list.iter().map(ToString::to_string).collect())
            }
            Self::Own(path) => match std::fs::read_to_string(path) {
                Ok(text) => {
                    let lines = text.lines().filter(|line| !line.is_empty());
                    Ok(lines.map(str::to_owned).collect())
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(error) => Err(error.into()),
            },
        }
    }

    /// Changes the lines, and tells what they stand for then.
    fn change(&self, change: impl FnOnce(Vec<String>) -> Vec<String>) -> Result<Vec<Location>> {
        static ONE: Mutex<()> = Mutex::new(());
        let _alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let before = self.read()?;
        let after = change(before.clone());
        if after != before {
            match self {
                Self::Shared => {
                    let settings = gio::Settings::new(SCHEMA);
                    let kept = settings.set_strv(KEY, after.as_slice());
                    kept.map_err(|error| Error::Other(error.to_string()))?;
                    gio::Settings::sync();
                }
                Self::Own(path) => {
                    let mut text = after.join("\n");
                    text.push('\n');
                    crate::replace::write(path, text)?;
                }
            }
        }
        Ok(locations(&after))
    }
}

/// Whether there is the shared list, in settings that last.
fn is_shared() -> bool {
    let source = gio::SettingsSchemaSource::default();
    let schema = source.and_then(|source| source.lookup(SCHEMA, true));
    schema.is_some_and(|schema| schema.has_key(KEY))
        && gio::SettingsBackend::default().type_().name() != "GMemorySettingsBackend"
}

fn read(line: &str) -> Option<Favorite> {
    let (uri, kind) = line.rsplit_once("::").unwrap_or((line, ""));
    Some((Location::from_uri(uri)?, Arc::from(kind)))
}

fn write((location, kind): &Favorite) -> String {
    format!("{}::{kind}", location.uri())
}

fn locations(lines: &[String]) -> Vec<Location> {
    let favorites = lines.iter().filter_map(|line| read(line));
    favorites.map(|(location, _)| location).collect()
}

/// `kept` and those of `more` that it lacks.
fn joined(mut kept: Vec<String>, more: Vec<String>) -> Vec<String> {
    let known = locations(&kept);
    let is_new = |line: &String| read(line).is_some_and(|(it, _)| !known.contains(&it));
    kept.extend(more.into_iter().filter(is_new));
    kept
}

/// Where `file` is after `from`, which it is or is in, became `to`.
fn moved(file: &Location, from: &Location, to: &Location) -> Option<Location> {
    let mut names = Vec::new();
    let mut at = file.clone();
    while at != *from {
        names.push(at.file_name()?);
        at = at.parent()?;
    }
    let place = names.iter().rev();
    Some(place.fold(to.clone(), |place, name| place.join(name)))
}

fn followed(lines: Vec<String>, pairs: &[(Location, Location)]) -> Vec<String> {
    let follow = |line: String| {
        let Some((before, kind)) = read(&line) else {
            return line;
        };
        let now = pairs.iter().fold(before.clone(), |at, (from, to)| {
            moved(&at, from, to).unwrap_or(at)
        });
        if now == before {
            line
        } else {
            write(&(now, kind))
        }
    };
    lines.into_iter().map(follow).collect()
}

/// Adds files, and tells all there are then. Blocks, as all of these do.
pub fn add(files: &[Favorite]) -> Result<Vec<Location>> {
    let more = files.iter().map(write).collect();
    Store::usual().change(|kept| joined(kept, more))
}

pub fn remove(files: &[Location]) -> Result<Vec<Location>> {
    let stays = |line: &String| read(line).is_none_or(|(it, _)| !files.contains(&it));
    Store::usual().change(|kept| kept.into_iter().filter(stays).collect())
}

/// Follows files that went from the first place to the second.
pub fn follow(pairs: &[(Location, Location)]) -> Result<Vec<Location>> {
    Store::usual().change(|kept| followed(kept, pairs))
}

/// The favorites now and after every change, by whichever program. It is meant to be asked for
/// once.
pub fn watch() -> BoxStream<'static, Vec<Location>> {
    match Store::usual() {
        Store::Shared => {
            let (sender, receiver) = mpsc::unbounded();
            on_loop(move || {
                let settings = gio::Settings::new(SCHEMA);
                let tell = move |settings: &gio::Settings| {
                    let list = settings.strv(KEY);
                    let lines: Vec<String> = list.iter().map(ToString::to_string).collect();
                    let _ = sender.unbounded_send(locations(&lines));
                };
                tell(&settings);
                settings.connect_changed(Some(KEY), move |settings, _| tell(settings));
                // It would stop telling once nothing holds it.
                std::mem::forget(settings);
            });
            receiver.boxed()
        }
        store @ Store::Own(_) => {
            let Store::Own(path) = &store else {
                return stream::empty().boxed();
            };
            // It is watched before there is one, which takes a folder.
            if let Some(folder) = path.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            let (watch, changes) = Watch::new(&Location::local(path));
            stream::once(std::future::ready(()))
                .chain(changes)
                .filter_map(move |()| {
                    let _watching = &watch;
                    std::future::ready(store.read().ok().map(|lines| locations(&lines)))
                })
                .boxed()
        }
    }
}

/// All favorites as they are where they are.
pub(crate) fn list(cancellable: &gio::Cancellable) -> Result<Vec<Entry>> {
    entries(&Store::usual().read()?, cancellable)
}

fn entries(lines: &[String], cancellable: &gio::Cancellable) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for (location, kind) in lines.iter().filter_map(|line| read(line)) {
        if cancellable.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let entry = match list::entry(&location, cancellable) {
            Ok(entry) => entry,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            // It was removed; one in the trash may come back.
            Err(Error::NotFound) if has_folder(&location) => continue,
            // Its disk or server is not there now.
            Err(_) => list::absent(location, &kind),
        };
        entries.push(Entry {
            // It is here because someone wants to see it.
            hidden: false,
            ..entry
        });
    }
    Ok(entries)
}

fn has_folder(file: &Location) -> bool {
    let folder = file.path().and_then(Path::parent);
    folder.is_some_and(Path::is_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    #[test]
    fn a_file_keeps_them_and_what_makes_no_sense_here() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("fubako/favorites");
        let store = Store::Own(path.clone());
        assert_eq!(store.read(), Ok(Vec::new()));
        let more = lines(&[
            "file:///a%20b::text/plain",
            "odd",
            "smb://nas/x::inode/directory",
        ]);
        let kept = store.change(|_| more.clone()).unwrap();
        let share = Location::from_uri("smb://nas/x").unwrap();
        assert_eq!(kept, [at("/a b"), share]);
        let again = store.change(|kept| joined(kept, lines(&["file:///a%20b::x", "file:///c::"])));
        assert_eq!(again.unwrap().len(), 3, "each is there once");
        assert_eq!(store.read().unwrap()[..3], more);
        assert_eq!(store.change(|_| Vec::new()), Ok(Vec::new()));
        assert_eq!(store.read(), Ok(Vec::new()));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(store.change(|_| Vec::new()).is_err());
    }

    #[test]
    fn favorites_follow_the_folders_they_are_in() {
        let kept = lines(&["file:///a/b/c%20d::text/plain", "file:///ab::", "odd"]);
        let pairs = [(at("/a"), at("/x")), (at("/x/b"), at("/x/y"))];
        assert_eq!(
            followed(kept, &pairs),
            ["file:///x/y/c%20d::text/plain", "file:///ab::", "odd"]
        );
        let server = Location::from_uri("smb://nas/files").unwrap();
        let to = moved(&at("/a/b c"), &at("/a"), &server).unwrap();
        assert_eq!(to.uri(), "smb://nas/files/b%20c");
    }

    #[test]
    fn only_what_was_removed_is_left_out() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(".hidden one"), "").unwrap();
        let line = |name: &str, kind: &str| {
            let location = Location::local(folder.path().join(name));
            write(&(location, Arc::from(kind)))
        };
        let kept = [
            line(".hidden one", "text/plain"),
            line("removed", "text/plain"),
            line("unplugged/photos", "inode/directory"),
        ];
        let entries = entries(&kept, &gio::Cancellable::new()).unwrap();
        let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, [".hidden one", "photos"]);
        assert!(!entries[0].hidden && entries[1].is_folder());
        assert!(entries[1].link.as_ref().unwrap().broken);
    }
}
