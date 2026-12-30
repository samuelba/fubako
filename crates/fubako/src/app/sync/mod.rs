//! How files on screen are synced: what is asked about them, and what is kept.
//!
//! Only files in sight are asked about, and again when the program that syncs them tells that
//! something changed.

mod view;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fubako_core::entry::plain;
use fubako_core::{Entry, Location};
use fubako_sync::{Answer, Asked, Folder, News, Provider, Status, Syncthing};
use futures::StreamExt as _;
use futures::future::join_all;
use iced::Task;

use super::{App, Message};
use crate::work;

pub use view::look;

/// How many times it asks at once.
const AT_ONCE: usize = 3;
/// How many files are remembered before those not in sight are let go.
const MOST_KEPT: usize = 4_000;
/// How long a changed file may be unknown to the other program.
const NEW: Duration = Duration::from_secs(120);
/// After how long it asks again after an error, at first and at most.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MOST: Duration = Duration::from_secs(300);
/// How long it may take to find out where a folder really is, which a dead server never tells.
const PATIENCE: Duration = Duration::from_secs(10);

/// Where a file is among the synced folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    /// The ID of the synced folder.
    pub folder: String,
    /// The path within it, empty for the folder itself.
    pub place: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    location: Location,
    spot: Result<Option<Spot>, Failed>,
    status: Result<Option<Status>, Failed>,
    /// It was changed so lately that the other program may not have seen it.
    is_new: bool,
}

/// It could not be found out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed;

#[derive(Debug, Clone)]
pub enum Event {
    /// The program that syncs can be asked.
    Ready(Arc<dyn Provider>),
    News(News),
    /// The answer to the question with this number.
    Found(u64, Vec<Found>),
    /// It is time to ask again about some files.
    Again,
    /// Looks for changes here.
    Rescan(Spot),
    /// Stops syncing the folder with this ID, or goes on.
    Pause(String, bool),
    /// Opens the page of the program that syncs.
    Page,
    /// What was to be done could not be: the words for it, and why.
    Failed(&'static str, String),
}

#[derive(Debug, Default)]
struct File {
    spot: Option<Spot>,
    status: Option<Status>,
    /// The question asked last, unless something changed since.
    asked: Option<u64>,
    /// The question answered last.
    answered: u64,
    /// The version asked about, if it was seen among the files of a folder.
    stamp: Option<Stamp>,
    /// When to ask again even if nothing is told.
    again: Option<Instant>,
    /// How often in a row there was no answer.
    failures: u32,
    /// The last round it was in sight.
    seen: u64,
}

/// What tells one version of a file from another: when it was changed, and its size.
type Stamp = (Option<i64>, Option<u64>);

impl File {
    fn is_due(&self, stamp: Option<Stamp>) -> bool {
        let waited = self.again.is_some_and(|again| again <= Instant::now());
        // The other pane can show the inside of a folder, which has no stamp.
        let changed = stamp.is_some() && self.stamp != stamp;
        self.asked.is_none() || changed || waited
    }

    /// Something changed, so it is asked about even if there was no answer lately.
    fn outdated(&mut self) {
        (self.asked, self.again) = (None, None);
    }
}

/// A file to be asked about.
#[derive(Debug, Clone)]
struct Wanted {
    location: Location,
    path: PathBuf,
    is_folder: bool,
    is_link: bool,
    stamp: Option<Stamp>,
}

impl Wanted {
    fn of(entry: &Entry) -> Option<Self> {
        let location = entry.destination();
        Some(Self {
            path: location.path()?.to_owned(),
            location: location.clone(),
            is_folder: entry.is_folder(),
            is_link: entry.link.is_some(),
            stamp: Some((entry.modified, entry.size)),
        })
    }

