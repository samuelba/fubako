//! A tab: a folder, the way it was reached, and how it is kept up to date.

mod search;

use std::time::{Duration, Instant};

use fubako_core::watch::Watch;
use fubako_core::{Entry, Error, Location, list};
use gio::prelude::CancellableExt as _;
use iced::Task;

use super::folder::{Folder, State};
use crate::storage::views::View;
use crate::work;

#[cfg(test)]
pub use search::Event as Found;
pub use search::{Scope, Search};

pub type Id = u64;

/// After this long without an answer a folder says that it is loading.
const PATIENCE: Duration = Duration::from_millis(250);
/// The least time between two looks at a folder that keeps changing.
const PAUSE: Duration = Duration::from_millis(120);

#[derive(Debug, Clone)]
pub enum Event {
    Listed(Result<Vec<Entry>, Error>),
    /// The space left where the folder is.
    Free(Option<u64>),
    /// The folder is taking its time.
    Slow,
    /// Something in the folder changed.
    Changed,
    /// The pause after a change is over.
    Reload,
    Search(search::Event),
}

/// An event of the load with this number; those of earlier loads are dropped.
pub type Numbered = (u64, Event);

/// A folder left behind, to come back to as it was.
#[derive(Debug, Clone)]
struct Visit {
    location: Location,
    scroll: f32,
    selected: Vec<Location>,
    /// What was looked for in it.
    search: Option<(String, Scope)>,
}

/// How a tab gets to a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    To,
    Back,
    Forward,
}

#[derive(Debug)]
struct Load {
    cancellable: gio::Cancellable,
    started: Instant,
    /// The folder changed again meanwhile.
    stale: bool,
    /// The user is there to connect what the folder is on.
    may_ask: bool,
}

/// How it is with the server or device the folder is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Nothing is known to be in the way.
    None,
    /// It has to be connected.
    Wanted,
    /// It is being connected.
    Awaited,
}

pub struct Tab {
    pub id: Id,
    /// It is in the right one of two panes.
    pub right: bool,
    pub folder: Folder,
    /// The deepest folder visited below this one, which the path bar goes on showing.
    pub trail: Location,
    pub slow: bool,
    pub free: Option<u64>,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    /// Counts the folders gone to, to tell late answers apart.
    generation: u64,
    load: Option<Load>,
    /// How long the folder took to list last time.
    took: Duration,
    reload_due: bool,
    watch: Option<(Watch, iced::task::Handle)>,
    /// Where to scroll once the folder is listed.
    scroll: Option<f32>,
    search: Option<Search>,
    link: Link,
}

