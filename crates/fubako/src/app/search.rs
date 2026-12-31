//! The search for files in a folder and below, which starts only when it is asked for.

use std::collections::HashSet;

use fubako_core::{Location, search::MOST};
use fubako_ui::icon::Icon;
use fubako_ui::{space, widget};
use iced::widget::{Id, container, operation, row, space as gap, stack, text, text_input};
use iced::{Alignment, Element, Length, Padding, Task};

use super::folder::{Pick, State};
use super::keys::Command;
use super::tab::{Scope, Search, Tab};
use super::{App, Message, format, pathbar, style};

fn field() -> Id {
    Id::new("search")
}

impl App {
    pub(super) fn begin_search(&mut self, command: Command) -> Task<Message> {
        let scope = match command {
            Command::SearchEverywhere => Scope::Everywhere {
                home: self.home.clone(),
            },
            _ => Scope::Below,
        };
        self.path = None;
        self.renaming = None;
        let tab = self.tab_mut();
        let id = tab.id;
        let search = tab.begin_search(scope);
        let search = search.map(move |event| Message::Tab(id, event));
        let focus = operation::focus(field()).chain(operation::select_all(field()));
        Task::batch([focus, search])
    }

    pub(super) fn end_search(&mut self) -> Task<Message> {
        self.end_typing();
        let tab = self.tab_mut();
        let id = tab.id;
        tab.end_search().map(move |event| Message::Tab(id, event))
    }

    pub(super) fn search_typed(&mut self, text: String) -> Task<Message> {
        self.end_typing();
        let tab = self.tab_mut();
        let id = tab.id;
        tab.look_for(text).map(move |event| Message::Tab(id, event))
    }

    /// Opens what is selected, or goes to the first file found.
    pub(super) fn search_done(&mut self) -> Task<Message> {
        let tab = self.tab_mut();
        if !tab.folder.results || tab.search().is_some_and(|search| search.stale) {
            return Task::none();
        }
        if tab.folder.selected_count() > 0 {
            return self.open_selection(false);
        }
        tab.folder.pick(0, Pick::Only);
        tab.folder.reveal(0);
        // The keys are for the files now; there is no such field.
        operation::focus(Id::new("files"))
    }

    /// Where something made from the selected files goes: beside them.
    pub(super) fn beside(&self) -> Location {
        let folder = &self.tab().folder;
        let first = folder.selection().first().map(|entry| &entry.location);
        let beside = first
            .filter(|_| folder.gathers())
            .and_then(Location::parent);
        beside.unwrap_or_else(|| folder.location.clone())
    }

    /// The field in place of the path bar.
    pub(super) fn search_field<'a>(&self, search: &'a Search) -> Element<'a, Message> {
        let palette = self.palette;
        let everywhere = search.scope != Scope::Below;
        let hint = match search.scope {
            Scope::Below => {
                let name = self.name_of(self.tab().location());
                format!("Search in “{name}” and below")
            }
            Scope::Everywhere { .. } => "Search everywhere on this computer".to_owned(),
        };
        let input = text_input(&hint, &search.text)
            .id(field())
            .on_input(Message::SearchTyped)
            .on_submit(Message::SearchDone)
            .size(13)
            .padding(Padding {
                top: 8.5,
                bottom: 8.5,
                left: 34.0,
                right: if everywhere { 116.0 } else { 38.0 },
            })
            .style(style::input(palette, false));
        let close = widget::small_icon_button(
            Icon::Close,
            "End the search (Esc)",
            palette,
            Some(Message::SearchEnds),
        );
        let around = row![
            style::icon(Icon::Search, 14.0, palette.muted),
            gap().width(Length::Fill),
            everywhere.then(|| text("Everywhere").size(12).color(palette.muted)),
            close,
        ]
        .align_y(Alignment::Center);
        let around = container(around)
            .padding(Padding::default().left(12.0).right(space::XS))
            .center_y(pathbar::HEIGHT);
        stack![input, around].into()
    }
}

/// What the status bar says about a search while nothing is selected.
pub(super) fn summary(tab: &Tab, search: &Search) -> String {
    let folder = &tab.folder;
    let found = format!("{} found", format::count(folder.len(), "item"));
    match (&folder.state, search.outcome) {
        (State::Failed(_), _) => String::new(),
        (_, None) if folder.is_empty() => "Searching…".to_owned(),
        (_, None) => format!("{found}, searching…"),
        (_, Some(outcome)) => {
            let found = if outcome.cut {
                format!("Only the first {MOST} items found are shown")
            } else {
                found
            };
            match closed(outcome.closed) {
                Some(closed) => format!("{found}, {closed}"),
                None => found,
            }
        }
    }
}

/// Says that so many folders could not be searched.
pub(super) fn closed(folders: usize) -> Option<String> {
    let count = format::count(folders, "folder");
    (folders > 0).then(|| format!("{count} could not be read"))
}