    /// The folder shown, which may be a link as well.
    fn folder(location: &Location) -> Option<Self> {
        Some(Self {
            path: location.path()?.to_owned(),
            location: location.clone(),
            is_folder: true,
            is_link: true,
            stamp: None,
        })
    }
}

#[derive(Debug, Default)]
pub struct Sync {
    /// `None` until it is ready, and in tests, which must not depend on what runs here.
    provider: Option<Arc<dyn Provider>>,
    folders: Arc<[Folder]>,
    files: HashMap<Location, File>,
    /// Counts the questions.
    questions: u64,
    round: u64,
    running: usize,
    /// When it wakes up by itself.
    wakes: Option<Instant>,
}

/// The news of the program that syncs, which begin with the way to ask it.
pub fn news() -> impl futures::Stream<Item = Event> {
    if cfg!(test) {
        return futures::stream::empty().boxed();
    }
    let provider: Arc<dyn Provider> = Arc::new(Syncthing::default());
    let news = provider.news().map(Event::News);
    futures::stream::once(futures::future::ready(Event::Ready(provider)))
        .chain(news)
        .boxed()
}

/// Where these files are among the `folders`. It reads links, so it can block.
fn locate(folders: &[Folder], wanted: &[Wanted]) -> Vec<Option<Spot>> {
    let mut parents: HashMap<&Path, Option<PathBuf>> = HashMap::new();
    let spot = |path: &Path| {
        let within = folders
            .iter()
            .filter(|folder| path.starts_with(&folder.path));
        // One synced folder can be in another.
        let folder = within.max_by_key(|folder| folder.path.components().count())?;
        Some(Spot {
            folder: folder.id.clone(),
            place: folder.place_of(path)?.to_str()?.to_owned(),
        })
    };
    let mut places = Vec::with_capacity(wanted.len());
    for file in wanted {
        let parent = file.path.parent().and_then(|parent| {
            let real = parents.entry(parent);
            real.or_insert_with(|| parent.canonicalize().ok()).clone()
        });
        let name = file.path.file_name();
        let beside = parent
            .zip(name)
            .and_then(|(real, name)| spot(&real.join(name)));
        places.push(beside.or_else(|| {
            // A link is synced as a link, but one from outside leads into a synced folder.
            let leads = file.is_link && file.is_folder;
            leads
                .then(|| file.path.canonicalize().ok())?
                .and_then(|real| spot(&real))
        }));
    }
    places
}

/// What is asked about a file in this place, as it is on the disk now. Can block.
fn describe(file: &Wanted, spot: &Spot) -> Asked {
    use std::os::unix::fs::MetadataExt;
    let about = file.path.symlink_metadata().ok();
    let kept = about.as_ref().filter(|about| about.is_file());
    // A copy can have an old time, but not an old time of its last change.
    let changed = about.as_ref().map(|about| {
        let at = Duration::from_secs(about.ctime().try_into().unwrap_or(0));
        std::time::UNIX_EPOCH + at
    });
    let age = changed.and_then(|changed| changed.elapsed().ok());
    Asked {
        place: spot.place.clone(),
        is_folder: file.is_folder && !file.is_link,
        is_new: about.is_some() && age.is_none_or(|age| age < NEW),
        size: kept.map(std::fs::Metadata::len),
        modified: kept.map(MetadataExt::mtime),
    }
}

async fn ask(
    provider: Arc<dyn Provider>,
    folders: Arc<[Folder]>,
    wanted: Vec<Wanted>,
) -> Vec<Found> {
    let files = wanted.clone();
    let located = work::run(move || {
        let spots = locate(&folders, &files).into_iter().zip(&files);
        let spots = spots.map(|(spot, file)| {
            let asked = spot.as_ref().map(|spot| describe(file, spot));
            spot.zip(asked)
        });
        spots.collect::<Vec<_>>()
    });
    let Some(spots) = tokio::time::timeout(PATIENCE, located).await.ok().flatten() else {
        let files = wanted.into_iter();
        let nothing = files.map(|file| Found {
            location: file.location,
            spot: Err(Failed),
            status: Err(Failed),
            is_new: false,
        });
        return nothing.collect();
    };
    let mut groups: HashMap<String, Vec<(usize, Asked)>> = HashMap::new();
    for (index, spot) in spots.iter().enumerate() {
        if let Some((spot, asked)) = spot {
            let group = groups.entry(spot.folder.clone()).or_default();
            group.push((index, asked.clone()));
        }
    }
    let answers = groups.into_iter().map(|(folder, files)| {
        let (places, files): (Vec<_>, Vec<_>) = files.into_iter().unzip();
        let statuses = provider.statuses(folder, files);
        async move { places.into_iter().zip(statuses.await).collect::<Vec<_>>() }
    });
    let mut answers: HashMap<usize, Answer> =
        join_all(answers).await.into_iter().flatten().collect();
    let found = wanted.into_iter().zip(spots).enumerate();
    found
        .map(|(index, (file, spot))| {
            let answer = answers.remove(&index).unwrap_or(Ok(None));
            let (spot, is_new) = match spot {
                Some((spot, asked)) => (Some(spot), asked.is_new),
                None => (None, false),
            };
            Found {
                location: file.location,
                spot: Ok(spot),
                status: answer.map_err(|_| Failed),
                is_new,
            }
        })
        .collect()
}

impl Sync {
    fn news(&mut self, news: News) {
        match news {
            News::Folders(folders) => {
                let places = |folders: &[Folder]| -> Vec<(String, PathBuf)> {
                    let places = folders.iter();
                    places.map(|it| (it.id.clone(), it.path.clone())).collect()
                };
                if folders.is_empty() {
                    self.files.clear();
                } else if places(&folders) != places(&self.folders) {
                    self.files.values_mut().for_each(File::outdated);
                }
                self.folders = folders;
            }
            News::Changed(id) => {
                for file in self.files.values_mut() {
                    let waits = file.asked.is_some_and(|asked| asked != file.answered);
                    if waits || file.spot.as_ref().is_some_and(|spot| spot.folder == id) {
                        file.outdated();
                    }
                }
            }
        }
    }