impl std::fmt::Debug for Tab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tab")
            .field("id", &self.id)
            .field("location", &self.folder.location)
            .finish_non_exhaustive()
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Tab {
    pub fn new(id: Id, location: Location, view: View, show_hidden: bool) -> Self {
        Self {
            id,
            right: false,
            trail: location.clone(),
            folder: Folder::new(location, view, show_hidden),
            slow: false,
            free: None,
            back: Vec::new(),
            forward: Vec::new(),
            generation: 0,
            load: None,
            took: Duration::ZERO,
            reload_due: false,
            watch: None,
            scroll: None,
            search: None,
            link: Link::None,
        }
    }

    pub fn location(&self) -> &Location {
        &self.folder.location
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    #[cfg(test)]
    pub fn is_loading(&self) -> bool {
        self.load.is_some()
    }

    /// The folder `way` leads to.
    pub fn next(&self, way: Way) -> Option<&Location> {
        let visits = match way {
            Way::Back => &self.back,
            Way::Forward => &self.forward,
            Way::To => return None,
        };
        visits.last().map(|visit| &visit.location)
    }

    /// Goes to `location`, which for `Back` and `Forward` is what [`Self::next`] says.
    pub fn go(&mut self, location: Location, way: Way, view: View) -> Task<Numbered> {
        self.stop();
        let search = self.search.take().filter(|_| self.folder.results);
        let left = Visit {
            location: self.folder.location.clone(),
            scroll: self.folder.scroll,
            selected: self.selected(),
            search: search.map(|search| (search.text, search.scope)),
        };
        let came_from = left.location.clone();
        let visit = match way {
            Way::To => {
                self.forward.clear();
                self.back.push(left);
                None
            }
            Way::Back => {
                self.forward.push(left);
                self.back.pop()
            }
            Way::Forward => {
                self.back.push(left);
                self.forward.pop()
            }
        };
        if !self.trail.is_within(&location) {
            self.trail = location.clone();
        }
        self.folder = self.folder.next(location, view);
        let search = visit.as_ref().and_then(|visit| visit.search.clone());
        self.search = search.map(|(text, scope)| Search::new(text, scope, view));
        if let Some(search) = &self.search {
            let everywhere = search.scope != Scope::Below;
            self.folder = self.folder.for_results(everywhere);
        }
        self.scroll = visit.as_ref().map(|visit| visit.scroll);
        let selected = visit.map(|visit| visit.selected).unwrap_or_default();
        if !selected.is_empty() {
            self.folder.await_files(selected);
        } else if let Some(child) = child_towards(&self.folder.location, &came_from) {
            self.folder.await_files(vec![child]);
        }
        if self.search.is_some() {
            self.free = None;
            return self.search_now();
        }
        self.open()
    }

    /// Lists the folder for the first time and begins to watch it.
    pub fn open(&mut self) -> Task<Numbered> {
        self.open_once(true)
    }

    fn open_once(&mut self, may_ask: bool) -> Task<Numbered> {
        self.stop();
        self.generation += 1;
        self.free = None;
        self.slow = false;
        self.reload_due = false;
        let generation = self.generation;
        let (watch, changes) = Watch::new(self.location());
        let (changes, handle) = Task::stream(changes)
            .map(move |()| (generation, Event::Changed))
            .abortable();
        self.watch = Some((watch, handle));
        let slow = Task::perform(tokio::time::sleep(PATIENCE), move |()| {
            (generation, Event::Slow)
        });
        Task::batch([self.load(may_ask), changes, slow])
    }

    /// What this tab wants connected, once.
    pub fn take_wanted(&mut self) -> Option<(Location, u64)> {
        if self.link != Link::Wanted {
            return None;
        }
        self.link = Link::Awaited;
        Some((self.location().clone(), self.generation))
    }

    /// Whether the listing with this number still waits for a connection.
    pub fn waits_for(&self, generation: u64) -> bool {
        self.link == Link::Awaited && self.generation == generation
    }

    /// Goes on with the listing with this number, as its folder is connected, or cannot be.
    pub fn connected(&mut self, generation: u64, done: Result<(), Error>) -> Task<Numbered> {
        if !self.waits_for(generation) {
            return Task::none();
        }
        match done {
            // If it still is not connected, asking again would not end.
            Ok(()) => self.open_once(false),
            Err(error) => {
                self.link = Link::None;
                self.slow = false;
                self.folder.fail(error);
                Task::none()
            }
        }
    }

    fn stop(&mut self) {
        self.link = Link::None;
        if let Some(load) = self.load.take() {
            load.cancellable.cancel();
        }
        if let Some((_, handle)) = self.watch.take() {
            handle.abort();
        }
        if let Some(search) = &self.search {
            search.cancel();
        }
    }

    /// Lists the folder. One that is not connected only will be if this `may_ask` for a password.
    fn load(&mut self, may_ask: bool) -> Task<Numbered> {
        let cancellable = gio::Cancellable::new();
        self.load = Some(Load {
            cancellable: cancellable.clone(),
            started: Instant::now(),
            stale: false,
            may_ask,
        });
        let generation = self.generation;
        let listed = self.location().clone();
        let listing = work::run(move || list::list(&listed, &cancellable));
        Task::batch([
            Task::perform(listing, move |listed| {
                let broken = || Error::Other("The folder could not be read".to_owned());
                let listed = listed.unwrap_or_else(|| Err(broken()));
                (generation, Event::Listed(listed))
            }),
            self.find_free(),
        ])
    }

    /// Finds out how much space is left.
    fn find_free(&self) -> Task<Numbered> {
        let (generation, asked) = (self.generation, self.location().clone());
        let free = work::run(move || list::free_space(&asked));
        Task::perform(free, move |free| (generation, Event::Free(free.flatten())))
    }

    /// Lists the folder again because the user wants it, once a listing under way is done.
    pub fn reload(&mut self) -> Task<Numbered> {
        self.load_again(true)
    }

    /// Lists the folder again as something in it may have changed.
    pub fn refresh(&mut self) -> Task<Numbered> {
        self.load_again(false)
    }

    fn load_again(&mut self, may_ask: bool) -> Task<Numbered> {
        if self.link != Link::None {
            return Task::none();
        }
        if self.folder.results {
            return if may_ask {
                self.search_now()
            } else {
                self.look_again()
            };
        }
        if let Some(load) = &mut self.load {
            load.stale = true;
            return Task::none();
        }
        self.load(may_ask)
    }

    /// Takes in what happened to the folder. An error means the tab has to go elsewhere.
    pub fn update(&mut self, (generation, event): Numbered) -> Result<Task<Numbered>, Gone> {
        if generation != self.generation {
            return Ok(Task::none());
        }
        match event {
            Event::Listed(listed) => return self.listed(listed),
            Event::Free(free) => self.free = free,
            Event::Slow => {
                self.freshen();
                self.slow = self.folder.state == State::Loading;
            }
            Event::Search(event) => return Ok(self.searched(event)),
            Event::Changed if !self.reload_due => {
                self.reload_due = true;
                // A large folder that keeps changing is not listed all the time.
                let pause = PAUSE.max(self.took * 4);
                return Ok(Task::perform(tokio::time::sleep(pause), move |()| {
                    (generation, Event::Reload)
                }));
            }
            Event::Changed => {}
            Event::Reload => {
                self.reload_due = false;
                return Ok(self.refresh());
            }
        }
        Ok(Task::none())
    }

    fn listed(&mut self, listed: Result<Vec<Entry>, Error>) -> Result<Task<Numbered>, Gone> {
        let load = self.load.take();
        self.took = load.as_ref().map_or(PAUSE, |load| load.started.elapsed());
        self.slow = false;
        match listed {
            Ok(entries) => {
                self.folder.fill(entries);
                match self.scroll.take() {
                    Some(scroll) => self.folder.scroll_to(scroll),
                    None if self.folder.selected_count() > 0 => self.folder.reveal_cursor(),
                    None => {}
                }
            }
            Err(Error::NotMounted) if load.as_ref().is_some_and(|load| load.may_ask) => {
                self.folder.empty();
                self.slow = true;
                self.link = Link::Wanted;
                return Ok(Task::none());
            }
            // It was there and is not any more.
            Err(Error::NotFound) if self.folder.state == State::Ready => return Err(Gone),
            Err(error) => self.folder.fail(error),
        }
        if load.is_some_and(|load| load.stale) {
            return Ok(self.load(false));
        }
        Ok(Task::none())
    }

    #[cfg(test)]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Ends the listing under way.
    #[cfg(test)]
    pub fn listed_now(&mut self) {
        self.load = None;
    }

    /// Fills the tab as a listing would.
    #[cfg(test)]
    pub fn fill(&mut self, entries: Vec<Entry>) {
        self.folder.fill(entries);
    }
}

/// The tab's folder was removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gone;

/// The folder in `parent` that `below` is in, when it is.
fn child_towards(parent: &Location, below: &Location) -> Option<Location> {
    let mut at = below.clone();
    loop {
        let up = at.parent()?;
        if up == *parent {
            return Some(at);
        }
        at = up;
    }
}

#[cfg(test)]
mod tests {
    use super::super::folder::Pick;
    use super::super::folder::tests::entry;
    use super::*;

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    fn tab(path: &str) -> Tab {
        Tab::new(1, at(path), View::default(), false)
    }

    fn listed(tab: &mut Tab, names: &[&str]) {
        let folder = tab.location().clone();
        let entries = names.iter().map(|name| entry(&folder, name)).collect();
        let event = (tab.generation, Event::Listed(Ok(entries)));
        let _ = tab.update(event).unwrap();
    }

    fn selected(tab: &Tab) -> Vec<String> {
        let selection = tab.folder.selection();
        selection.iter().map(|entry| entry.name.clone()).collect()
    }

    #[tokio::test]
    async fn back_returns_to_what_was_selected() {
        let mut tab = tab("/a");
        listed(&mut tab, &["b/", "c/", "x"]);
        tab.folder.pick(2, Pick::Only);
        let _ = tab.go(at("/a/b"), Way::To, View::default());
        assert!(tab.can_go_back() && !tab.can_go_forward());
        listed(&mut tab, &["y"]);
        let back = tab.next(Way::Back).unwrap().clone();
        assert_eq!(back, at("/a"));
        let _ = tab.go(back, Way::Back, View::default());
        listed(&mut tab, &["b/", "c/", "x"]);
        assert_eq!(selected(&tab), ["x"]);
        assert_eq!(tab.next(Way::Forward), Some(&at("/a/b")));
        let _ = tab.go(at("/z"), Way::To, View::default());
        assert!(!tab.can_go_forward());
    }

    #[tokio::test]
    async fn going_up_selects_the_folder_one_was_in() {
        let mut tab = tab("/a/b/c");
        let _ = tab.go(at("/a"), Way::To, View::default());
        listed(&mut tab, &["b/", "z/"]);
        assert_eq!(selected(&tab), ["b"]);
        assert_eq!(tab.trail, at("/a/b/c"), "the way down stays on show");
        let _ = tab.go(at("/a/z"), Way::To, View::default());
        assert_eq!(tab.trail, at("/a/z"));
    }

    #[tokio::test]
    async fn late_answers_about_another_folder_are_dropped() {
        let mut tab = tab("/a");
        let _ = tab.open();
        let old = tab.generation;
        let _ = tab.go(at("/b"), Way::To, View::default());
        let entries = vec![entry(&at("/a"), "x")];
        let _ = tab.update((old, Event::Listed(Ok(entries)))).unwrap();
        assert_eq!(tab.folder.state, State::Loading);
        assert!(tab.folder.is_empty());
    }

    #[tokio::test]
    async fn a_folder_removed_while_open_is_left() {
        let mut tab = tab("/a");
        let _ = tab.open();
        let missing = |tab: &Tab| (tab.generation, Event::Listed(Err(Error::NotFound)));
        let event = missing(&tab);
        assert!(tab.update(event).is_ok(), "never there: it says so");
        assert_eq!(tab.folder.state, State::Failed(Error::NotFound));
        listed(&mut tab, &["x"]);
        let event = missing(&tab);
        assert_eq!(tab.update(event).unwrap_err(), Gone);
    }

    #[tokio::test]
    async fn changes_while_listing_list_it_once_more() {
        let mut tab = tab("/a");
        let _ = tab.open();
        let _ = tab.reload();
        assert!(tab.load.as_ref().unwrap().stale);
        listed(&mut tab, &["x"]);
        assert!(tab.is_loading());
        listed(&mut tab, &["x", "y"]);
        assert!(!tab.is_loading());
        assert_eq!(tab.folder.len(), 2);
    }
}
