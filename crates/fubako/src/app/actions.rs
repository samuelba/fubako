//! The context menu, and what is behind its entries.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fubako_core::apps;
use fubako_core::ops::{Change, Request};
use fubako_core::places::Place;
use fubako_core::templates::{self, Template};
use fubako_core::{Entry, Error, Location, bookmarks, favorites, list, mount, pins};
use fubako_ui::space;
use iced::keyboard::Key;
use iced::widget::operation;
use iced::{Point, Task};

use super::archives::Unpack;
use super::changes::Confirm;
use super::jobs::{Purpose, Work};
use super::keys::Command;
use super::menu::contents::{self, Facts, Root};
use super::menu::parts;
use super::menu::{self, Item, Menu, Then};
use super::opening::{self, Runnable};
use super::programs::{self, Program};
use super::prompt::{self, Prompt, compress, open_with, properties::Properties};
use super::tab::Way;
use super::{App, Message, columns, pathbar, sidebar};
use crate::chooser::{Ask, What};
use crate::desktop::terminal::{self, Words};
use crate::work;

/// How long a menu waits for the start of a file to be read.
const READING: Duration = Duration::from_millis(100);

/// What the entries of a menu were waiting for.
#[derive(Debug, Clone)]
pub enum Offer {
    /// The programs for these files, and their MIME type if it is one.
    Programs(Vec<Program>, Vec<Location>, Option<Arc<str>>),
    Templates(Vec<Template>),
}