    /// Takes in the answers, and wakes up when it is time to ask again about some of the files.
    fn found(&mut self, question: u64, found: Vec<Found>) -> Task<Event> {
        self.running = self.running.saturating_sub(1);
        for it in found {
            let file = self.files.get_mut(&it.location);
            // What changed meanwhile is asked again, but until then this is better than nothing.
            let Some(file) = file.filter(|file| file.answered < question) else {
                continue;
            };
            file.answered = question;
            if let Ok(spot) = it.spot {
                file.spot = spot;
            }
            let wait = if let Ok(status) = it.status {
                (file.status, file.failures) = (status, 0);
                it.is_new.then_some(NEW)
            } else {
                // It stays as it was last known.
                let wait = RETRY_FIRST.saturating_mul(2_u32.saturating_pow(file.failures));
                file.failures += 1;
                Some(wait.min(RETRY_MOST))
            };
            file.again = wait.map(|wait| Instant::now() + wait);
        }
        self.wake()
    }

    /// Wakes up when the next file is to be asked about again. The files are fetched after every
    /// message, so there is no more to do then.
    fn wake(&mut self) -> Task<Event> {
        let now = Instant::now();
        let waiting = self.files.values().filter_map(|file| file.again);
        let next = waiting.filter(|again| *again > now).min();
        let wakes = self.wakes.filter(|wakes| *wakes > now);
        let Some(next) = next.filter(|next| wakes.is_none_or(|wakes| *next < wakes)) else {
            return Task::none();
        };
        self.wakes = Some(next);
        Task::perform(tokio::time::sleep(next - now), |()| Event::Again)
    }

    /// Asks about those of the files `in_sight` that are not known.
    fn fetch(&mut self, in_sight: impl Iterator<Item = Wanted>) -> Task<Event> {
        let Some(provider) = self.provider.clone().filter(|_| !self.folders.is_empty()) else {
            return Task::none();
        };
        self.round += 1;
        let (round, question) = (self.round, self.questions + 1);
        let has_room = self.running < AT_ONCE;
        let mut missing = Vec::new();
        for wanted in in_sight {
            let file = self.files.entry(wanted.location.clone()).or_default();
            file.seen = round;
            if has_room && file.is_due(wanted.stamp) {
                file.asked = Some(question);
                file.stamp = wanted.stamp.or(file.stamp);
                // It is not asked twice while it waits for the answer.
                file.again = None;
                missing.push(wanted);
            }
        }
        if self.files.len() > MOST_KEPT {
            self.files.retain(|_, file| file.seen == round);
        }
        if missing.is_empty() {
            return Task::none();
        }
        self.questions = question;
        self.running += 1;
        let asked = ask(provider, self.folders.clone(), missing);
        Task::perform(asked, move |found| Event::Found(question, found))
    }