/// `files` without those in a folder that is among them, as they go where it goes.
pub(super) fn outermost(files: Vec<Location>) -> Vec<Location> {
    let all: HashSet<Location> = files.iter().cloned().collect();
    let is_inside = |file: &Location| {
        std::iter::successors(file.parent(), Location::parent).any(|above| all.contains(&above))
    };
    files.into_iter().filter(|file| !is_inside(file)).collect()
}

#[cfg(test)]
mod tests {
    use fubako_core::Error;
    use fubako_core::ops::{Change, Done};
    use fubako_core::search::Outcome;
    use fubako_ui::Palette;
    use iced::keyboard::key::{Code, Named, Physical};
    use iced::keyboard::{Key, Modifiers};
    use iced::{Point, window};

    use super::*;
    use crate::app::files::{Event, Spot};
    use crate::app::folder::tests::entry;
    use crate::app::jobs;
    use crate::app::menu::Item;
    use crate::app::preview::{demo, found};
    use crate::app::tab::Way;
    use crate::storage::views::{Mode, View};

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    fn press(app: &mut App, key: Named) {
        let physical = Physical::Code(Code::Enter);
        let _ = app.update(Message::Key(
            Key::Named(key),
            physical,
            Modifiers::empty(),
            None,
        ));
    }

    fn names(app: &App) -> Vec<String> {
        let folder = &app.tab().folder;
        let all = (0..folder.len()).map(|position| folder.entry(position).name.clone());
        all.collect()
    }

    /// The menu's labels.
    fn labels(app: &App) -> Vec<String> {
        let items = app.menu.as_ref().unwrap().items();
        let labels = items.iter().filter_map(|item| match item {
            Item::Entry(entry) => Some(entry.label.clone()),
            Item::Line => None,
        });
        labels.collect()
    }

    fn searching() -> App {
        let mut app = demo(Palette::DARK);
        found(&mut app, "report");
        app
    }

    #[tokio::test]
    async fn enter_goes_to_the_first_file_and_opens_it_next() {
        let mut app = searching();
        assert_eq!(app.tab().folder.selected_count(), 0);
        let _ = app.update(Message::SearchDone);
        assert_eq!(app.selected_files().len(), 1);
        let folder = app.tab().folder.position(&at("/srv/documents/a/reports"));
        app.tab_mut().folder.pick(folder.unwrap(), Pick::Only);
        let _ = app.update(Message::SearchDone);
        assert_eq!(app.tab().location(), &at("/srv/documents/a/reports"));
        assert!(app.tab().search().is_none());
        let _ = app.command(Command::Back);
        assert_eq!(app.tab().search().unwrap().text, "report");
        let _ = app.command(Command::Back);
        assert!(app.tab().search().is_none(), "back from a search ends it");
        assert_eq!(app.tab().location(), &at("/srv/documents"));
    }

    #[tokio::test]
    async fn enter_opens_nothing_found_for_an_earlier_text() {
        let mut app = searching();
        app.tab_mut().folder.pick(0, Pick::Only);
        let _ = app.update(Message::SearchTyped("reports".to_owned()));
        let _ = app.update(Message::SearchDone);
        assert_eq!(app.tab().folder.selected_count(), 0);
        assert_eq!(app.tab().location(), &at("/srv/documents"));
    }

    #[tokio::test]
    async fn escape_ends_the_search_from_the_field_and_the_files() {
        let mut app = searching();
        press(&mut app, Named::Escape);
        assert!(app.tab().search().is_none());
        let mut app = searching();
        let _ = app.update(Message::PathKey(Key::Named(Named::Escape)));
        assert!(app.tab().search().is_none());
    }

    #[tokio::test]
    async fn how_the_results_look_is_not_remembered_for_the_folder() {
        let mut app = searching();
        assert_eq!(app.tab().folder.view.mode, Mode::List);
        let _ = app.command(Command::Zoom(1));
        assert_eq!(app.view_of(&at("/srv/documents")), View::default());
        let _ = app.command(Command::Escape);
        assert_eq!(app.tab().folder.view, View::default());
    }

    #[tokio::test]
    async fn the_menu_shows_the_way_to_a_file_and_makes_nothing_here() {
        let mut app = searching();
        app.tab_mut().folder.pick(0, Pick::Only);
        let _ = app.open_menu(Point::ORIGIN, false);
        assert!(labels(&app).contains(&"Show in Its Folder".to_owned()));
        app.tab_mut().folder.clear_selection();
        let _ = app.open_menu(Point::ORIGIN, false);
        let menu = labels(&app);
        for label in ["New Folder", "New File", "Paste"] {
            assert!(!menu.contains(&label.to_owned()), "{label}");
        }
        app.menu = None;
        let _ = app.command(Command::NewFolder);
        assert!(app.jobs.is_empty() && app.toast.is_some());
        let id = app.tab().id;
        assert_eq!(app.drop_place(id, Spot::Folder), None);
    }