impl App {
    /// The messages of menus and prompts, and of what they start.
    pub(super) fn update_actions(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Menu(event) => {
                let then = self.menu.as_mut().map(|menu| menu.update(event));
                return then.map_or_else(Task::none, |then| self.after_menu(then));
            }
            Message::Offered(number, offer) if number == self.menus => {
                if let Some(menu) = &mut self.menu {
                    match offer {
                        Offer::Programs(programs, files, kind) => {
                            let items = contents::programs(&programs, &files, kind.as_ref());
                            let items = items.into_iter();
                            let items = items.map(|item| item.with_keys(&self.bindings));
                            menu.fill(contents::OPEN_WITH, items.collect());
                        }
                        Offer::Templates(templates) => {
                            menu.fill(contents::NEW_FILE, contents::new_files(&templates));
                        }
                    }
                }
            }
            Message::EditPrograms(kind) => return self.show_programs(kind, Vec::new()),
            Message::PlaceMenu(place) => self.place_menu(&place),
            Message::StepMenu(folder) => self.step_menu(&folder),
            Message::HeaderMenu(at) => self.header_menu(at),
            Message::At(folder, command) => return self.act_at(folder, command),
            Message::MenuReady(number, at, by_key, files, runs) => {
                let selected: HashSet<_> = self.selected_files().into_iter().collect();
                if number == self.menus && files == selected && !self.is_blocked() {
                    return self.show_menu(at, by_key, runs);
                }
            }
            Message::PlaceMenuAt(at) => {
                if let Some(menu) = &mut self.menu {
                    menu.at = at;
                }
            }
            Message::Prompt(number, event) => return self.prompt_event(number, event),
            Message::PasswordTyped(id, password) => self.password_typed(id, password),
            Message::PasswordShown(id, shown) => self.password_shown(id, shown),
            Message::PasswordDone(id) => self.password_done(id),
            Message::Bookmark(location) => return self.toggle_bookmark(&location),
            Message::MoveBookmark(moved, before) => {
                return self.move_bookmark(&moved, before.as_ref());
            }
            Message::Reveal(file) => return self.reveal(vec![file]),
            Message::PasteInto(folder) => return self.paste(folder),
            Message::Favorites(done) => return self.favorites_changed(done),
            Message::Pinned(folders, done) => return self.pins_changed(&folders, done),
            Message::NewFile(template) => return self.new_file(template),
            Message::Act(index) => return self.run_action(index),
            Message::ExtractInto(archives, Ok(Some(into))) => {
                let into = Some(into);
                return self.start(Work::Unpack(Unpack { archives, into }), Purpose::Archive);
            }
            Message::RestoreInto(files, Ok(Some(into))) => {
                let Some(into) = into.reachable_path() else {
                    let words = format!("Files cannot be restored to “{}”", self.name_of(&into));
                    return self.toast(words);
                };
                let files = moved_into(files, &into);
                return self.start(Request::Restore(files), Purpose::Plain);
            }
            Message::SendInto(files, moving, Ok(Some(into))) => {
                return self.send(files, into, moving);
            }
            Message::ExtractInto(_, Err(error))
            | Message::RestoreInto(_, Err(error))
            | Message::SendInto(_, _, Err(error)) => {
                return self.toast(error);
            }
            Message::TrashListed(number, asked, listed) => {
                let here = (self.tab().id, self.tab().location().clone());
                let waits = number == self.prompts && asked == here && self.closing.is_none();
                // The user has gone on, or has another question to answer.
                if waits && !self.is_blocked() {
                    return self.trash_listed(listed);
                }
            }
            Message::AsRoot(Ok(folder)) => {
                if let Some(folder) = mount::as_root(&folder) {
                    return self.open_tab(folder);
                }
            }
            Message::AsRoot(Err(error)) => {
                return self.toast(format!("The folder cannot be opened as root: {error}"));
            }
            message => return self.update_launches(message),
        }
        Task::none()
    }

    /// Shows `files` in the folder the first is in.
    pub(super) fn reveal(&mut self, files: Vec<Location>) -> Task<Message> {
        let Some(folder) = files.first().and_then(Location::parent) else {
            return Task::none();
        };
        let task = self.go(folder, Way::To);
        self.tab_mut().folder.await_files(files);
        task
    }

    fn trash_listed(&mut self, listed: Result<Vec<Location>, Error>) -> Task<Message> {
        match listed {
            Ok(files) if files.is_empty() => self.toast("The trash is empty".to_owned()),
            Ok(files) => {
                self.menu = None;
                self.confirm = Some(Confirm::Delete(files));
                Task::none()
            }
            Err(error) => self.toast(format!("The trash cannot be read: {error}")),
        }
    }

    pub(super) fn after_menu(&mut self, then: Then) -> Task<Message> {
        match then {
            Then::Stay => {}
            Then::Wait(moves) => {
                return Task::perform(tokio::time::sleep(menu::CROSSING), move |()| {
                    Message::Menu(menu::Event::Stayed(moves))
                });
            }
            Then::Close => self.menu = None,
            Then::Do(message) => {
                self.menu = None;
                let selected = self.selected_files().into_iter().collect();
                if self.menu_for.take().is_some_and(|files| files != selected) {
                    return self.toast("The files changed meanwhile, so nothing was done".into());
                }
                return self.update(message);
            }
        }
        Task::none()
    }

    pub(super) fn menu_key(&mut self, key: &Key) -> Task<Message> {
        let Some(menu) = &mut self.menu else {
            return Task::none();
        };
        let then = menu.key(key);
        let shown = menu.reveal(self.window);
        Task::batch([shown, self.after_menu(then)])
    }

    /// Opens the menu of the selected files, or of the folder if there are none. By key, its
    /// first entry is marked.
    pub(super) fn open_menu(&mut self, at: Point, by_key: bool) -> Task<Message> {
        self.leave_typing();
        let Some(entry) = self.program_selected() else {
            return self.show_menu(at, by_key, None);
        };
        let path = entry.destination().path().map(ToOwned::to_owned);
        let Some(path) = path.filter(|_| opening::is_text(entry)) else {
            return self.show_menu(at, by_key, Some(Runnable::Program));
        };
        // Entries that come later would move others away under the pointer.
        self.menu = None;
        self.menus += 1;
        let number = self.menus;
        let files: HashSet<_> = self.selected_files().into_iter().collect();
        let script = work::run(move || opening::starts_a_script(&path));
        Task::perform(tokio::time::timeout(READING, script), move |script| {
            let runs = matches!(script, Ok(Some(true))).then_some(Runnable::Script);
            Message::MenuReady(number, at, by_key, files.clone(), runs)
        })
    }

    fn show_menu(&mut self, at: Point, by_key: bool, runs: Option<Runnable>) -> Task<Message> {
        let tab = self.tab();
        let here = tab.location();
        let selection = tab.folder.selection();
        let subject = match selection.as_slice() {
            [only] if only.is_folder() => only.destination(),
            _ => here,
        };
        let facts = Facts {
            runs,
            synced: match selection.as_slice() {
                [only] => self.synced(only.destination()),
                _ => self.synced(here),
            },
            ..self.facts(subject)
        };
        let (items, lookup) = if selection.is_empty() {
            let items = contents::for_folder(&facts, tab.folder.is_empty());
            let lookup = work::run(|| Offer::Templates(templates::all()));
            (items, Task::future(lookup))
        } else {
            let items = contents::for_files(&selection, &facts);
            let files = destinations(&selection);
            let mut kinds: Vec<_> = selection
                .iter()
                .map(|entry| entry.content_type.clone())
                .collect();
            kinds.sort_unstable();
            kinds.dedup();
            let scale = self.thumbs.scale;
            let lookup = work::run(move || {
                let types: Vec<&str> = kinds.iter().map(AsRef::as_ref).collect();
                let programs = programs::dress(apps::for_types(&types), scale);
                let only = kinds.pop().filter(|_| kinds.is_empty());
                Offer::Programs(programs, files, only)
            });
            (items, Task::future(lookup))
        };
        let mut menu = Menu::new(at, self.possible(items));
        if by_key {
            menu.start();
        }
        self.menu = Some(menu);
        self.menu_for = Some(self.selected_files().into_iter().collect());
        self.menus += 1;
        let number = self.menus;
        lookup.and_then(move |offer| Task::done(Message::Offered(number, offer)))
    }

    /// What a menu for `subject` depends on.
    fn facts(&self, subject: &Location) -> Facts<'_> {
        let folder = &self.tab().folder;
        Facts {
            here: &folder.location,
            can_paste: self.can_paste,
            root: root_for(subject),
            actions: &self.settings.actions,
            view: folder.view,
            show_hidden: self.settings.show_hidden,
            bookmarked: self.is_bookmarked(subject),
            favorite: self.all_favorites(),
            results: folder.gathers(),
            across: self.other.map(|_| self.across().is_some()),
            runs: None,
            synced: None,
            sync_page: self.has_sync_page(),
        }
    }

    /// Opens the menu of a folder in the path bar. Where it goes is told next.
    fn step_menu(&mut self, folder: &Location) {
        let items = contents::for_step(folder, &self.facts(folder));
        self.show_menu_beside(items);
    }

    /// Opens the menu of the list's header.
    fn header_menu(&mut self, at: Point) {
        let folder = &self.tab().folder;
        let shown = columns::of(folder, folder.size.width).into_iter();
        let shown: Vec<_> = shown.map(|(column, _)| column).collect();
        let items = contents::for_header(folder.view.columns, &shown);
        self.show_menu_beside(items);
        if let Some(menu) = &mut self.menu {
            menu.at = at;
        }
    }

    /// Opens the menu of a place in the sidebar. Where it goes is told next.
    fn place_menu(&mut self, place: &Location) {
        let items = {
            let device = self.devices.iter();
            let mut device = device.filter(|it| it.folder.as_ref() == Some(place));
            contents::for_place(place, self.is_bookmarked(place), device.next())
        };
        self.show_menu_beside(items);
    }

    /// Opens the main menu under its button at the end of the toolbar.
    pub(super) fn open_main_menu(&mut self, by_key: bool) -> Task<Message> {
        let here = self.tab().location().clone();
        let window = self.choosing.is_none();
        let items = contents::main(&self.facts(&here), self.history.has(), window);
        self.show_menu_beside(items);
        let under = space::S + pathbar::HEIGHT + space::XS;
        if let Some(menu) = &mut self.menu {
            menu.at = Point::new(self.window.width - space::S, under);
            if by_key {
                menu.start();
            }
        }
        let number = self.menus;
        let lookup = work::run(|| Offer::Templates(templates::all()));
        Task::future(lookup).and_then(move |offer| Task::done(Message::Offered(number, offer)))
    }

    /// Opens a menu that is not for the files.
    fn show_menu_beside(&mut self, items: Vec<Item>) {
        self.path = None;
        self.leave_typing();
        self.menu = Some(Menu::new(Point::ORIGIN, self.possible(items)));
        self.menu_for = None;
        self.menus += 1;
    }

    /// Those of the entries that are wanted and that this window can do, with their keys.
    fn possible(&self, items: Vec<Item>) -> Vec<Item> {
        let items = items.into_iter();
        let items = items.map(|item| item.with_keys(&self.bindings)).collect();
        let items = parts::without(items, &self.settings.hidden_entries);
        if self.choosing.is_some() {
            contents::without_panes(items)
        } else {
            items
        }
    }

    fn is_bookmarked(&self, location: &Location) -> bool {
        self.bookmarks.iter().any(|it| it.location == *location)
    }

    /// The commands that are mostly given by menu.
    pub(super) fn act(&mut self, command: Command) -> Task<Message> {
        let here = self.tab().location().clone();
        match command {
            // Files in the trash have to be restored first.
            Command::OpenWith
            | Command::CopyTo
            | Command::MoveTo
            | Command::Duplicate
            | Command::Compress
            | Command::ExtractHere
            | Command::ExtractTo
                if here.is_trash() => {}
            Command::Duplicate | Command::Compress | Command::MoveTo if self.has_pointers() => {}
            Command::OpenWith => return self.ask_program(),
            Command::Run => return self.run_selected(false),
            Command::RunInTerminal => return self.run_selected(true),
            Command::OpenInEditor => return self.edit_selected(),
            Command::CopyTo => return self.send_to(false),
            Command::MoveTo => return self.send_to(true),
            Command::CopyPath => return self.copy_paths(&self.meant()),
            Command::Duplicate => {
                let files = self.selected_files();
                if !files.is_empty() {
                    return self.start(Request::Duplicate(files), Purpose::Plain);
                }
            }
            Command::Compress => return self.ask_archive(&self.beside()),
            Command::Pin => return self.toggle_pins(),
            Command::Favorite => return self.toggle_favorites(),
            Command::ExtractHere => {
                let (archives, into) = (self.archives(), None);
                if !archives.is_empty() {
                    return self.start(Work::Unpack(Unpack { archives, into }), Purpose::Archive);
                }
            }
            Command::ExtractTo => return self.extract_to(),
            Command::Terminal => return self.open_terminal(&self.folder_meant()),
            Command::AsRoot => return self.open_as_root(&self.folder_meant()),
            Command::Properties => return self.show_properties(self.meant()),
            Command::Restore => {
                let files = self.trashed_files();
                if !files.is_empty() {
                    return self.start(Request::Restore(files), Purpose::Plain);
                }
            }
            Command::RestoreTo => return self.restore_to(),
            Command::EmptyTrash => {
                let listed = work::run(|| {
                    let trash = Location::from_uri("trash:///").ok_or(Error::NotFound)?;
                    let entries = list::list(&trash, &gio::Cancellable::new())?;
                    Ok(entries.into_iter().map(|entry| entry.location).collect())
                });
                self.prompts += 1;
                let (number, asked) = (self.prompts, (self.tab().id, here));
                return Task::perform(listed, move |listed| {
                    let listed = listed.unwrap_or(Err(Error::Cancelled));
                    Message::TrashListed(number, asked.clone(), listed)
                });
            }
            _ => {}
        }
        Task::none()
    }

    /// Those of the commands that a folder can be given to.
    fn act_at(&mut self, folder: Location, command: Command) -> Task<Message> {
        match command {
            Command::CopyPath => self.copy_paths(&[folder]),
            Command::Terminal => self.open_terminal(&folder),
            Command::AsRoot => self.open_as_root(&folder),
            Command::Properties => self.show_properties(vec![folder]),
            _ => Task::none(),
        }
    }

    fn copy_paths(&mut self, files: &[Location]) -> Task<Message> {
        let paths: Vec<String> = files.iter().map(Location::display).collect();
        let words = match paths.as_slice() {
            [_] => "The path is copied".to_owned(),
            _ => format!("{} paths are copied", paths.len()),
        };
        Task::batch([self.toast(words), self.copy_text(paths.join("\n"))])
    }

    pub(super) fn show_properties(&mut self, files: Vec<Location>) -> Task<Message> {
        let properties = Properties::new(files, self.thumbs.scale);
        let looks = properties.look();
        let number = self.show_prompt(Prompt::Properties(Box::new(properties)));
        looks.map(move |event| Message::Prompt(number, event))
    }

    /// Puts the selected files before the others of their folder, or back if all of them are.
    fn toggle_pins(&mut self) -> Task<Message> {
        let tab = self.tab();
        let selection = tab.folder.selection();
        if selection.is_empty() || self.has_pointers() || !contents::can_pin(tab.location()) {
            return Task::none();
        }
        let pinned = !selection.iter().all(|file| file.pinned);
        let files: Vec<Location> = selection.iter().map(|file| file.location.clone()).collect();
        let folders: HashSet<Location> = files.iter().filter_map(Location::parent).collect();
        Task::perform(work::run(move || pins::set(&files, pinned)), move |done| {
            Message::Pinned(folders.clone(), done.unwrap_or(Err(Error::Cancelled)))
        })
    }

    /// Nobody tells of pins, so the folders are listed again.
    fn pins_changed(
        &mut self,
        folders: &HashSet<Location>,
        done: Result<(), Error>,
    ) -> Task<Message> {
        let mut tasks: Vec<_> = self
            .tabs
            .iter_mut()
            .filter(|tab| tab.folder.results || folders.contains(tab.location()))
            .map(|tab| {
                let id = tab.id;
                tab.refresh().map(move |event| Message::Tab(id, event))
            })
            .collect();
        if let Err(error) = done {
            tasks.push(self.toast(format!("Not everything could be pinned: {error}")));
        }
        Task::batch(tasks)
    }

    fn all_favorites(&self) -> bool {
        let selection = self.tab().folder.selection();
        let is_favorite = |file: &&Entry| self.favorites.contains(file.destination());
        !selection.is_empty() && selection.iter().all(is_favorite)
    }

    /// Adds the selected files to the favorites, or takes them out if all of them are there.
    fn toggle_favorites(&mut self) -> Task<Message> {
        let here = self.tab().location();
        let selection = self.tab().folder.selection();
        if selection.is_empty() || here.is_trash() || here.scheme() == "admin" {
            return Task::none();
        }
        let files: Vec<_> = selection
            .iter()
            .map(|file| (file.destination().clone(), file.content_type.clone()))
            .collect();
        if self.all_favorites() {
            let files: Vec<Location> = files.into_iter().map(|(file, _)| file).collect();
            change_favorites(move || favorites::remove(&files))
        } else {
            change_favorites(move || favorites::add(&files))
        }
    }

    /// Keeps the favorites that were moved, or are in a folder that was.
    pub(super) fn follow_favorites(&self, change: &Change) -> Option<Task<Message>> {
        let Change::Moved(pairs) = change else {
            return None;
        };
        let moved = |file: &Location| pairs.iter().any(|(from, _)| file.is_within(from));
        self.favorites.iter().any(moved).then(|| {
            let pairs = pairs.clone();
            change_favorites(move || favorites::follow(&pairs))
        })
    }

    fn favorites_changed(&mut self, done: Result<Vec<Location>, Error>) -> Task<Message> {
        let mut tasks = Vec::new();
        match done.map(|now| now.into_iter().collect()) {
            Ok(now) if self.favorites == now => return Task::none(),
            Ok(now) => self.favorites = now,
            Err(error) => {
                tasks.push(self.toast(format!("The favorites could not be changed: {error}")));
            }
        }
        let lists = self.tabs.iter_mut();
        for tab in lists.filter(|tab| tab.location().is_favorites()) {
            let id = tab.id;
            tasks.push(tab.refresh().map(move |event| Message::Tab(id, event)));
        }
        Task::batch(tasks)
    }

    /// Whether some of the selected files only point to others, as recent ones do.
    pub(super) fn has_pointers(&self) -> bool {
        let selection = self.tab().folder.selection();
        selection.iter().any(|file| file.target.is_some())
    }

    /// The selected files if all of them are archives.
    fn archives(&self) -> Vec<Location> {
        let selection = self.tab().folder.selection();
        if selection.iter().all(|file| contents::is_archive(file)) {
            destinations(&selection)
        } else {
            Vec::new()
        }
    }

    fn ask_program(&mut self) -> Task<Message> {
        let selection = self.tab().folder.selection();
        let Some(first) = selection.first() else {
            return Task::none();
        };
        let kind = first.content_type.clone();
        let one_kind = selection.iter().all(|file| file.content_type == kind);
        let files = destinations(&selection);
        let open = open_with::OpenWith::new(files, one_kind.then_some(kind));
        let number = self.show_prompt(Prompt::OpenWith(open));
        let scale = self.thumbs.scale;
        let all = work::run(move || programs::dress(apps::all(), scale));
        let programs = Task::perform(all, move |programs| {
            let programs = programs.unwrap_or_default();
            Message::Prompt(number, prompt::Event::Programs(programs))
        });
        Task::batch([programs, operation::focus(open_with::search_field())])
    }

    fn ask_archive(&mut self, into: &Location) -> Task<Message> {
        let selection = self.tab().folder.selection();
        if selection.is_empty() || into.reachable_path().is_none() {
            return Task::none();
        }
        let mut names = HashSet::new();
        if !selection.iter().all(|entry| names.insert(&entry.name)) {
            let words = "Files with the same name cannot be in one archive";
            return self.toast(words.to_owned());
        }
        let asked = compress::Compress::new(&selection, into, self.settings.packing);
        self.show_prompt(Prompt::Compress(asked));
        let name = compress::name_field();
        operation::focus(name.clone()).chain(operation::select_all(name))
    }

    /// The selected files of the trash, each with where it was.
    fn trashed_files(&self) -> Vec<(Location, PathBuf)> {
        let selection = self.tab().folder.selection().into_iter();
        selection
            .filter_map(|entry| {
                let from = entry.trashed.as_ref()?.from.clone();
                Some((entry.location.clone(), from))
            })
            .collect()
    }

    fn restore_to(&mut self) -> Task<Message> {
        let files = self.trashed_files();
        if files.is_empty() {
            return Task::none();
        }
        self.ask_folder("Restore to", "Restore", &self.home)
            .map(move |folder| Message::RestoreInto(files.clone(), folder))
    }

    /// Copies or moves the selected files to a folder that is asked for.
    fn send_to(&self, moving: bool) -> Task<Message> {
        let files = self.selected_files();
        if files.is_empty() {
            return Task::none();
        }
        let here = Some(self.tab().location());
        let start = here.filter(|here| contents::is_real(here) && here.scheme() != "admin");
        let (title, accept) = if moving {
            ("Move to", "Move")
        } else {
            ("Copy to", "Copy")
        };
        self.ask_folder(title, accept, start.unwrap_or(&self.home))
            .map(move |folder| Message::SendInto(files.clone(), moving, folder))
    }

    fn extract_to(&mut self) -> Task<Message> {
        let archives = self.archives();
        if archives.is_empty() {
            return Task::none();
        }
        let start = archives.first().and_then(Location::parent);
        let Some(start) = start.filter(|folder| folder.scheme() != "admin") else {
            return self.toast("These archives cannot be unpacked from there".to_owned());
        };
        self.ask_folder("Extract to", "Extract", &start)
            .map(move |folder| Message::ExtractInto(archives.clone(), folder))
    }

    /// Has one folder chosen, beginning in `start`.
    fn ask_folder(
        &self,
        title: &str,
        accept: &str,
        start: &Location,
    ) -> Task<Result<Option<Location>, String>> {
        let ask = Ask {
            what: What::Folders { several: false },
            title: title.to_owned(),
            accept: Some(accept.to_owned()),
            start: Some(start.uri()),
            ..Ask::default()
        };
        self.ask_files(ask)
            .map(|chosen| chosen.map(|answer| answer?.places().into_iter().next()))
    }

    /// The selected folder if it is only one, and the one shown otherwise.
    fn folder_meant(&self) -> Location {
        let tab = self.tab();
        match tab.folder.selection().as_slice() {
            [only] if only.is_folder() => only.destination().clone(),
            _ => tab.location().clone(),
        }
    }

    fn open_terminal(&mut self, folder: &Location) -> Task<Message> {
        let Some(path) = folder.reachable_path() else {
            let words = format!("A terminal cannot reach “{}”", self.name_of(folder));
            return self.toast(words);
        };
        let terminal = self.settings.terminal.clone();
        let name = "The terminal".to_owned();
        self.launch(name, move |token| terminal.open(&path, token))
    }

    fn open_as_root(&mut self, folder: &Location) -> Task<Message> {
        match (root_for(folder), folder.path().map(ToOwned::to_owned)) {
            // Shown is the folder it really is, not a link that could lead elsewhere later.
            (Root::Possible, Some(path)) => {
                let real = work::run(move || Ok(Location::Local(path.canonicalize()?)));
                Task::perform(real, |real| {
                    Message::AsRoot(real.unwrap_or(Err(Error::Cancelled)))
                })
            }
            (Root::Missing, _) => {
                self.toast("Opening folders as root needs the package gvfs-admin".to_owned())
            }
            _ => self.toast("Only folders of this computer open as root".to_owned()),
        }
    }

    /// Runs the user's own action with this place in the settings.
    fn run_action(&mut self, index: usize) -> Task<Message> {
        let Some(action) = self.settings.actions.get(index).cloned() else {
            return Task::none();
        };
        let folder = self.tab().location().reachable_path();
        let selection = self.tab().folder.selection();
        let files: Option<Vec<_>> = selection
            .iter()
            .map(|file| file.destination().reachable_path())
            .collect();
        let (Some(folder), Some(files)) = (folder, files) else {
            return self.toast(format!("“{}” cannot reach these files", action.name));
        };
        self.launch(action.name, move |token| {
            let words = Words {
                folder: &folder,
                files: &files,
            };
            let (program, arguments) = words.fill(&action.command)?;
            terminal::start(&program, arguments, &folder, token)
        })
    }

    fn new_file(&mut self, template: Option<Template>) -> Task<Message> {
        let parent = self.tab().location().clone();
        if parent.is_trash() {
            return Task::none();
        }
        let (name, template) = match template {
            Some(template) => (template.name, Some(template.location)),
            None => ("New file".to_owned(), None),
        };
        let request = Request::CreateFile {
            parent,
            name: self.free_name(&name),
            template,
        };
        self.start(request, Purpose::Create)
    }

    /// Bookmarks a folder, or takes its bookmark away.
    pub(super) fn toggle_bookmark(&mut self, location: &Location) -> Task<Message> {
        if let Some(place) = Place::of(location) {
            return self.toast(format!("“{}” is in the sidebar anyway", place.name()));
        }
        let Some(path) = super::bookmark_file() else {
            return Task::none();
        };
        let name = self.name_of(location);
        let done = match bookmarks::toggle(&path, location) {
            Ok(true) => format!("“{name}” is bookmarked"),
            Ok(false) => format!("“{name}” is no longer bookmarked"),
            Err(error) => format!("The bookmarks could not be changed: {error}"),
        };
        self.read_bookmarks(&path);
        self.toast(done)
    }

    fn move_bookmark(&mut self, moved: &Location, before: Option<&Location>) -> Task<Message> {
        let Some(path) = super::bookmark_file() else {
            return Task::none();
        };
        let order = sidebar::own(&self.bookmarks).map(|bookmark| bookmark.location.clone());
        let done = bookmarks::arrange(&path, &reordered(order, moved, before));
        self.read_bookmarks(&path);
        match done {
            Ok(()) => Task::none(),
            Err(error) => self.toast(format!("The bookmarks could not be changed: {error}")),
        }
    }

    /// A file that is a link is not watched where it leads, so it is read after each change.
    fn read_bookmarks(&mut self, path: &Path) {
        if let Ok(bookmarks) = bookmarks::load(path) {
            self.bookmarks = bookmarks;
            self.list_places();
        }
    }
}

