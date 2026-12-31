//! How folders look: as a grid or list, how large, and in which order.

use std::time::Duration;

use fubako_core::Location;
use fubako_core::sort::SortBy;
use iced::Task;

use super::{App, Message};
use crate::storage::views::{Columns, View};

/// How long a change of view waits to be saved, as more are likely to follow.
const SAVE_AFTER: Duration = Duration::from_millis(500);

impl App {
    pub(super) fn view_of(&self, location: &Location) -> View {
        let own = self.settings.remember_views;
        let own = own.then(|| self.views.get(location)).flatten();
        own.unwrap_or(self.settings.view)
    }

    /// Changes how the current folder looks, and remembers it for this folder or for all.
    pub(super) fn set_view(&mut self, view: View) -> Task<Message> {
        let folder = &mut self.tab_mut().folder;
        if folder.view == view {
            return Task::none();
        }
        let sorted = folder.view.sort != view.sort;
        folder.view = view;
        if sorted {
            folder.arrange();
        }
        folder.scroll_to(folder.scroll);
        folder.reveal_cursor();
        if folder.results {
            // How the files found look says nothing about the folder.
            self.match_again();
            return Task::none();
        }
        let location = folder.location.clone();
        if self.settings.remember_views {
            self.views.set(&location, view, self.settings.view);
        } else {
            self.settings.view = view;
        }
        if sorted {
            self.match_again();
        }
        self.view_changes += 1;
        let number = self.view_changes;
        Task::perform(tokio::time::sleep(SAVE_AFTER), move |()| {
            Message::SaveViews(number)
        })
    }

    pub(super) fn sort_by(&mut self, by: SortBy) -> Task<Message> {
        let view = self.tab().folder.view;
        let sort = view.sort.toggled(by);
        self.set_view(View { sort, ..view })
    }

    pub(super) fn show_columns(&mut self, columns: Columns) -> Task<Message> {
        let view = self.tab().folder.view;
        self.set_view(View { columns, ..view })
    }

    /// Saves how folders look when it is called.
    pub(super) fn save_views(&mut self) -> impl FnOnce() + Send + use<> {
        let views = self.views.save();
        let own = (!self.settings.remember_views).then(|| self.settings.clone());
        move || {
            views();
            if let Some(mut settings) = own {
                let view = settings.view;
                settings.change(|settings| settings.view = view);
            }
        }
    }

    pub(super) fn toggle_hidden(&mut self) -> Task<Message> {
        let show_hidden = !self.settings.show_hidden;
        self.settings
            .change(|settings| settings.show_hidden = show_hidden);
        let mut searches = Vec::new();
        for tab in &mut self.tabs {
            tab.folder.show_hidden = show_hidden;
            tab.folder.arrange();
            tab.folder.scroll_to(tab.folder.scroll);
            if tab.folder.results {
                let id = tab.id;
                searches.push(tab.search_now().map(move |event| Message::Tab(id, event)));
            }
        }
        Task::batch(searches)
    }
}
