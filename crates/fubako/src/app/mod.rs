//! Fubako's window: tabs of folders, with a path bar above and the places to go beside them.

mod changes;
mod columns;
mod dialogs;
mod dragging;
mod drops;
mod files;
mod folder;
mod format;
mod geometry;
mod jobs;
mod keys;
mod label;
mod pathbar;
#[cfg(test)]
mod preview;
mod sidebar;
mod style;
mod tab;
mod view;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use fubako_core::bookmarks::{self, Bookmark};
use fubako_core::ops::{Choice, Remedy};
use fubako_core::places::Place;
use fubako_core::watch::Watch;
use fubako_core::{Error, Location, complete, list};
use fubako_ui::art::Art;
use fubako_ui::{Palette, Scheme};
use futures::StreamExt as _;
use iced::keyboard::{self, Modifiers};
use iced::{Event as Input, Size, Subscription, Task, Theme, event, mouse, window};

use crate::desktop::transfer::{self, Action, Device};
use crate::desktop::uri_list::Copied;
use crate::desktop::{activation, appearance, wayland};
use crate::storage::settings::{Appearance, Settings, Typing};
use crate::storage::views::{View, Views};
use crate::storage::window::Geometry as WindowSize;
use crate::{desktop, work};
use changes::{Confirm, History, Renaming};
use dragging::{Dragging, Zone};
use folder::Pick;
use jobs::Job;
use keys::Command;
use tab::{Tab, Way};

const MIN_SIZE: Size = Size::new(560.0, 400.0);
/// How long after the last letter the typed name is forgotten.
const TYPING_ENDS: Duration = Duration::from_secs(3);
const TOAST_ENDS: Duration = Duration::from_secs(5);
/// How long a change of view waits to be saved, as more are likely to follow.
const SAVE_AFTER: Duration = Duration::from_millis(500);
/// The most files and folders opened at once.
const MOST_OPENED: usize = 20;
/// The closed tabs that can be opened again.
const MOST_CLOSED: usize = 20;

/// Opens a window with a tab for each of `locations`, or for home, with `selected` selected in
/// the first. `token` is the launcher's, so that the launch is seen as done.
pub fn run(
    locations: Vec<Location>,
    selected: Vec<Location>,
    token: Option<String>,
) -> iced::Result {
    let geometry = WindowSize::load();
    let boot = move || {
        let (mut app, task) = App::new(locations.clone(), selected.clone());
        app.geometry = geometry;
        let raised = token.clone().map_or_else(Task::none, raise);
        let display = window::latest()
            .and_then(|id| window::run(id, wayland::display))
            .map(Message::Display);
        (app, Task::batch([task, raised, display]))
    };
    iced::application(boot, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .antialiasing(true)
        .window(window::Settings {
            size: Size::new(geometry.width, geometry.height).max(MIN_SIZE),
            min_size: Some(MIN_SIZE),
            maximized: geometry.maximized,
            // The window closes itself once its size is saved.
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: crate::APP_ID.to_owned(),
                ..Default::default()
            },
            ..window::Settings::default()
        })
        .run()
}

/// Brings the new window to the front with the launcher's activation `token`.
fn raise(token: String) -> Task<Message> {
    window::latest().and_then(move |id| {
        let token = token.clone();
        window::run(id, move |window| activation::activate(window, &token)).then(move |done| {
            if done {
                Task::none()
            } else {
                window::gain_focus(id)
            }
        })
    })
}