    fn status(&self, location: &Location) -> Option<Status> {
        let file = self.files.get(location)?;
        let spot = file.spot.as_ref()?;
        if spot.place.is_empty() {
            return self.folder(&spot.folder)?.status;
        }
        file.status
    }

    fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|folder| folder.id == id)
    }
}

/// A place in a synced folder, for the menu.
#[derive(Debug, Clone, Copy)]
pub struct Synced<'a> {
    pub folder: &'a Folder,
    pub spot: &'a Spot,
}

impl App {
    pub(super) fn update_sync(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Ready(provider) => {
                self.sync = Sync {
                    provider: Some(provider),
                    ..Sync::default()
                };
            }
            Event::News(news) => self.sync.news(news),
            Event::Found(question, found) => {
                return self.sync.found(question, found).map(Message::Sync);
            }
            Event::Again => return self.sync.wake().map(Message::Sync),
            Event::Rescan(spot) => return self.rescan(spot),
            Event::Pause(folder, paused) => {
                let words = if paused {
                    "Syncing could not be paused"
                } else {
                    "Syncing could not be resumed"
                };
                return self.tell_sync(words, |provider| provider.pause(folder, paused));
            }
            Event::Page => {
                let page = self.sync.provider.as_ref().and_then(|it| it.page());
                return match page {
                    Some(page) => self.follow_link(&page),
                    None => self.toast("Syncthing does not run".to_owned()),
                };
            }
            Event::Failed(words, error) => {
                return self.toast(format!("{words}: {}", plain(&error)));
            }
        }
        Task::none()
    }

    fn tell_sync(
        &self,
        words: &'static str,
        what: impl FnOnce(
            &dyn Provider,
        )
            -> futures::future::BoxFuture<'static, Result<(), fubako_sync::Error>>,
    ) -> Task<Message> {
        let Some(provider) = &self.sync.provider else {
            return Task::none();
        };
        Task::future(what(provider.as_ref())).then(move |done| match done {
            Ok(()) => Task::none(),
            Err(error) => Task::done(Message::Sync(Event::Failed(words, error.to_string()))),
        })
    }

    fn rescan(&mut self, spot: Spot) -> Task<Message> {
        let folder = self.sync.folder(&spot.folder);
        let name = match spot.place.rsplit('/').next() {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => folder.map_or_else(|| spot.folder.clone(), |folder| folder.name.clone()),
        };
        let place = Some(spot.place).filter(|place| !place.is_empty());
        let scan = self.tell_sync("Changes could not be looked for", |provider| {
            provider.rescan(spot.folder, place)
        });
        let told = self.toast(format!("Looking for changes in “{}”", plain(&name)));
        Task::batch([scan, told])
    }

    /// Asks about the files on screen, and the folders they are in.
    pub(super) fn fetch_sync(&mut self) -> Task<Message> {
        if !self.settings.sync {
            return Task::none();
        }
        let shown = super::panes::shown(&self.tabs, self.current, self.other);
        let wanted = shown.flat_map(|tab| {
            let visible = tab.folder.geometry().visible(tab.folder.scroll);
            let files = visible.filter_map(|position| tab.folder.get(position));
            let files = files.filter_map(Wanted::of);
            files.chain(Wanted::folder(tab.location()))
        });
        self.sync.fetch(wanted).map(Message::Sync)
    }

    pub(super) fn sync_status(&self, entry: &Entry) -> Option<Status> {
        let shown = self.settings.sync;
        self.sync.status(entry.destination()).filter(|_| shown)
    }

    /// Where `location` is among the synced folders.
    pub(super) fn synced(&self, location: &Location) -> Option<Synced<'_>> {
        let file = self.sync.files.get(location);
        let spot = file.filter(|_| self.settings.sync)?.spot.as_ref()?;
        let folder = self.sync.folder(&spot.folder)?;
        Some(Synced { folder, spot })
    }

    pub(super) fn has_sync_page(&self) -> bool {
        self.sync
            .provider
            .as_ref()
            .is_some_and(|it| it.page().is_some())
    }
}

#[cfg(test)]
pub(super) mod tests;