/// Has the favorites changed; not in tests, which must not touch the user's.
fn change_favorites(
    change: impl FnOnce() -> Result<Vec<Location>, Error> + Send + 'static,
) -> Task<Message> {
    if cfg!(test) {
        return Task::none();
    }
    Task::perform(work::run(change), |done| {
        Message::Favorites(done.unwrap_or(Err(Error::Cancelled)))
    })
}

/// `order` with `moved` before another, or last.
fn reordered(
    order: impl Iterator<Item = Location>,
    moved: &Location,
    before: Option<&Location>,
) -> Vec<Location> {
    let mut order: Vec<_> = order.filter(|it| it != moved).collect();
    let place = before.and_then(|before| order.iter().position(|it| it == before));
    order.insert(place.unwrap_or(order.len()), moved.clone());
    order
}

/// `files` of the trash with their places in the folder `into`, by the names they had.
fn moved_into(files: Vec<(Location, PathBuf)>, into: &Path) -> Vec<(Location, PathBuf)> {
    let files = files.into_iter();
    files
        .filter_map(|(file, from)| Some((file, into.join(from.file_name()?))))
        .collect()
}

/// Whether `folder` can be opened as root.
fn root_for(folder: &Location) -> Root {
    if !folder.is_local() {
        Root::Never
    } else if mount::supports("admin") {
        Root::Possible
    } else {
        Root::Missing
    }
}

fn destinations(files: &[&Entry]) -> Vec<Location> {
    files.iter().map(|it| it.destination().clone()).collect()
}

#[cfg(test)]
mod tests;