#[derive(Debug, Clone)]
pub enum Message {
    Command(Command),
    /// A key that no widget wanted, with the text it types.
    Key(
        keyboard::Key,
        keyboard::key::Physical,
        Modifiers,
        Option<String>,
    ),
    /// A key pressed while the path is edited, which the field leaves to the window.
    PathKey(keyboard::Key),
    Tab(tab::Id, tab::Numbered),
    Files(tab::Id, files::Event),
    ShowTab(tab::Id),
    CloseTab(tab::Id),
    Go(Location),
    OpenTab(Location),
    Path(pathbar::Event),
    /// Go where the path bar says.
    PathDone,
    /// What the path asked about with this number turned out to be: a folder, or not.
    PathFound(u64, Location, Result<bool, Error>),
    SortBy(fubako_core::sort::SortBy),
    /// Nothing was typed since the letter with this number.
    TypingEnds(u64),
    /// The toast with this number has been shown long enough.
    ToastEnds(u64),
    /// The views did not change since the change with this number.
    SaveViews(u64),
    Bookmarks(Vec<Bookmark>),
    Opened(Location, Result<(), String>),
    SystemScheme(Scheme),
    Resized(window::Id, Size),
    /// The window's size, whether it is maximized, and whether it is full screen.
    Sized(Size, bool, bool),
    CloseRequested(window::Id),
    /// The window lost the keyboard.
    Unfocused,
    /// The Wayland display of the window, for what iced does not do with it.
    Display(Option<usize>),
    Transfer(transfer::Event),
    DragStarted(Result<(), String>),
    /// Files are dragged over a part of the window that stands for a folder, or over it no longer.
    DraggedOver(Zone, Option<Location>),
    /// Files were held over a tab for a while.
    HeldOverTab(tab::Id),
    /// What dropping files into the folder is to do.
    Proposed(Location, Action),
    DropSettled,
    /// What was on the clipboard, for this folder.
    Pasted(Location, Option<Copied>),
    Job(jobs::Id, jobs::Event),
    /// The operation is not done yet, so it is shown.
    JobShown(jobs::Id),
    CancelJob(jobs::Id),
    Answer(jobs::Id, Choice),
    AnswerForAll(jobs::Id, bool),
    Remedied(jobs::Id, Remedy),
    Confirmed,
    Dismissed,
    /// The new name of a file, as typed so far.
    NameEdited(String),
    NameDone,
}

/// A name being typed to find a file in the folder.
#[derive(Debug, Clone, Default)]
struct Typed {
    text: String,
    matches: Vec<usize>,
    /// The match the keyboard is at.
    at: usize,
    letters: u64,
}

#[derive(Debug, Clone)]
struct Toast {
    text: String,
    number: u64,
    /// A button, with what it does.
    action: Option<(&'static str, Command)>,
}

pub struct App {
    settings: Settings,
    views: Views,
    system_scheme: Option<Scheme>,
    palette: Palette,
    theme: Theme,
    tabs: Vec<Tab>,
    current: usize,
    /// The tabs opened from the current one since it is shown.
    behind: usize,
    next_tab: tab::Id,
    closed: Vec<Location>,
    path: Option<pathbar::Editing>,
    paths_asked: u64,
    typed: Option<Typed>,
    letters: u64,
    view_changes: u64,
    bookmarks: Vec<Bookmark>,
    sections: Vec<sidebar::Section>,
    home: Location,
    /// The pictures of the user's own folders.
    special: HashMap<Location, Art>,
    toast: Option<Toast>,
    toasts: u64,
    geometry: WindowSize,
    /// The way to other windows, once there is one.
    device: Option<Device>,
    drag: Option<Dragging>,
    /// What this window last copied.
    copied: Option<Copied>,
    /// The files cut, until they are pasted.
    cut: HashSet<Location>,
    jobs: Vec<Job>,
    next_job: jobs::Id,
    turns: jobs::Turns,
    history: History,
    confirm: Option<Confirm>,
    renaming: Option<Renaming>,
    /// A new folder that gets its name once it is listed.
    name_next: Option<Location>,
    /// The window closes as soon as nothing is being done.
    closing: Option<window::Id>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("tabs", &self.tabs)
            .finish_non_exhaustive()
    }
}

/// The pictures of the folders every account has.
fn special_folders() -> HashMap<Location, Art> {
    let art = |place| match place {
        Place::Home => Some(Art::HomeFolder),
        Place::Desktop => Some(Art::DesktopFolder),
        Place::Documents => Some(Art::DocumentsFolder),
        Place::Downloads => Some(Art::DownloadsFolder),
        Place::Music => Some(Art::MusicFolder),
        Place::Pictures => Some(Art::PicturesFolder),
        Place::Videos => Some(Art::VideosFolder),
        Place::Recent | Place::Trash | Place::Computer => None,
    };
    Place::FOLDERS
        .into_iter()
        .filter_map(|place| Some((place.location()?, art(place)?)))
        .collect()
}

