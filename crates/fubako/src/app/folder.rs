//! A folder on screen: its files in order, which of them are selected, and where the keyboard is.
//!
//! Files are addressed by *position*, their place in the order shown. The selection sticks to the
//! files, so it survives sorting, filtering and changes on disk.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fubako_core::sieve::Sieve;
use fubako_core::{Entry, Error, Location, jump};
use iced::{Rectangle, Size};

use super::geometry::{Geometry, Step};
use crate::storage::views::{Mode, View};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Loading,
    Ready,
    Failed(Error),
}

/// How a click or step changes the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// Selects only this file.
    Only,
    /// Adds the file, or takes it out.
    Toggle,
    /// Selects everything from the last picked file to this one.
    Range,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub location: Location,
    pub state: State,
    pub view: View,
    /// How far down it is scrolled.
    pub scroll: f32,
    /// The room it is drawn in.
    pub size: Size,
    pub show_hidden: bool,
    /// The files were found in the folder and below it.
    pub results: bool,
    /// They may also be elsewhere.
    pub everywhere: bool,
    /// What is wanted of the files, if not all.
    sieve: Option<Arc<Sieve>>,
    /// How many it holds back.
    held_back: usize,
    entries: Vec<Entry>,
    /// The entries shown, in order.
    shown: Vec<usize>,
    selected: HashSet<usize>,
    /// The file the keyboard is at.
    cursor: Option<usize>,
    /// The file a range starts from.
    anchor: Option<usize>,
    /// Only names with this in them are shown.
    filter: String,
    /// To be selected once they are listed.
    awaited: Vec<Location>,
    /// The selection when a rubber band started.
    before_band: HashSet<usize>,
}

impl Folder {
    pub fn new(location: Location, view: View, show_hidden: bool) -> Self {
        Self {
            location,
            state: State::Loading,
            view,
            scroll: 0.0,
            size: Size::new(800.0, 600.0),
            show_hidden,
            results: false,
            everywhere: false,
            sieve: None,
            held_back: 0,
            entries: Vec::new(),
            shown: Vec::new(),
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            filter: String::new(),
            awaited: Vec::new(),
            before_band: HashSet::new(),
        }
    }

    /// Another folder in place of this one, shown as this one is.
    #[must_use]
    pub fn next(&self, location: Location, view: View) -> Self {
        Self {
            size: self.size,
            sieve: self.sieve.clone(),
            ..Self::new(location, view, self.show_hidden)
        }
    }

    /// Whether the files are in many folders.
    pub fn gathers(&self) -> bool {
        self.results || self.location.is_favorites()
    }

    /// The folder that all the files are in or below, if there is one.
    pub fn common(&self) -> Option<&Location> {
        (!self.everywhere && !self.location.is_favorites()).then_some(&self.location)
    }

    /// The same folder, to take in files found in it and below, or `everywhere`.
    #[must_use]
    pub fn for_results(&self, everywhere: bool) -> Self {
        let view = View {
            mode: Mode::List,
            ..self.view
        };
        Self {
            results: true,
            everywhere,
            ..self.next(self.location.clone(), view)
        }
    }

    /// Lets go of the files, to be filled again. Those selected will be again if they return.
    pub fn empty(&mut self) {
        let selected = self.selection().into_iter();
        let selected = selected.map(|entry| entry.location.clone()).collect();
        let awaited = std::mem::take(&mut self.awaited);
        *self = Self {
            results: self.results,
            everywhere: self.everywhere,
            awaited: if awaited.is_empty() {
                selected
            } else {
                awaited
            },
            filter: std::mem::take(&mut self.filter),
            ..self.next(self.location.clone(), self.view)
        };
    }

    /// Takes in more files beside those that are there.
    pub fn add(&mut self, entries: Vec<Entry>) {
        self.entries.extend(entries);
        self.state = State::Ready;
        self.arrange();
        self.find_awaited();
    }

    /// Takes in `entries` in place of those that are there, if there are any.
    pub fn refill(&mut self, entries: Vec<Entry>) {
        if self.state == State::Ready {
            self.fill(entries);
        }
    }