    #[tokio::test]
    async fn show_in_its_folder_also_leads_to_the_folder_searched() {
        let mut app = searching();
        let _ = app.update(Message::Reveal(at("/srv/documents/report.pdf")));
        assert!(!app.tab().folder.results);
        let entries = vec![entry(&at("/srv/documents"), "report.pdf")];
        app.tab_mut().fill(entries);
        assert_eq!(app.selected_files(), [at("/srv/documents/report.pdf")]);
        assert!(app.tab().next(Way::Back).is_some());
    }

    #[tokio::test]
    async fn what_is_in_a_selected_folder_goes_with_it() {
        let mut app = searching();
        app.tab_mut().folder.select_all();
        let files = app.selected_files();
        assert!(files.contains(&at("/srv/documents/a/reports")));
        assert!(!files.contains(&at("/srv/documents/a/reports/report.txt")));
        assert_eq!(app.tab().folder.selected_count(), files.len() + 1);
    }

    #[tokio::test]
    async fn a_file_found_is_named_among_those_beside_it() {
        let mut app = searching();
        let file = at("/srv/documents/a/reports/report.txt");
        let position = app.tab().folder.position(&file).unwrap();
        app.tab_mut().folder.pick(position, Pick::Only);
        assert_eq!(app.beside(), at("/srv/documents/a/reports"));
        let _ = app.command(Command::Rename);
        let _ = app.update(Message::NameEdited("report.pdf".to_owned()));
        let error = |app: &App| app.renaming.as_ref().unwrap().error.clone();
        assert_eq!(error(&app), None, "the other is in another folder");
        let _ = app.update(Message::PathKey(Key::Named(Named::Escape)));
        assert!(app.renaming.is_none() && app.tab().search().is_some());
    }

    #[tokio::test]
    async fn a_renamed_file_stays_among_the_results() {
        let mut app = searching();
        let old = at("/srv/documents/report.pdf");
        let new = at("/srv/documents/new.pdf");
        let position = app.tab().folder.position(&old).unwrap();
        app.tab_mut().folder.pick(position, Pick::Only);
        let request = fubako_core::ops::Request::Rename {
            file: old.clone(),
            name: "new.pdf".to_owned(),
        };
        let (id, _events) = app.begin(request.into(), jobs::Purpose::Plain);
        let done = Done {
            change: Some(Change::Moved(vec![(old, new.clone())])),
            ..Done::default()
        };
        let _ = app.update(Message::Job(id, jobs::Event::Done(done)));
        assert_eq!(app.selected_files(), [new]);
    }

    #[tokio::test]
    async fn a_new_search_begins_with_the_folder_in_view() {
        let mut app = demo(Palette::DARK);
        let before = app.tab().generation();
        let _ = app.command(Command::Search);
        assert_eq!(names(&app).len(), 16);
        assert!(!app.tab().folder.results);
        let _ = app.update(Message::SearchEnds);
        assert!(app.tab().search().is_none());
        assert_eq!(app.tab().generation(), before, "it is not listed again");
    }

    #[tokio::test]
    async fn a_search_goes_on_everywhere_with_its_text() {
        let mut app = searching();
        let text = app.tab().search().unwrap().text.clone();
        let _ = app.command(Command::SearchEverywhere);
        assert_eq!(app.tab().search().unwrap().text, text);
        assert_eq!(app.title(), format!("“{text}” everywhere"));
        let _ = app.command(Command::Search);
        assert!(!app.tab().folder.everywhere);
        let _ = app.update(Message::SearchEnds);
        assert_eq!(*app.tab().location(), at("/srv/documents"));
    }

    #[tokio::test]
    async fn the_status_tells_how_far_it_got() {
        let mut app = searching();
        let words = |app: &App| summary(app.tab(), app.tab().search().unwrap());
        assert_eq!(words(&app), "4 items found, searching…");
        let ended = |app: &mut App, done| {
            let generation = app.tab().generation();
            let event = super::super::tab::Event::Search(done);
            let id = app.tab().id;
            let _ = app.update(Message::Tab(id, (generation, event)));
        };
        let outcome = Outcome {
            closed: 2,
            cut: false,
        };
        ended(&mut app, super::super::tab::Found::Done(Ok(outcome)));
        assert_eq!(words(&app), "4 items found, 2 folders could not be read");
        ended(&mut app, super::super::tab::Found::Done(Err(Error::Denied)));
        assert_eq!(words(&app), "");
    }

    #[tokio::test]
    async fn a_click_beside_the_files_keeps_the_search() {
        let mut app = searching();
        let id = app.tab().id;
        let pressed = Event::Pressed(None, Modifiers::empty());
        let _ = app.update(Message::Files(id, pressed));
        assert!(app.tab().search().is_some());
        let _ = app.update(Message::CloseRequested(window::Id::unique()));
    }
}