impl App {
    fn new(locations: Vec<Location>, selected: Vec<Location>) -> (Self, Task<Message>) {
        let home = Place::Home
            .location()
            .unwrap_or_else(|| Location::local("/"));
        let palette = Palette::DARK;
        let mut app = Self {
            settings: Settings::load(),
            views: Views::load(),
            system_scheme: None,
            palette,
            theme: style::theme(palette),
            tabs: Vec::new(),
            current: 0,
            behind: 0,
            next_tab: 0,
            closed: Vec::new(),
            path: None,
            paths_asked: 0,
            typed: None,
            letters: 0,
            view_changes: 0,
            bookmarks: Vec::new(),
            sections: sidebar::sections(&[]),
            special: special_folders(),
            toast: None,
            toasts: 0,
            geometry: WindowSize::default(),
            device: None,
            drag: None,
            copied: None,
            cut: HashSet::new(),
            jobs: Vec::new(),
            next_job: 0,
            turns: jobs::Turns::default(),
            history: History::default(),
            confirm: None,
            renaming: None,
            name_next: None,
            closing: None,
            home,
        };
        app.restyle();
        let locations = if locations.is_empty() {
            vec![app.home.clone()]
        } else {
            locations
        };
        let opened: Vec<Task<Message>> = locations
            .into_iter()
            .map(|location| app.open_tab_behind(location))
            .collect();
        app.show_tab(0);
        app.tabs[0].folder.await_files(selected);
        (app, Task::batch(opened))
    }

    fn title(&self) -> String {
        self.name_of(self.tab().location())
    }

    /// What tabs and the title call `location`.
    fn name_of(&self, location: &Location) -> String {
        if *location == self.home {
            return "Home".to_owned();
        }
        match Place::of(location) {
            Some(Place::Computer) => "File System".to_owned(),
            _ => location.label(),
        }
    }

    fn theme(&self) -> Theme {
        self.theme.clone()
    }

    fn restyle(&mut self) {
        let scheme = match self.settings.appearance {
            Appearance::Dark => Scheme::Dark,
            Appearance::Light => Scheme::Light,
            Appearance::System => self.system_scheme.unwrap_or(Scheme::Dark),
        };
        self.palette = Palette::of(scheme);
        self.theme = style::theme(self.palette);
    }