    /// Follows files that went from the first place to the second, unless that is elsewhere.
    pub fn relocate(&mut self, pairs: &[(Location, Location)]) {
        let places = self.entries.iter().enumerate();
        let mut places: HashMap<Location, usize> = places
            .map(|(index, entry)| (entry.location.clone(), index))
            .collect();
        // One after another, as a file may have taken the place another left.
        for (from, to) in pairs {
            if let Some(index) = places.remove(from)
                && self.common().is_none_or(|folder| to.is_within(folder))
            {
                self.entries[index].location = to.clone();
                places.insert(to.clone(), index);
            }
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Takes in what is in the folder now.
    pub fn fill(&mut self, entries: Vec<Entry>) {
        let old = std::mem::replace(&mut self.entries, entries);
        let places: HashMap<&Location, usize> = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (&entry.location, index))
            .collect();
        let now = |index: usize| places.get(&old[index].location).copied();
        self.selected = self.selected.iter().filter_map(|i| now(*i)).collect();
        self.before_band = self.before_band.iter().filter_map(|i| now(*i)).collect();
        let lost = self.cursor.filter(|cursor| now(*cursor).is_none());
        let lost = lost.and_then(|cursor| self.shown.iter().position(|index| *index == cursor));
        self.cursor = self.cursor.and_then(now);
        self.anchor = self.anchor.and_then(now);
        self.state = State::Ready;
        self.arrange();
        // Where the cursor's file went, the next one takes its place.
        if let Some(position) = lost {
            let last = self.shown.len().checked_sub(1);
            self.cursor = last.map(|last| self.shown[position.min(last)]);
            self.anchor = self.cursor;
        }
        self.scroll = self.scroll.min(self.geometry().furthest());
        self.find_awaited();
    }

    pub fn fail(&mut self, error: Error) {
        self.fill(Vec::new());
        self.state = State::Failed(error);
    }

    /// Selects these as soon as they are listed.
    pub fn await_files(&mut self, files: Vec<Location>) {
        self.awaited = files;
        if self.state == State::Ready {
            self.find_awaited();
        }
    }

    fn find_awaited(&mut self) {
        if self.awaited.is_empty() {
            return;
        }
        let awaited: HashSet<&Location> = self.awaited.iter().collect();
        let found: Vec<usize> = (0..self.shown.len())
            .filter(|position| awaited.contains(&self.entry(*position).location))
            .collect();
        let Some(first) = found.first().copied() else {
            return;
        };
        let awaited = std::mem::take(&mut self.awaited);
        self.pick(first, Pick::Only);
        self.selected = found.iter().map(|position| self.shown[*position]).collect();
        if self.results {
            // The others may be found later.
            self.awaited = awaited;
        }
    }

    /// Puts the files in order again after a change to the view, the filter or the entries.
    pub fn arrange(&mut self) {
        let sieve = self.sieve.as_deref();
        let wanted: Vec<usize> = (0..self.entries.len())
            .filter(|index| sieve.is_none_or(|sieve| sieve.passes(&self.entries[*index])))
            .collect();
        self.held_back = self.entries.len() - wanted.len();
        let mut shown: Vec<usize> = wanted
            .into_iter()
            .filter(|index| {
                let entry = &self.entries[*index];
                self.show_hidden || !entry.hidden || self.location.is_trash()
            })
            .collect();
        if !self.filter.is_empty() {
            let matches = self.matching(&shown, &self.filter);
            shown = matches.into_iter().map(|place| shown[place]).collect();
        }
        let sort = self.view.sort;
        shown.sort_by(|a, b| {
            let (a, b) = (&self.entries[*a], &self.entries[*b]);
            // Among files found in many folders there is no top.
            let pins = b.pinned.cmp(&a.pinned);
            let pins = if self.gathers() {
                Ordering::Equal
            } else {
                pins
            };
            pins.then_with(|| sort.compare(a, b))
        });
        self.shown = shown;
        // What is not shown must not be selected: it could be deleted without being seen.
        let visible: HashSet<usize> = self.shown.iter().copied().collect();
        self.selected.retain(|index| visible.contains(index));
        self.cursor = self.cursor.filter(|index| visible.contains(index));
        self.anchor = self.anchor.filter(|index| visible.contains(index));
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: String) {
        if self.filter != filter {
            self.filter = filter;
            self.arrange();
            self.scroll = self.scroll.min(self.geometry().furthest());
        }
    }

    /// Shows only what passes, from now on.
    pub fn sift(&mut self, sieve: Option<Arc<Sieve>>) {
        self.sieve = sieve;
        self.arrange();
        self.scroll = self.scroll.min(self.geometry().furthest());
    }

    /// How many files are not of the kind wanted.
    pub fn held_back(&self) -> usize {
        self.held_back
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// How many files the current settings hide.
    pub fn hidden(&self) -> usize {
        self.entries.len() - self.held_back - self.shown.len()
    }

    pub fn entry(&self, position: usize) -> &Entry {
        &self.entries[self.shown[position]]
    }

    pub fn get(&self, position: usize) -> Option<&Entry> {
        self.shown.get(position).map(|index| &self.entries[*index])
    }

    /// Where a file is shown, if it is.
    pub fn position(&self, file: &Location) -> Option<usize> {
        (0..self.len()).find(|position| self.entry(*position).location == *file)
    }

    /// True if there is a file with this name, shown or not.
    pub fn has_name(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.name == name)
    }

    /// True if `file` cannot have this name because there is another with it.
    pub fn is_taken(&self, file: &Location, name: &str) -> bool {
        let folder = file.parent();
        let same = |entry: &Entry| entry.name == name && entry.location.parent() == folder;
        self.entries.iter().any(same)
    }

    pub fn is_selected(&self, position: usize) -> bool {
        self.selected.contains(&self.shown[position])
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    /// The selected file, if it is a single one.
    pub fn only_selected(&self) -> Option<&Entry> {
        let mut selected = self.selected.iter();
        let only = selected.next().filter(|_| self.selected.len() == 1)?;
        self.entries.get(*only)
    }

    /// The selected files, in the order shown.
    pub fn selection(&self) -> Vec<&Entry> {
        self.shown
            .iter()
            .filter(|index| self.selected.contains(index))
            .map(|index| &self.entries[*index])
            .collect()
    }

    /// True at the file the keyboard is at.
    pub fn is_cursor(&self, position: usize) -> bool {
        self.cursor == Some(self.shown[position])
    }

    pub fn cursor(&self) -> Option<usize> {
        self.place(self.cursor?)
    }

    fn place(&self, index: usize) -> Option<usize> {
        self.shown.iter().position(|shown| *shown == index)
    }

    pub fn geometry(&self) -> Geometry {
        Geometry::new(&self.view, self.size, self.shown.len())
    }

    pub fn pick(&mut self, position: usize, pick: Pick) {
        let Some(index) = self.shown.get(position).copied() else {
            return;
        };
        // Whoever selects something else no longer waits for a file.
        self.awaited.clear();
        match pick {
            Pick::Only => self.selected = HashSet::from([index]),
            Pick::Toggle => {
                if !self.selected.remove(&index) {
                    self.selected.insert(index);
                }
            }
            Pick::Range => {
                let start = self.anchor.and_then(|anchor| self.place(anchor));
                let start = start.unwrap_or(position);
                let range = start.min(position)..=start.max(position);
                self.selected = self.shown[range].iter().copied().collect();
            }
        }
        self.cursor = Some(index);
        if pick != Pick::Range || self.anchor.is_none() {
            self.anchor = Some(index);
        }
    }

    pub fn clear_selection(&mut self) {
        self.awaited.clear();
        self.selected.clear();
        self.anchor = self.cursor;
    }

    pub fn select_all(&mut self) {
        self.awaited.clear();
        self.selected = self.shown.iter().copied().collect();
    }

    pub fn invert_selection(&mut self) {
        self.awaited.clear();
        let turned = self
            .shown
            .iter()
            .filter(|index| !self.selected.contains(index));
        self.selected = turned.copied().collect();
    }

    /// Begins a rubber band, which adds to the selection if it is to `keep` it.
    pub fn start_band(&mut self, keep: bool) {
        self.awaited.clear();
        if !keep {
            self.selected.clear();
        }
        self.before_band.clone_from(&self.selected);
    }

    /// Selects what the rubber band touches; what was selected before it is turned around.
    pub fn stretch_band(&mut self, area: Rectangle) {
        let touched = self.geometry().within(area);
        let touched: HashSet<usize> = touched.into_iter().map(|at| self.shown[at]).collect();
        self.selected = self
            .before_band
            .symmetric_difference(&touched)
            .copied()
            .collect();
    }

    /// Moves the keyboard, extending the selection if `extend`, and scrolls along.
    pub fn step(&mut self, step: Step, extend: bool) {
        if self.shown.is_empty() {
            return;
        }
        let position = match self.cursor() {
            Some(cursor) => self.geometry().step(cursor, step),
            None if matches!(step, Step::Last) => self.shown.len() - 1,
            None => 0,
        };
        let pick = if extend { Pick::Range } else { Pick::Only };
        self.pick(position, pick);
        self.reveal(position);
    }

    pub fn reveal(&mut self, position: usize) {
        self.scroll = self.geometry().reveal(position, self.scroll);
    }

    pub fn reveal_cursor(&mut self) {
        if let Some(position) = self.cursor() {
            self.reveal(position);
        }
    }

    /// The files whose names match what was typed, best first.
    pub fn matches(&self, typed: &str) -> Vec<usize> {
        self.matching(&self.shown, typed)
    }

    /// The places in `files` of those that match, by the name shown or that of the file.
    fn matching(&self, files: &[usize], typed: &str) -> Vec<usize> {
        let entries = || files.iter().map(|index| &self.entries[*index]);
        let launchers: Vec<(usize, Cow<'_, str>)> = entries()
            .enumerate()
            .filter(|(_, entry)| entry.launcher.is_some())
            .map(|(place, entry)| (place, entry.folded_name()))
            .collect();
        let names = entries().map(|entry| &*entry.folded);
        let names = names.chain(launchers.iter().map(|(_, name)| &**name));
        let mut found = jump::matches(names, typed);
        if !launchers.is_empty() {
            let mut known = HashSet::new();
            for place in &mut found {
                if let Some(beyond) = place.checked_sub(files.len()) {
                    *place = launchers[beyond].0;
                }
            }
            found.retain(|place| known.insert(*place));
        }
        found
    }

    pub fn scroll_to(&mut self, scroll: f32) {
        self.scroll = scroll.clamp(0.0, self.geometry().furthest());
    }

    /// Follows a change of the room it has, keeping the files at the top where they are.
    pub fn resize(&mut self, size: Size) {
        let first = self.geometry().visible(self.scroll).start;
        let columns = self.geometry().columns;
        self.size = size;
        if self.geometry().columns != columns && first > 0 && first < self.shown.len() {
            self.scroll = self.geometry().cell(first).y;
        }
        self.scroll = self.scroll.min(self.geometry().furthest());
    }
}

#[cfg(test)]
pub mod tests {
    use fubako_core::Kind;
    use fubako_core::sort::SortBy;

    use super::*;

    pub fn entry(folder: &Location, name: &str) -> Entry {
        let (name, kind) = match name.strip_suffix('/') {
            Some(name) => (name, Kind::Folder),
            None => (name, Kind::File),
        };
        Entry {
            location: folder.join(name),
            name: name.to_owned(),
            folded: fubako_core::fold::fold(name),
            kind,
            content_type: match kind {
                Kind::Folder => "inode/directory".into(),
                Kind::File => "text/plain".into(),
            },
            size: (kind == Kind::File).then_some(name.len() as u64 * 1000),
            modified: Some(1_790_000_000),
            created: None,
            accessed: None,
            hidden: name.starts_with('.'),
            link: None,
            mode: None,
            owner: None,
            group: None,
            target: None,
            guard: None,
            pinned: false,
            trashed: None,
            launcher: None,
        }
    }

    fn entries(names: &[&str]) -> Vec<Entry> {
        let folder = Location::local("/test");
        names.iter().map(|name| entry(&folder, name)).collect()
    }

    fn folder(names: &[&str]) -> Folder {
        let mut folder = Folder::new(Location::local("/test"), View::default(), false);
        folder.fill(entries(names));
        folder
    }

    fn names(entries: &[&Entry]) -> Vec<String> {
        entries.iter().map(|entry| entry.name.clone()).collect()
    }

    fn selected(folder: &Folder) -> Vec<String> {
        names(&folder.selection())
    }

    #[test]
    fn launchers_match_by_both_their_names() {
        let mut files = entries(&["a", "org.draw.desktop", "paper"]);
        files[1].folded = "paint".to_owned();
        files[1].launcher = Some(Box::new(fubako_core::launcher::Launcher {
            name: "Paint".to_owned(),
            icon: None,
        }));
        let mut folder = folder(&[]);
        folder.fill(files);
        for (typed, found) in [
            ("pai", &["org.draw.desktop"] as &[_]),
            ("org", &["org.draw.desktop"]),
            ("pa", &["org.draw.desktop", "paper"]),
            ("p", &["org.draw.desktop", "paper"]),
        ] {
            let matches = folder.matches(typed).into_iter();
            let matches: Vec<&Entry> = matches.map(|at| folder.entry(at)).collect();
            assert_eq!(names(&matches), found, "{typed}");
        }
        folder.set_filter("org".to_owned());
        assert_eq!(folder.len(), 1);
    }

    #[test]
    fn hidden_files_are_counted_but_not_shown() {
        let mut folder = folder(&["b", ".x", "a"]);
        assert_eq!((folder.len(), folder.hidden()), (2, 1));
        folder.show_hidden = true;
        folder.arrange();
        assert_eq!((folder.len(), folder.hidden()), (3, 0));
    }

    #[test]
    fn pinned_files_come_first_whatever_the_order() {
        let mut entries = entries(&["a", "b/", "c/", "d"]);
        entries[2].pinned = true;
        entries[3].pinned = true;
        let mut folder = Folder::new(Location::local("/test"), View::default(), false);
        folder.fill(entries.clone());
        let order = |folder: &Folder| -> Vec<String> {
            let shown = (0..folder.len()).map(|position| folder.entry(position).name.clone());
            shown.collect()
        };
        assert_eq!(order(&folder), ["c", "d", "b", "a"]);
        folder.view.sort = folder.view.sort.toggled(SortBy::Name);
        folder.arrange();
        assert_eq!(order(&folder), ["c", "d", "b", "a"], "folders stay first");
        let mut found = folder.for_results(false);
        found.fill(entries);
        assert_eq!(order(&found), ["c", "b", "d", "a"], "not among results");
    }

    #[test]
    fn clicks_select_as_everywhere() {
        let mut folder = folder(&["a", "b", "c", "d", "e"]);
        folder.pick(1, Pick::Only);
        folder.pick(3, Pick::Range);
        assert_eq!(selected(&folder), ["b", "c", "d"]);
        folder.pick(0, Pick::Range);
        assert_eq!(selected(&folder), ["a", "b"], "from the same start");
        folder.pick(4, Pick::Toggle);
        assert_eq!(selected(&folder), ["a", "b", "e"]);
        folder.pick(4, Pick::Toggle);
        assert_eq!(selected(&folder), ["a", "b"]);
        folder.invert_selection();
        assert_eq!(selected(&folder), ["c", "d", "e"]);
        folder.pick(99, Pick::Only);
        assert_eq!(folder.selected_count(), 3);
    }

    #[test]
    fn the_selection_sticks_to_the_files() {
        let mut folder = folder(&["a", "b", "c"]);
        folder.pick(1, Pick::Only);
        folder.fill(entries(&["0", "a", "b", "c"]));
        assert_eq!(selected(&folder), ["b"]);
        assert_eq!(folder.cursor(), Some(2));
        folder.view.sort = folder.view.sort.toggled(SortBy::Name);
        folder.arrange();
        assert_eq!(selected(&folder), ["b"]);
        assert_eq!(folder.cursor(), Some(1));
    }

    #[test]
    fn after_a_deletion_the_keyboard_is_at_the_next_file() {
        let mut folder = folder(&["a", "b", "c"]);
        folder.pick(1, Pick::Only);
        folder.fill(entries(&["a", "c"]));
        assert_eq!(folder.selected_count(), 0);
        assert_eq!(folder.cursor(), Some(1));
        folder.fill(entries(&["a"]));
        assert_eq!(folder.cursor(), Some(0));
        folder.fill(Vec::new());
        assert_eq!(folder.cursor(), None);
    }

    #[test]
    fn nothing_out_of_sight_stays_selected() {
        let mut folder = folder(&["apple", "banana"]);
        folder.select_all();
        folder.set_filter("ban".to_owned());
        assert_eq!(selected(&folder), ["banana"]);
        folder.set_filter(String::new());
        assert_eq!(selected(&folder), ["banana"]);
        assert_eq!(folder.len(), 2);
    }

    #[test]
    fn a_rubber_band_adds_to_what_was_kept() {
        let mut folder = folder(&["a", "b", "c", "d"]);
        folder.pick(0, Pick::Only);
        let over = |folder: &Folder, from: usize, to: usize| {
            let geometry = folder.geometry();
            geometry.icon_place(from).union(&geometry.icon_place(to))
        };
        folder.start_band(true);
        folder.stretch_band(over(&folder, 2, 3));
        assert_eq!(selected(&folder), ["a", "c", "d"]);
        folder.stretch_band(over(&folder, 2, 2));
        assert_eq!(selected(&folder), ["a", "c"], "it can shrink again");
        folder.start_band(false);
        folder.stretch_band(over(&folder, 1, 1));
        assert_eq!(selected(&folder), ["b"]);
    }

    #[test]
    fn steps_start_at_the_first_file_and_can_extend() {
        let mut folder = folder(&["a", "b", "c"]);
        folder.step(Step::Right, false);
        assert_eq!(selected(&folder), ["a"]);
        folder.step(Step::Right, true);
        folder.step(Step::Right, true);
        assert_eq!(selected(&folder), ["a", "b", "c"]);
        folder.step(Step::Left, true);
        assert_eq!(selected(&folder), ["a", "b"]);
        let mut empty = self::folder(&[]);
        empty.step(Step::Down, false);
        assert_eq!(empty.cursor(), None);
    }

    #[test]
    fn awaited_files_are_selected_when_they_come() {
        let mut folder = folder(&["a"]);
        folder.await_files(vec![Location::local("/test/new")]);
        assert_eq!(folder.selected_count(), 0);
        folder.fill(entries(&["a", "new"]));
        assert_eq!(selected(&folder), ["new"]);
        folder.pick(0, Pick::Only);
        folder.fill(entries(&["a", "b", "new"]));
        assert_eq!(selected(&folder), ["a"], "only once");
    }

    #[test]
    fn matches_come_in_the_order_shown() {
        let folder = folder(&["beta", "alphabet", "bet/", "x"]);
        assert_eq!(folder.matches("BET"), [0, 2, 1]);
    }

    #[test]
    fn a_selection_made_since_is_not_given_up_for_an_awaited_file() {
        let at = Location::local("/x");
        let mut folder = Folder::new(at.clone(), View::default(), false);
        let entries = || vec![entry(&at, ".late"), entry(&at, "a"), entry(&at, "b")];
        folder.await_files(vec![at.join(".late")]);
        folder.fill(entries());
        folder.pick(1, Pick::Only);
        folder.show_hidden = true;
        folder.fill(entries());
        let selected: Vec<_> = folder.selection().iter().map(|e| e.name.clone()).collect();
        assert_eq!(selected, ["b"]);
    }

    #[test]
    fn a_new_width_keeps_the_place() {
        let many: Vec<String> = (0..500).map(|index| format!("{index:03}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut folder = folder(&many);
        folder.scroll_to(3000.0);
        let first = folder.geometry().visible(folder.scroll).start;
        folder.resize(Size::new(400.0, 600.0));
        let visible = folder.geometry().visible(folder.scroll);
        assert!(visible.contains(&first));
        folder.fill(entries(&["a"]));
        assert_eq!(folder.scroll, 0.0);
    }
}
