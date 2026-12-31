//! Looking for files by name in the folder of a tab and below it.

use std::collections::HashSet;
use std::future::ready;
use std::time::Duration;

use fubako_core::ops::Change;
use fubako_core::search::{self, Outcome, Query};
use fubako_core::{Entry, Error, Location};
use futures::channel::mpsc;
use futures::{StreamExt as _, stream};
use gio::prelude::CancellableExt as _;
use iced::Task;

use super::{Numbered, PATIENCE, Tab};
use crate::storage::views::View;
use crate::work;

/// How long after a letter the search begins, as another one may follow.
const TYPED: Duration = Duration::from_millis(200);

#[derive(Debug, Clone)]
pub enum Event {
    /// Nothing more was typed.
    Due,
    Found(Vec<Entry>),
    Done(Result<Outcome, Error>),
    /// Those of these files that are still there, as they are now.
    Again(Vec<Location>, Vec<Entry>),
}

/// Where a search looks for files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Scope {
    /// In the folder of the tab and all below it.
    #[default]
    Below,
    /// On all of this computer, in the home folder first.
    Everywhere { home: Location },
}

/// What is looked for in a tab.
#[derive(Debug)]
pub struct Search {
    pub text: String,
    pub scope: Scope,
    /// How it ended, once it has.
    pub outcome: Option<Outcome>,
    /// What is in view was found for an earlier text.
    pub stale: bool,
    cancellable: gio::Cancellable,
    /// How the folder itself looks.
    view: View,
}

impl Search {
    pub(super) fn new(text: String, scope: Scope, view: View) -> Self {
        Self {
            text,
            scope,
            outcome: None,
            stale: true,
            cancellable: gio::Cancellable::new(),
            view,
        }
    }

    pub(super) fn cancel(&self) {
        self.cancellable.cancel();
    }

    fn query(&self, hidden: bool) -> Option<Query> {
        Query::new(&self.text, hidden)
    }
}

impl Tab {
    pub fn search(&self) -> Option<&Search> {
        self.search.as_ref()
    }

    /// Prepares for a search. The folder stays in view until there is something to look for. What
    /// was looked for elsewhere is now looked for in this `scope`.
    pub fn begin_search(&mut self, scope: Scope) -> Task<Numbered> {
        let view = self.folder.view;
        let new = || Search::new(String::new(), Scope::default(), view);
        let search = self.search.get_or_insert_with(new);
        if search.scope == scope {
            return Task::none();
        }
        search.scope = scope;
        // Without a text the folder stays, and may still be loading.
        if search.query(true).is_none() {
            return Task::none();
        }
        self.search_now()
    }

    /// Looks for `text` once nothing more is typed.
    pub fn look_for(&mut self, text: String) -> Task<Numbered> {
        let Some(search) = &mut self.search else {
            return Task::none();
        };
        let before = search.query(true);
        search.text = text;
        let now = search.query(true);
        if now == before {
            return Task::none();
        }
        if now.is_none() {
            return self.show_folder();
        }
        search.stale = true;
        search.outcome = None;
        self.stop();
        self.generation += 1;
        if self.folder.results {
            // What was selected was not found for this text.
            self.folder.clear_selection();
        }
        let generation = self.generation;
        Task::perform(tokio::time::sleep(TYPED), move |()| {
            (generation, super::Event::Search(Event::Due))
        })
    }

    /// Goes back to the files of the folder itself.
    pub fn end_search(&mut self) -> Task<Numbered> {
        let looked = self
            .search
            .as_ref()
            .is_some_and(|it| it.query(true).is_some());
        let task = if looked {
            self.show_folder()
        } else {
            Task::none()
        };
        self.search = None;
        task
    }

    fn show_folder(&mut self) -> Task<Numbered> {
        if self.folder.results {
            let selected = self.selected();
            let view = self.search.as_ref().map_or(self.folder.view, |it| it.view);
            self.folder = self.folder.next(self.location().clone(), view);
            self.folder.await_files(selected);
        }
        self.open()
    }

