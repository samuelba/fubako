//! Going where the path bar says.

use fubako_core::{Error, Location, complete, list};
use iced::{Task, keyboard};

use super::keys::Command;
use super::tab::Way;
use super::{App, Message, pathbar};
use crate::work;

impl App {
    pub(super) fn edit_path(&mut self, text: Option<String>) -> Task<Message> {
        self.typed = None;
        self.renaming = None;
        let current = self.tab().location().clone();
        let select = text.is_none();
        let text = text.unwrap_or_else(|| current.display());
        let files = self.settings.complete_files;
        let (editing, task) = pathbar::Editing::start(text, select, current, files);
        self.path = Some(editing);
        task.map(Message::Path)
    }

    /// Edits the path so that typing goes on to what is in the folder.
    pub(super) fn extend_path(&mut self) -> Task<Message> {
        self.end_typing();
        let current = self.tab().location().clone();
        let mut text = current.display();
        if !text.ends_with('/') {
            text.push('/');
        }
        let task = self.edit_path(Some(text));
        if let Some(path) = &mut self.path {
            path.target = Some(current);
        }
        task
    }

    pub(super) fn path_key(&mut self, key: &keyboard::Key) -> Task<Message> {
        use keyboard::key::Named;
        if self.is_blocked() {
            return self.dialog_key(key);
        }
        if *key == keyboard::Key::Named(Named::Escape) {
            if self.renaming.take().is_some() {
                return Task::none();
            }
            if self.path.is_none() && self.tab().search().is_some() {
                return self.end_search();
            }
            if self.path.is_none() && self.choosing.is_some() {
                return self.command(Command::Escape);
            }
        }
        let Some(path) = &mut self.path else {
            return Task::none();
        };
        let event = match key {
            keyboard::Key::Named(Named::Tab) => pathbar::Event::Accept(None),
            keyboard::Key::Named(Named::ArrowDown) => pathbar::Event::Mark(1),
            keyboard::Key::Named(Named::ArrowUp) => pathbar::Event::Mark(-1),
            keyboard::Key::Named(Named::Escape) => {
                self.path = None;
                return Task::none();
            }
            _ => return Task::none(),
        };
        path.update(event).map(Message::Path)
    }

    pub(super) fn path_done(&mut self) -> Task<Message> {
        let current = self.tab().location().clone();
        let Some(path) = &mut self.path else {
            return Task::none();
        };
        // Spaces around a path are mostly pasted along, but a name may have them too.
        let mut meant: Vec<Location> = match &path.target {
            Some(target) => vec![target.clone()],
            None => [path.shown.as_str(), path.shown.trim()]
                .into_iter()
                .filter_map(|text| complete::resolve(text, &current))
                .collect(),
        };
        meant.dedup();
        let Some(last) = meant.pop() else {
            return Task::none();
        };
        self.paths_asked += 1;
        let number = self.paths_asked;
        path.pending = Some(number);
        let asked = last.clone();
        let found = work::run(move || {
            let is_folder = |location: &Location| {
                let entry = list::entry(location, &gio::Cancellable::new());
                entry.map(|entry| entry.is_folder())
            };
            for location in meant {
                if let Ok(folder) = is_folder(&location) {
                    return (location, Ok(folder));
                }
            }
            let found = is_folder(&asked);
            (asked, found)
        });
        Task::perform(found, move |found| {
            let (location, found) = found.unwrap_or((last.clone(), Err(Error::Cancelled)));
            Message::PathFound(number, location, found)
        })
    }

    pub(super) fn path_found(
        &mut self,
        number: u64,
        location: Location,
        found: Result<bool, Error>,
    ) -> Task<Message> {
        // The path was left or changed meanwhile, so nobody waits for this.
        let Some(path) = self
            .path
            .as_mut()
            .filter(|path| path.pending == Some(number))
        else {
            return Task::none();
        };
        path.pending = None;
        match (found, location.parent()) {
            (Ok(false), Some(parent)) => {
                let task = self.go(parent, Way::To);
                self.tab_mut().folder.await_files(vec![location]);
                task
            }
            (Err(error), _) if location.is_local() => {
                path.error = Some(error.to_string());
                Task::none()
            }
            // What is wrong with a server is told in place of its files.
            _ => self.go(location, Way::To),
        }
    }
}