    #[allow(clippy::unused_self)] // iced asks the app
    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run(appearance::changes).map(Message::SystemScheme),
            Subscription::run(bookmark_changes).map(Message::Bookmarks),
            window::resize_events().map(|(id, size)| Message::Resized(id, size)),
            window::close_requests().map(Message::CloseRequested),
            event::listen_with(input),
        ])
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.current]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.current]
    }

    fn find_tab(&mut self, id: tab::Id) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Command(command) if self.is_blocked() && command != Command::Quit => {}
            Message::Command(command) => {
                let task = self.command(command);
                return Task::batch([task, self.aim_again()]);
            }
            Message::Key(key, physical, modifiers, text) => {
                return self.key(&key, physical, modifiers, text.as_deref());
            }
            Message::PathKey(key) => return self.path_key(&key),
            Message::Tab(id, event) => {
                let task = self.tab_event(id, event);
                return Task::batch([task, self.aim_again()]);
            }
            Message::Files(id, event) => return self.files_event(id, event),
            Message::ShowTab(id) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                    self.show_tab(index);
                }
            }
            Message::CloseTab(id) => return self.close_tab(id),
            Message::Go(location) => return self.go(location, Way::To),
            Message::OpenTab(location) => return self.open_tab_behind(location),
            Message::Path(event) => {
                if let Some(path) = &mut self.path {
                    return path.update(event).map(Message::Path);
                }
            }
            Message::PathDone => return self.path_done(),
            Message::PathFound(number, location, found) => {
                return self.path_found(number, location, found);
            }
            Message::SortBy(by) => {
                let view = self.tab().folder.view;
                let sort = view.sort.toggled(by);
                return self.set_view(View { sort, ..view });
            }
            Message::TypingEnds(letters) => {
                let over = |typed: &Typed| typed.letters == letters;
                if self.settings.typing == Typing::Jump && self.typed.as_ref().is_some_and(over) {
                    self.typed = None;
                }
            }
            Message::ToastEnds(number) => {
                self.toast = self.toast.take().filter(|toast| toast.number != number);
            }
            Message::SaveViews(number) if number == self.view_changes => {
                return Task::future(work::run(self.save_views())).discard();
            }
            Message::Bookmarks(bookmarks) => {
                self.sections = sidebar::sections(&bookmarks);
                self.bookmarks = bookmarks;
            }
            Message::Opened(location, Err(error)) => {
                let name = location.label();
                return self.toast(format!("“{name}” could not be opened: {error}"));
            }
            Message::Opened(_, Ok(())) | Message::SaveViews(_) | Message::Display(None) => {}
            Message::SystemScheme(scheme) => {
                self.system_scheme = Some(scheme);
                self.restyle();
            }
            Message::Resized(id, size) => {
                return window::is_maximized(id).then(move |maximized| {
                    window::mode(id).map(move |mode| {
                        let fullscreen = mode == window::Mode::Fullscreen;
                        Message::Sized(size, maximized, fullscreen)
                    })
                });
            }
            Message::Sized(size, maximized, fullscreen) => {
                self.geometry
                    .resized(size.width, size.height, maximized, fullscreen);
            }
            Message::CloseRequested(id) => return self.close(id),
            Message::Unfocused => {
                if let Some(device) = &self.device {
                    device.renew();
                }
            }
            Message::Display(Some(display)) => {
                return Task::stream(transfer::events(display)).map(Message::Transfer);
            }
            Message::Transfer(event) => return self.transfer(event),
            Message::DragStarted(started) => {
                if let Err(error) = started {
                    tracing::warn!(%error, "the files cannot be dragged");
                }
            }
            Message::DraggedOver(zone, target) => return self.dragged_over(zone, target),
            Message::HeldOverTab(id) => self.held_over_tab(id),
            Message::Proposed(target, action) => self.proposed(&target, action),
            Message::DropSettled => return self.drop_settled(),
            message => return self.update_changes(message),
        }
        Task::none()
    }

    /// The messages about operations on files.
    fn update_changes(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Pasted(into, copied) => return self.pasted(into, copied),
            Message::Job(id, event) => return self.job_event(id, event),
            Message::JobShown(id) => {
                if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
                    job.shown = true;
                }
            }
            Message::CancelJob(id) => self.cancel_job(id),
            Message::Answer(id, choice) => self.answer(id, choice),
            Message::AnswerForAll(id, all) => self.answer_for_all(id, all),
            Message::Remedied(id, remedy) => self.remedy(id, remedy),
            Message::Confirmed => return self.confirmed(),
            Message::Dismissed => self.confirm = None,
            Message::NameEdited(name) => self.name_edited(name),
            Message::NameDone => return self.finish_rename(),
            _ => {}
        }
        Task::none()
    }

    /// A dialog has to be answered first.
    fn is_blocked(&self) -> bool {
        self.confirm.is_some() || self.question().is_some()
    }

    fn command(&mut self, command: Command) -> Task<Message> {
        if !matches!(command, Command::Step(..) | Command::Escape | Command::Open) {
            self.end_typing();
        }
        match command {
            Command::Back => return self.revisit(Way::Back),
            Command::Forward => return self.revisit(Way::Forward),
            Command::Up => {
                if let Some(parent) = self.tab().location().parent() {
                    return self.go(parent, Way::To);
                }
            }
            Command::Home => return self.go(self.home.clone(), Way::To),
            Command::Reload => {
                let tab = self.tab_mut();
                let id = tab.id;
                return tab.reload().map(move |event| Message::Tab(id, event));
            }
            Command::EditPath => return self.edit_path(None),
            Command::NewTab => {
                let location = self.tab().location().clone();
                return self.open_tab(location);
            }
            Command::CloseTab => return self.close_tab(self.tab().id),
            Command::ReopenTab => {
                if let Some(location) = self.closed.pop() {
                    return self.open_tab(location);
                }
            }
            Command::NextTab => self.show_tab((self.current + 1) % self.tabs.len()),
            Command::PreviousTab => {
                self.show_tab((self.current + self.tabs.len() - 1) % self.tabs.len());
            }
            Command::Tab(index) => self.show_tab(index),
            Command::NewWindow => return self.open_window(),
            Command::Quit => {
                return window::latest().and_then(|id| Task::done(Message::CloseRequested(id)));
            }
            Command::Fullscreen => return toggle_fullscreen(),
            Command::ToggleHidden => self.toggle_hidden(),
            Command::ToggleSidebar => {
                let sidebar = !self.settings.sidebar;
                self.settings.change(|settings| settings.sidebar = sidebar);
            }
            Command::Show(mode) => {
                let view = self.tab().folder.view;
                return self.set_view(View { mode, ..view });
            }
            Command::Zoom(steps) => return self.set_view(self.tab().folder.view.zoomed(steps)),
            Command::ZoomReset => {
                let usual = View::default();
                return self.set_view(View {
                    grid_zoom: usual.grid_zoom,
                    list_zoom: usual.list_zoom,
                    ..self.tab().folder.view
                });
            }
            Command::SelectAll => self.tab_mut().folder.select_all(),
            Command::InvertSelection => self.tab_mut().folder.invert_selection(),
            Command::Open => return self.open_selection(false),
            Command::OpenInTab => return self.open_selection(true),
            Command::Bookmark => return self.toggle_bookmark(),
            Command::Step(step, extend) => self.step(step, extend),
            Command::Copy
            | Command::Cut
            | Command::Paste
            | Command::MakeLink
            | Command::Trash
            | Command::Delete
            | Command::Rename
            | Command::NewFolder
            | Command::Undo
            | Command::Redo => return self.change(command),
            Command::Escape => {
                if self.typed.is_some() {
                    self.end_typing();
                } else {
                    self.tab_mut().folder.clear_selection();
                }
            }
        }
        Task::none()
    }

    fn key(
        &mut self,
        key: &keyboard::Key,
        physical: keyboard::key::Physical,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Task<Message> {
        use keyboard::key::Named;
        if self.is_blocked() {
            return self.dialog_key(key);
        }
        if self.path.is_some()
            && let keyboard::Key::Named(
                Named::Tab | Named::ArrowUp | Named::ArrowDown | Named::Escape,
            ) = key
            && modifiers.is_empty()
        {
            return self.path_key(key);
        }
        let backspace = keyboard::Key::Named(Named::Backspace);
        if *key == backspace
            && let Some(typed) = &self.typed
        {
            let mut shorter = typed.text.clone();
            shorter.pop();
            return self.type_name(shorter);
        }
        if let Some(command) = keys::command(key, physical, modifiers) {
            return self.command(command);
        }
        let Some(text) = keys::typed(text, modifiers) else {
            return Task::none();
        };
        match (&self.typed, text) {
            // No name starts like this, so it is a path.
            (None, "/") => self.edit_path(Some("/".to_owned())),
            (None, "~") => self.edit_path(Some("~/".to_owned())),
            (None, " ") => Task::none(),
            (typed, _) => {
                let before = typed.as_ref().map_or("", |typed| typed.text.as_str());
                self.type_name(format!("{before}{text}"))
            }
        }
    }

    /// A key while a dialog is open. What replaces files has none, as it could be hit by mistake.
    fn dialog_key(&mut self, key: &keyboard::Key) -> Task<Message> {
        use keyboard::key::Named;
        let enter = *key == keyboard::Key::Named(Named::Enter);
        if !enter && *key != keyboard::Key::Named(Named::Escape) {
            return Task::none();
        }
        if self.confirm.is_some() {
            if enter {
                return self.confirmed();
            }
            self.confirm = None;
        } else if let Some((job, _)) = self.question()
            && !enter
        {
            let id = job.id;
            self.cancel_job(id);
        }
        Task::none()
    }

    /// Looks for `text` among the names of this folder, and nowhere else.
    fn type_name(&mut self, text: String) -> Task<Message> {
        if text.is_empty() {
            self.end_typing();
            return Task::none();
        }
        self.letters += 1;
        let letters = self.letters;
        let filter = self.settings.typing == Typing::Filter;
        let folder = &mut self.tab_mut().folder;
        if filter {
            folder.set_filter(text.clone());
        }
        let matches = folder.matches(&text);
        if let Some(first) = matches.first() {
            folder.pick(*first, Pick::Only);
            folder.reveal(*first);
        }
        self.typed = Some(Typed {
            text,
            matches,
            at: 0,
            letters,
        });
        Task::perform(tokio::time::sleep(TYPING_ENDS), move |()| {
            Message::TypingEnds(letters)
        })
    }

    fn end_typing(&mut self) {
        self.typed = None;
        self.tab_mut().folder.set_filter(String::new());
    }

    /// Moves the keyboard; between the matches while a name is typed.
    fn step(&mut self, step: geometry::Step, extend: bool) {
        use geometry::Step;
        if let Some(typed) = &mut self.typed
            && !typed.matches.is_empty()
            && let Step::Up | Step::Down = step
        {
            let count = typed.matches.len();
            let by = if step == Step::Down { 1 } else { count - 1 };
            typed.at = (typed.at + by) % count;
            let position = typed.matches[typed.at];
            let folder = &mut self.tab_mut().folder;
            folder.pick(position, Pick::Only);
            folder.reveal(position);
            return;
        }
        if self.settings.typing == Typing::Jump {
            self.typed = None;
        }
        self.tab_mut().folder.step(step, extend);
    }

    fn tab_event(&mut self, id: tab::Id, event: tab::Numbered) -> Task<Message> {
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

    /// Finds the matches again after the files moved.
    fn match_again(&mut self) {
        let Some(typed) = &mut self.typed else {
            return;
        };
        let folder = &self.tabs[self.current].folder;
        typed.matches = folder.matches(&typed.text);
        let cursor = folder.cursor();
        let at = typed.matches.iter().position(|it| Some(*it) == cursor);
        typed.at = at.unwrap_or(0);
    }

    fn files_event(&mut self, id: tab::Id, event: files::Event) -> Task<Message> {
        use files::Event;
        if let Event::Over(over) = event {
            let spot = match over {
                Some(files::Spot::File(at)) if !self.is_folder_at(id, at) => files::Spot::Folder,
                Some(spot) => spot,
                None => return self.dragged_over(Zone::Files(files::Spot::Folder), None),
            };
            let into = self.drop_place(id, spot);
            return self.dragged_over(Zone::Files(spot), into);
        }
        let mut renamed = Task::none();
        if !matches!(event, Event::Resized(_) | Event::Scrolled(_)) {
            self.path = None;
            renamed = self.leave_rename();
            if self.settings.typing == Typing::Jump {
                self.typed = None;
            }
        }
        let done = self.files_event_in(id, event);
        Task::batch([renamed, done])
    }

    fn is_folder_at(&mut self, id: tab::Id, position: usize) -> bool {
        let entry = self.find_tab(id).and_then(|tab| tab.folder.get(position));
        entry.is_some_and(fubako_core::Entry::is_folder)
    }

    /// The folder files dropped there go into.
    fn drop_place(&mut self, id: tab::Id, spot: files::Spot) -> Option<Location> {
        let folder = &self.find_tab(id)?.folder;
        let into = match spot {
            files::Spot::File(position) => folder.get(position)?.destination(),
            files::Spot::Folder => &folder.location,
        };
        Some(into.clone())
    }

    fn files_event_in(&mut self, id: tab::Id, event: files::Event) -> Task<Message> {
        use files::Event;
        let Some(tab) = self.find_tab(id) else {
            return Task::none();
        };
        let folder = &mut tab.folder;
        match event {
            Event::Resized(size) => folder.resize(size),
            Event::Scrolled(scroll) => folder.scroll_to(scroll),
            Event::Pressed(None, modifiers) => {
                if !modifiers.control() && !modifiers.shift() {
                    folder.clear_selection();
                }
            }
            Event::Pressed(Some(position), modifiers) => {
                if modifiers.shift() {
                    folder.pick(position, Pick::Range);
                } else if modifiers.control() {
                    folder.pick(position, Pick::Toggle);
                } else if folder.get(position).is_some() && !folder.is_selected(position) {
                    folder.pick(position, Pick::Only);
                }
            }
            // A plain click on one of many selected files leaves only that one; until it is let
            // go, it could have been the start of dragging them all.
            Event::Clicked(Some(position), modifiers) => {
                if !modifiers.control() && !modifiers.shift() {
                    folder.pick(position, Pick::Only);
                }
            }
            Event::Menu(Some(position), _) => {
                if folder.get(position).is_some() && !folder.is_selected(position) {
                    folder.pick(position, Pick::Only);
                }
            }
            Event::Menu(None, _) => folder.clear_selection(),
            Event::BandStarted(modifiers) => {
                folder.start_band(modifiers.control() || modifiers.shift());
            }
            Event::BandStretched(area) => folder.stretch_band(area),
            Event::Clicked(None, _) | Event::BandEnded | Event::Over(_) => {}
            Event::Dragged(_) => return self.drag_out(),
            Event::Opened(position) => {
                folder.pick(position, Pick::Only);
                return self.open_selection(false);
            }
            Event::MiddleClicked(position) => {
                if let Some(entry) = folder.get(position)
                    && entry.is_folder()
                {
                    let location = entry.destination().clone();
                    return self.open_tab_behind(location);
                }
            }
            Event::Zoomed(steps) => {
                let view = folder.view.zoomed(steps);
                return self.set_view(view);
            }
        }
        Task::none()
    }

    /// Opens the selected files, and folders here or each in its own tab.
    fn open_selection(&mut self, in_tabs: bool) -> Task<Message> {
        let selection = self.tab().folder.selection();
        if selection.len() > MOST_OPENED {
            return self.toast(format!("No more than {MOST_OPENED} files open at once"));
        }
        let (folders, files): (Vec<_>, Vec<_>) =
            selection.into_iter().partition(|entry| entry.is_folder());
        let folders: Vec<Location> = folders
            .into_iter()
            .map(|entry| entry.destination().clone())
            .collect();
        let files: Vec<Location> = files
            .into_iter()
            .map(|entry| entry.destination().clone())
            .collect();
        let mut tasks: Vec<Task<Message>> = files.into_iter().map(open_file).collect();
        self.end_typing();
        match folders.as_slice() {
            [only] if !in_tabs => tasks.push(self.go(only.clone(), Way::To)),
            _ => tasks.extend(
                folders
                    .into_iter()
                    .map(|folder| self.open_tab_behind(folder)),
            ),
        }
        Task::batch(tasks)
    }

    fn go(&mut self, location: Location, way: Way) -> Task<Message> {
        self.go_in(self.tab().id, location, way)
    }

    fn revisit(&mut self, way: Way) -> Task<Message> {
        match self.tab().next(way).cloned() {
            Some(location) => self.go(location, way),
            None => Task::none(),
        }
    }

    fn go_in(&mut self, id: tab::Id, location: Location, way: Way) -> Task<Message> {
        if id == self.tab().id {
            self.path = None;
            self.typed = None;
            self.renaming = None;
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

    fn view_of(&self, location: &Location) -> View {
        let own = self.settings.remember_views;
        let own = own.then(|| self.views.get(location)).flatten();
        own.unwrap_or(self.settings.view)
    }

    /// Changes how the current folder looks, and remembers it for this folder or for all.
    fn set_view(&mut self, view: View) -> Task<Message> {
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

    /// Saves how folders look when it is called.
    fn save_views(&mut self) -> impl FnOnce() + Send + use<> {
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

    fn toggle_hidden(&mut self) {
        let show_hidden = !self.settings.show_hidden;
        self.settings
            .change(|settings| settings.show_hidden = show_hidden);
        for tab in &mut self.tabs {
            tab.folder.show_hidden = self.settings.show_hidden;
            tab.folder.arrange();
            tab.folder.scroll_to(tab.folder.scroll);
        }
    }

    /// Opens a tab after the current one and shows it.
    fn open_tab(&mut self, location: Location) -> Task<Message> {
        self.behind = 0;
        let task = self.open_tab_behind(location);
        self.show_tab((self.current + 1).min(self.tabs.len() - 1));
        task
    }

    /// Opens a tab after the current one and those already opened from it, so that several
    /// stand in the order they were opened.
    fn open_tab_behind(&mut self, location: Location) -> Task<Message> {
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

    fn show_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.path = None;
            self.renaming = None;
            self.end_typing();
            self.current = index;
            self.behind = 0;
        }
    }

    fn close_tab(&mut self, id: tab::Id) -> Task<Message> {
        if self.tabs.len() == 1 {
            return self.command(Command::Quit);
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return Task::none();
        };
        self.path = None;
        self.renaming = None;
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

    fn open_window(&mut self) -> Task<Message> {
        let location = self.tab().location().clone();
        match desktop::launch::window(&location) {
            Ok(()) => Task::none(),
            Err(error) => self.toast(format!("No new window: {error}")),
        }
    }

    fn edit_path(&mut self, text: Option<String>) -> Task<Message> {
        self.typed = None;
        self.renaming = None;
        let current = self.tab().location().clone();
        let select = text.is_none();
        let text = text.unwrap_or_else(|| current.display());
        let (editing, task) = pathbar::Editing::start(text, select, current);
        self.path = Some(editing);
        task.map(Message::Path)
    }

    fn path_key(&mut self, key: &keyboard::Key) -> Task<Message> {
        use keyboard::key::Named;
        if *key == keyboard::Key::Named(Named::Escape) {
            self.renaming = None;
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

    fn path_done(&mut self) -> Task<Message> {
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

    fn path_found(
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

    /// Bookmarks the current folder, or takes its bookmark away.
    fn toggle_bookmark(&mut self) -> Task<Message> {
        let Some(path) = bookmark_file() else {
            return Task::none();
        };
        let location = self.tab().location().clone();
        let name = self.name_of(&location);
        let done = match bookmarks::toggle(&path, &location) {
            Ok(true) => format!("“{name}” is bookmarked"),
            Ok(false) => format!("“{name}” is no longer bookmarked"),
            Err(error) => format!("The bookmarks could not be changed: {error}"),
        };
        // A file that is a link is not watched where it leads.
        if let Ok(bookmarks) = bookmarks::load(&path) {
            self.sections = sidebar::sections(&bookmarks);
            self.bookmarks = bookmarks;
        }
        self.toast(done)
    }

    fn toast(&mut self, text: String) -> Task<Message> {
        self.toast_with(text, None)
    }
}

/// The folder closest above `location` that is still there.
fn nearest_folder(location: &Location) -> Option<Location> {
    let mut above = location.parent()?;
    while above.path().is_some_and(|path| !path.is_dir()) {
        above = above.parent()?;
    }
    Some(above)
}

/// The bookmarks file; none in tests, which must not touch the user's.
fn bookmark_file() -> Option<std::path::PathBuf> {
    (!cfg!(test)).then(bookmarks::path)
}

/// The bookmarks now and after every change, by whichever program.
fn bookmark_changes() -> impl futures::Stream<Item = Vec<Bookmark>> {
    let Some(path) = bookmark_file() else {
        return futures::stream::empty().boxed();
    };
    let (watch, changes) = Watch::new(&Location::local(&path));
    futures::stream::once(futures::future::ready(()))
        .chain(changes)
        .filter_map(move |()| {
            let _watching = &watch;
            let loaded = bookmarks::load(&path)
                .inspect_err(|error| tracing::warn!(%error, "the bookmarks cannot be read"));
            futures::future::ready(loaded.ok())
        })
        .boxed()
}

/// Opens a file in the program meant for it.
fn open_file(location: Location) -> Task<Message> {
    let asked = location.clone();
    let opened = work::run(move || desktop::launch::open(&asked));
    Task::perform(opened, move |opened| {
        let opened = opened.unwrap_or_else(|| Err("it failed".to_owned()));
        Message::Opened(location.clone(), opened)
    })
}

/// Puts the window in full screen, or takes it out.
fn toggle_fullscreen() -> Task<Message> {
    window::latest().and_then(|id| {
        window::mode(id).then(move |mode| {
            let next = if mode == window::Mode::Fullscreen {
                window::Mode::Windowed
            } else {
                window::Mode::Fullscreen
            };
            window::set_mode(id, next)
        })
    })
}

/// The keys and mouse buttons that are for the window rather than a widget.
fn input(input: Input, status: event::Status, _: window::Id) -> Option<Message> {
    use keyboard::key::Named;
    match input {
        Input::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            text,
            ..
        }) => match (&key, status) {
            // A text field takes Escape for itself to give up the focus.
            (keyboard::Key::Named(Named::Escape), event::Status::Captured) => {
                Some(Message::PathKey(key))
            }
            (_, event::Status::Captured) => None,
            _ => {
                let text = text.map(|text| text.to_string());
                Some(Message::Key(key, physical_key, modifiers, text))
            }
        },
        Input::Window(window::Event::Unfocused) => Some(Message::Unfocused),
        Input::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => {
            Some(Message::Command(Command::Back))
        }
        Input::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)) => {
            Some(Message::Command(Command::Forward))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