    /// Begins to look for the text, from the start if it has begun before.
    pub fn search_now(&mut self) -> Task<Numbered> {
        self.stop();
        let hidden = self.folder.show_hidden;
        let Some(search) = &mut self.search else {
            return Task::none();
        };
        let Some(query) = search.query(hidden) else {
            return Task::none();
        };
        let cancellable = gio::Cancellable::new();
        search.cancellable = cancellable.clone();
        search.outcome = None;
        search.stale = true;
        let scope = search.scope.clone();
        let everywhere = scope != Scope::Below;
        if !self.folder.results {
            search.view = self.folder.view;
        }
        if !self.folder.results || self.folder.everywhere != everywhere {
            self.folder = self.folder.for_results(everywhere);
        }
        self.generation += 1;
        self.slow = false;
        self.reload_due = false;
        let (generation, here) = (self.generation, self.location().clone());
        let (sender, found) = mpsc::unbounded();
        let work = work::run(move || {
            // Nobody waits any more when the tab is gone.
            let send = |event| drop(sender.unbounded_send(event));
            let found = |entries| send(Event::Found(entries));
            let folders = match scope {
                Scope::Below => vec![here],
                Scope::Everywhere { home } => search::everywhere(&home),
            };
            send(Event::Done(search::search(
                &folders,
                &query,
                &cancellable,
                found,
            )));
        });
        let broken = || Error::Other("The search failed unexpectedly".to_owned());
        let lost = stream::once(work)
            .filter_map(move |done| ready(done.is_none().then(|| Event::Done(Err(broken())))));
        let events = Task::stream(stream::select(found, lost))
            .map(move |event| (generation, super::Event::Search(event)));
        let slow = Task::perform(tokio::time::sleep(PATIENCE), move |()| {
            (generation, super::Event::Slow)
        });
        Task::batch([events, slow, self.find_free()])
    }

    pub(super) fn searched(&mut self, event: Event) -> Task<Numbered> {
        match event {
            Event::Due => return self.search_now(),
            Event::Found(entries) => {
                self.freshen();
                let before = self.folder.selected_count();
                self.folder.add(entries);
                if before == 0 && self.folder.selected_count() > 0 {
                    self.folder.reveal_cursor();
                }
            }
            Event::Done(Err(Error::Cancelled)) => {}
            Event::Done(done) => {
                self.freshen();
                self.slow = false;
                let outcome = match done {
                    Ok(outcome) => {
                        self.folder.add(Vec::new());
                        outcome
                    }
                    Err(error) => {
                        self.folder.fail(error);
                        Outcome::default()
                    }
                };
                self.folder.await_files(Vec::new());
                if let Some(search) = &mut self.search {
                    search.outcome = Some(outcome);
                }
                if let Some(scroll) = self.scroll.take() {
                    self.folder.scroll_to(scroll);
                }
            }
            Event::Again(asked, now) => {
                if self.search.as_ref().is_some_and(|search| !search.stale) {
                    let asked: HashSet<Location> = asked.into_iter().collect();
                    // More may have been found since.
                    let others = self.folder.entries().iter();
                    let others = others.filter(|entry| !asked.contains(&entry.location));
                    let entries = others.cloned().chain(now).collect();
                    self.folder.refill(entries);
                }
            }
        }
        Task::none()
    }

    /// Lets go of what was found for an earlier text.
    pub(super) fn freshen(&mut self) {
        // Until the search begins the folder itself is in view.
        if self.folder.results
            && let Some(search) = self.search.as_mut().filter(|search| search.stale)
        {
            search.stale = false;
            self.folder.empty();
        }
    }

    /// Looks whether the files found are still there.
    pub(super) fn look_again(&self) -> Task<Numbered> {
        let entries = self.folder.entries().to_vec();
        let asked: Vec<Location> = entries.iter().map(|it| it.location.clone()).collect();
        let generation = self.generation;
        let looked = work::run(move || search::look_again(entries, &gio::Cancellable::new()));
        Task::perform(looked, move |now| {
            let asked = if now.is_some() { asked } else { Vec::new() };
            let event = Event::Again(asked, now.unwrap_or_default());
            (generation, super::Event::Search(event))
        })
    }

