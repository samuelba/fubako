//! The tabs of the window, and going from folder to folder in them.

use fubako_core::Location;
use iced::Task;

use super::keys::Command;
use super::tab::{self, Tab, Way};
use super::{App, Message};

/// The closed tabs that can be opened again.
const MOST_CLOSED: usize = 20;

impl App {
    pub(super) fn tab_event(&mut self, id: tab::Id, event: tab::Numbered) -> Task<Message> {
        let Some(tab) = self.find_tab(id) else {
            return Task::none();
        };
        let Ok(task) = tab.update(event) else {
            let nearest = nearest_folder(tab.location()).unwrap_or_else(|| self.home.clone());
            return self.go_in(id, nearest, Way::To);
        };
        let task = task.map(move |event| Message::Tab(id, event));
        if self.tab().id != id {
            return task;
        }
        self.match_again();
        Task::batch([task, self.name_made()])
    }

    pub(super) fn go(&mut self, location: Location, way: Way) -> Task<Message> {
        self.go_in(self.tab().id, location, way)
    }

    pub(super) fn revisit(&mut self, way: Way) -> Task<Message> {
        match self.tab().next(way).cloned() {
            Some(location) => self.go(location, way),
            None => Task::none(),
        }
    }

    pub(super) fn go_in(&mut self, id: tab::Id, location: Location, way: Way) -> Task<Message> {
        if id == self.tab().id {
            self.path = None;
            self.typed = None;
            self.renaming = None;
            self.menu = None;
        }
        let view = self.view_of(&location);
        let Some(tab) = self.find_tab(id) else {
            return Task::none();
        };
        let task = if way == Way::To && *tab.location() == location {
            tab.reload()
        } else {
            tab.go(location, way, view)
        };
        task.map(move |event| Message::Tab(id, event))
    }

    /// Opens a tab after the current one and shows it.
    pub(super) fn open_tab(&mut self, location: Location) -> Task<Message> {
        self.behind = 0;
        let task = self.open_tab_behind(location);
        self.show_tab((self.current + 1).min(self.tabs.len() - 1));
        task
    }

    /// Opens a tab after the current one and those already opened from it, so that several
    /// stand in the order they were opened.
    pub(super) fn open_tab_behind(&mut self, location: Location) -> Task<Message> {
        let id = self.next_tab;
        self.next_tab += 1;
        let view = self.view_of(&location);
        let mut tab = Tab::new(id, location, view, self.settings.show_hidden);
        if let Some(current) = self.tabs.get(self.current) {
            tab.folder.size = current.folder.size;
        }
        let task = tab.open().map(move |event| Message::Tab(id, event));
        let place = self.current + 1 + self.behind;
        self.tabs.insert(place.min(self.tabs.len()), tab);
        self.behind += 1;
        task
    }

    pub(super) fn show_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.path = None;
            self.renaming = None;
            self.menu = None;
            self.end_typing();
            self.current = index;
            self.behind = 0;
        }
    }

    pub(super) fn close_tab(&mut self, id: tab::Id) -> Task<Message> {
        if self.tabs.len() == 1 {
            return self.command(Command::Quit);
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return Task::none();
        };
        self.path = None;
        self.renaming = None;
        self.menu = None;
        self.end_typing();
        let tab = self.tabs.remove(index);
        self.behind = 0;
        self.closed.push(tab.location().clone());
        let surplus = self.closed.len().saturating_sub(MOST_CLOSED);
        self.closed.drain(..surplus);
        if index < self.current || self.current == self.tabs.len() {
            self.current -= 1;
        }
        Task::none()
    }
}

/// The folder closest above `location` that is still there.
pub(super) fn nearest_folder(location: &Location) -> Option<Location> {
    let mut above = location.parent()?;
    while above.path().is_some_and(|path| !path.is_dir()) {
        above = above.parent()?;
    }
    Some(above)
}