    /// Follows the files found to where an operation moved them.
    pub fn follow(&mut self, change: &Change) {
        if self.folder.gathers()
            && let Change::Moved(pairs) = change
        {
            self.folder.relocate(pairs);
        }
    }

    pub(super) fn selected(&self) -> Vec<Location> {
        let selection = self.folder.selection();
        let locations = selection.into_iter().map(|entry| entry.location.clone());
        locations.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::Way;
    use super::*;
    use crate::app::folder::tests::entry;
    use crate::app::folder::{Pick, State};
    use crate::storage::views::Mode;

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    fn send(tab: &mut Tab, event: Event) {
        let event = (tab.generation, super::super::Event::Search(event));
        let _ = tab.update(event).unwrap();
    }

    fn found(tab: &mut Tab, files: &[(&str, &str)]) {
        let entries = files.iter().map(|(folder, name)| entry(&at(folder), name));
        send(tab, Event::Found(entries.collect()));
    }

    fn names(tab: &Tab) -> Vec<String> {
        let folder = &tab.folder;
        let all = (0..folder.len()).map(|position| folder.entry(position).name.clone());
        all.collect()
    }

    /// A tab in `/a`, with `x` found in it and below.
    fn searching() -> Tab {
        let mut tab = Tab::new(1, at("/a"), View::default(), false);
        tab.fill(vec![entry(&at("/a"), "x1"), entry(&at("/a"), "y")]);
        let _ = tab.begin_search(Scope::Below);
        let _ = tab.look_for("x".to_owned());
        assert_eq!(names(&tab), ["x1", "y"], "not before nothing more is typed");
        send(&mut tab, Event::Due);
        assert!(tab.folder.is_empty());
        found(&mut tab, &[("/a", "x1")]);
        found(&mut tab, &[("/a/b", "x0")]);
        tab
    }

    #[tokio::test]
    async fn results_come_in_and_the_folder_returns_as_it_was() {
        let mut tab = searching();
        assert_eq!(names(&tab), ["x0", "x1"]);
        assert_eq!(tab.folder.view.mode, Mode::List);
        assert_eq!(tab.search().unwrap().outcome, None);
        send(&mut tab, Event::Done(Ok(Outcome::default())));
        assert!(tab.search().unwrap().outcome.is_some());
        tab.folder.pick(1, Pick::Only);
        let _ = tab.end_search();
        assert!(tab.search().is_none() && !tab.folder.results);
        assert_eq!(tab.folder.view, View::default());
        tab.fill(vec![entry(&at("/a"), "x1"), entry(&at("/a"), "y")]);
        assert_eq!(tab.selected(), [at("/a/x1")]);
    }

    #[tokio::test]
    async fn another_text_replaces_what_was_found_and_late_results_are_dropped() {
        let mut tab = searching();
        let old = tab.generation;
        let _ = tab.look_for("x ".to_owned());
        assert_eq!(tab.generation, old, "it means the same");
        let _ = tab.look_for("x1".to_owned());
        let late = Event::Found(vec![entry(&at("/a"), "x9")]);
        let _ = tab.update((old, super::super::Event::Search(late)));
        assert_eq!(names(&tab), ["x0", "x1"], "in view until there is more");
        send(&mut tab, Event::Due);
        found(&mut tab, &[("/a", "x1")]);
        assert_eq!(names(&tab), ["x1"]);
        let _ = tab.look_for(String::new());
        assert!(!tab.folder.results && tab.is_loading());
        assert!(tab.search().is_some(), "the field stays");
    }

    #[tokio::test]
    async fn a_search_that_takes_its_time_shows_nothing_old() {
        let mut tab = searching();
        let _ = tab.look_for("z".to_owned());
        send(&mut tab, Event::Due);
        let slow = (tab.generation, super::super::Event::Slow);
        let _ = tab.update(slow).unwrap();
        assert!(tab.folder.is_empty() && tab.slow);
        send(&mut tab, Event::Done(Ok(Outcome::default())));
        assert_eq!(tab.folder.state, State::Ready);
    }

    #[tokio::test]
    async fn a_slow_folder_stays_when_a_search_is_only_prepared() {
        let mut tab = Tab::new(1, at("/a"), View::default(), false);
        tab.fill(vec![entry(&at("/a"), "x1")]);
        let _ = tab.begin_search(Scope::Below);
        let slow = (tab.generation, super::super::Event::Slow);
        let _ = tab.update(slow).unwrap();
        assert_eq!(names(&tab), ["x1"]);
        assert!(!tab.slow);
    }

    #[tokio::test]
    async fn searching_again_keeps_the_whole_selection() {
        let mut tab = searching();
        tab.folder.select_all();
        let _ = tab.search_now();
        found(&mut tab, &[("/a", "x1")]);
        found(&mut tab, &[("/a/b", "x0")]);
        assert_eq!(tab.selected().len(), 2);
        tab.folder.pick(0, Pick::Only);
        found(&mut tab, &[("/a/c", "x7")]);
        assert_eq!(
            tab.selected(),
            [at("/a/b/x0")],
            "what was picked since goes before"
        );
    }

    #[tokio::test]
    async fn a_search_goes_on_everywhere_and_back_below() {
        let mut tab = searching();
        let everywhere = Scope::Everywhere { home: at("/a") };
        let _ = tab.begin_search(everywhere.clone());
        assert_eq!(tab.search().unwrap().text, "x");
        assert!(tab.folder.common().is_none() && tab.folder.is_empty());
        found(&mut tab, &[("/b", "x2")]);
        tab.follow(&Change::Moved(vec![(at("/b/x2"), at("/c/x2"))]));
        assert_eq!(names(&tab), ["x2"], "it is still where was looked");
        let _ = tab.go(at("/b"), Way::To, View::default());
        let _ = tab.go(at("/a"), Way::Back, View::default());
        assert_eq!(tab.search().unwrap().scope, everywhere);
        assert!(tab.folder.everywhere);
        let _ = tab.begin_search(Scope::Below);
        assert_eq!(tab.folder.common(), Some(&at("/a")));
    }

    #[tokio::test]
    async fn another_scope_without_a_text_leaves_the_folder_alone() {
        let mut tab = Tab::new(1, at("/a"), View::default(), false);
        let _ = tab.open();
        let generation = tab.generation;
        let _ = tab.begin_search(Scope::Everywhere { home: at("/a") });
        assert_eq!(tab.generation, generation);
        assert!(tab.is_loading() && !tab.folder.results);
    }

    #[tokio::test]
    async fn back_returns_to_the_results() {
        let mut tab = searching();
        tab.folder.pick(0, Pick::Only);
        let _ = tab.go(at("/a/b"), Way::To, View::default());
        assert!(tab.search().is_none());
        let _ = tab.go(at("/a"), Way::Back, View::default());
        assert_eq!(tab.search().unwrap().text, "x");
        found(&mut tab, &[("/a/b", "x0"), ("/a", "x1")]);
        assert_eq!(tab.selected(), [at("/a/b/x0")]);
    }

    #[tokio::test]
    async fn files_found_are_followed_or_leave() {
        let mut tab = searching();
        tab.folder.pick(0, Pick::Only);
        tab.follow(&Change::Moved(vec![
            (at("/a/b/x0"), at("/a/b/z")),
            (at("/a/x1"), at("/elsewhere/x1")),
        ]));
        let asked = vec![at("/a/b/z"), at("/a/x1")];
        found(&mut tab, &[("/a/c", "x5")]);
        send(&mut tab, Event::Again(asked, vec![entry(&at("/a/b"), "z")]));
        assert_eq!(names(&tab), ["x5", "z"]);
        assert_eq!(tab.selected(), [at("/a/b/z")]);
    }
}
