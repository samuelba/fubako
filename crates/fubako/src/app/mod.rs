//! Fubako's window: tabs of folders, with a path bar above and the places to go beside them.

mod actions;
mod archives;
mod banner;
mod changes;
mod choosing;
mod columns;
mod connect;
mod dialogs;
mod dragging;
mod drops;
mod files;
mod folder;
mod format;
mod geometry;
mod glance;
mod icons;
mod input;
mod jobs;
mod keys;
mod label;
mod looks;
mod menu;
mod opening;
mod panes;
mod pathbar;
mod paths;
mod pointer;
#[cfg(test)]
mod preview;
mod programs;
mod prompt;
mod release;
mod reorder;
mod search;
mod settings;
mod sidebar;
mod spaces;
#[cfg(test)]
mod speed;
mod splitter;
mod style;
mod sync;
mod tab;
mod tabs;
mod thumbs;
mod toolbar;
mod typing;
mod view;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fubako_core::bookmarks::{self, Bookmark};
use fubako_core::devices::{self, Device as Drive};
use fubako_core::icons::Icons;
use fubako_core::launcher::Look;
use fubako_core::ops::{Choice, Remedy};
use fubako_core::places::{self, Place};
use fubako_core::space::Space;
use fubako_core::templates::Template;
use fubako_core::watch::Watch;
use fubako_core::{Entry, Error, Location, favorites};
use fubako_ui::art::Art;
use fubako_ui::{Palette, Scheme};
use futures::StreamExt as _;
use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable::unfocus;
use iced::keyboard::{self, Modifiers};
use iced::widget::operation;
use iced::{Point, Size, Subscription, Task, Theme, event, window};

use crate::chooser::Ask;
use crate::desktop::transfer::{self, Action, Device};
use crate::desktop::uri_list::Copied;
use crate::desktop::{activation, appearance, foreign, wayland};
use crate::storage::settings::{Appearance, Settings, Typing};
use crate::storage::views::{Columns, View, Views};
use crate::storage::window::Geometry as WindowSize;
use crate::work;
use actions::Offer;
use archives::Secret;
use changes::{Confirm, History, Renaming};
use choosing::Choosing;
use dragging::{Dragging, Zone};
use glance::Glance;
use jobs::Job;
use keys::Command;
use keys::bindings::Bindings;
use menu::Menu;
use prompt::Prompt;
use spaces::Spaces;
use tab::{Tab, Way};
use thumbs::Thumbs;
use typing::Typed;

const MIN_SIZE: Size = Size::new(560.0, 400.0);
/// The window to choose files in.
const DIALOG: WindowSize = WindowSize {
    width: 940.0,
    height: 640.0,
    maximized: false,
};
const TOAST_ENDS: Duration = Duration::from_secs(5);

/// Opens a window with a tab for each of `locations`, or for home, with `selected` selected in
/// the first. `token` is the launcher's, so that the launch is seen as done.
pub fn run(
    locations: Vec<Location>,
    selected: Vec<Location>,
    token: Option<String>,
) -> iced::Result {
    let new = move || App::new(locations.clone(), &selected);
    open(new, WindowSize::load(), token, None)
}

/// Opens a window to choose files in, and tells what was chosen on the standard output.
pub fn choose(ask: Ask, token: Option<String>) -> iced::Result {
    let parent = ask.parent.clone();
    open(move || App::choosing(ask.clone()), DIALOG, token, parent)
}

fn open(
    new: impl Fn() -> (App, Task<Message>) + 'static,
    geometry: WindowSize,
    token: Option<String>,
    parent: Option<String>,
) -> iced::Result {
    let boot = move || {
        let (mut app, task) = new();
        app.geometry = geometry;
        app.window = Size::new(geometry.width, geometry.height);
        let raised = token.clone().map_or_else(Task::none, raise);
        let above = parent.clone().map_or_else(Task::none, put_above);
        let display = window::latest()
            .and_then(|id| window::run(id, wayland::display))
            .map(Message::Display);
        let thumbs = Thumbs::start().map(Message::Thumbs);
        let icons = if app.settings.system_icons {
            icons::load_theme()
        } else {
            Task::none()
        };
        let release = Task::done(Message::Release(release::Step::Due));
        (
            app,
            Task::batch([task, above, raised, display, thumbs, icons, release]),
        )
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

/// Puts the new window above the one that asked for it.
fn put_above(parent: String) -> Task<Message> {
    let above = window::latest().and_then(move |id| {
        let parent = parent.clone();
        window::run(id, move |window| foreign::set_parent(window, &parent))
    });
    above.discard()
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
    /// Puts a tab before another, or last.
    MoveTab(tab::Id, Option<tab::Id>),
    /// Something for the pane that shows this tab, which is in use from now on.
    InPane(tab::Id, Box<Message>),
    /// The part of the width the left pane gets.
    PanesResized(f32),
    PanesSettled,
    Go(Location),
    OpenTab(Location),
    /// Shows a folder in the other pane.
    OpenAcross(Location),
    /// The path bar was clicked beside its folders.
    PathPressed,
    Path(pathbar::Event),
    /// What to look for, as typed so far.
    SearchTyped(String),
    SearchDone,
    SearchEnds,
    /// Go where the path bar says.
    PathDone,
    /// What the path asked about with this number turned out to be: a folder, or not.
    PathFound(u64, Location, Result<bool, Error>),
    SortBy(fubako_core::sort::SortBy),
    /// The menu of the list's header is wanted, at this point of the window.
    HeaderMenu(Point),
    /// Shows these columns in the list, and no others.
    ShowColumns(Columns),
    /// Nothing was typed since the letter with this number.
    TypingEnds(u64),
    /// The toast with this number has been shown long enough.
    ToastEnds(u64),
    /// The views did not change since the change with this number.
    SaveViews(u64),
    Bookmarks(Vec<Bookmark>),
    /// All there are, or why they could not be changed.
    Favorites(Result<Vec<Location>, Error>),
    /// Whether nothing is in the trash.
    TrashEmpty(bool),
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
    /// Ctrl and the like went down or up.
    Modifiers(Modifiers),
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
    Menu(menu::Event),
    /// What the menu with this number was waiting for.
    Offered(u64, Offer),
    /// The menu of a place in the sidebar is wanted.
    PlaceMenu(Location),
    /// The menu of a folder in the path bar is wanted.
    StepMenu(Location),
    /// Opens the main menu, under its button.
    MainMenu,
    /// Where in the window that was.
    PlaceMenuAt(Point),
    /// Does this with a folder, whatever is selected.
    At(Location, Command),
    /// Something happened in the prompt with this number.
    Prompt(u64, prompt::Event),
    PasswordTyped(jobs::Id, Secret),
    PasswordShown(jobs::Id, bool),
    PasswordDone(jobs::Id),
    /// Bookmarks a folder, or takes its bookmark away.
    Bookmark(Location),
    /// Puts the bookmark of a folder before that of another, or last.
    MoveBookmark(Location, Option<Location>),
    /// Shows a file in the folder it is in.
    Reveal(Location),
    PasteInto(Location),
    /// Files in these folders were pinned or let go, or could not be.
    Pinned(HashSet<Location>, Result<(), Error>),
    NewFile(Option<Template>),
    /// Runs the user's own action with this place in the settings.
    Act(usize),
    /// The folder chosen to unpack archives into.
    ExtractInto(Vec<Location>, Result<Option<Location>, String>),
    /// The folder chosen to put files of the trash into, each with where it was.
    RestoreInto(Vec<(Location, PathBuf)>, Result<Option<Location>, String>),
    /// The folder chosen to copy files to, or to move them to if so.
    SendInto(Vec<Location>, bool, Result<Option<Location>, String>),
    /// What is in the trash that was to be emptied, for the question with this number, asked in
    /// this tab and folder.
    TrashListed(u64, (tab::Id, Location), Result<Vec<Location>, Error>),
    /// The folder to open as root, with no links on the way.
    AsRoot(Result<Location, Error>),
    /// Opens files in the program with this id and name.
    OpenIn(String, String, Vec<Location>),
    /// Shows the programs for a MIME type, to change them.
    EditPrograms(Arc<str>),
    OpenWindow(Location),
    /// Whether a file that is to be opened is a program.
    CanRun(Box<Entry>, opening::Runs),
    /// Whether a file can be run as the user told, in a terminal if so.
    Run(Box<Entry>, opening::Runs, bool),
    /// What the only file selected is as a program, for the menu that waits for it: the number of
    /// the one before, where it opens, whether by key, and the files it is for.
    MenuReady(
        u64,
        Point,
        bool,
        HashSet<Location>,
        Option<opening::Runnable>,
    ),
    /// What opening a desktop file leads to.
    Launcher(Box<Entry>, Result<Look, Error>),
    LauncherIcons(icons::Found),
    /// Something with this name was started, or was not.
    Launched(String, Result<(), String>),
    Thumbs(thumbs::Event),
    Sync(sync::Event),
    /// The desktop's icon theme, if it has one.
    Icons(Option<Arc<Icons>>),
    /// Something about a newer Fubako.
    Release(release::Step),
    /// What Fubako is to the desktop now, and what went wrong.
    DesktopChanged(settings::Standing, Option<String>),
    /// What is in the file the preview turned to with this number.
    Glanced(u64, glance::Content),
    /// The border of the preview is dragged to this place in the window.
    GlanceResized(f32),
    GlanceSettled,
    LinkFollowed(String),
    /// Something about what is being connected, by its number.
    Connection(connect::Id, connect::Event),
    /// The drives, phones and servers there are.
    Devices(Vec<Drive>),
    /// It is time to look how full the disks are.
    Measure,
    /// How full the disk at this place is, if it tells.
    Measured(Location, Option<Space>),
    /// Opens or disconnects the device with this id.
    OpenDevice(String),
    RemoveDevice(String),
    /// Asks for the address of a server.
    ConnectTo,
    /// Something about what is chosen for another program.
    Choosing(choosing::Event),
}

#[derive(Debug, Clone)]
struct Toast {
    text: String,
    number: u64,
    /// A button, with what it does.
    action: Option<(&'static str, Command)>,
}

/// What asks for a password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asking {
    Job(jobs::Id),
    Connection(connect::Id),
}

pub struct App {
    settings: Settings,
    bindings: Bindings,
    views: Views,
    system_scheme: Option<Scheme>,
    palette: Palette,
    theme: Theme,
    tabs: Vec<Tab>,
    current: usize,
    /// The tab in the pane not in use, if there are two.
    other: Option<tab::Id>,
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
    favorites: HashSet<Location>,
    sections: Vec<sidebar::Section>,
    devices: Vec<Drive>,
    spaces: Spaces,
    trash_empty: bool,
    connections: Vec<connect::Connection>,
    /// Counts the connections.
    connected: connect::Id,
    home: Location,
    thumbs: Thumbs,
    sync: sync::Sync,
    icons: Option<icons::Theme>,
    launchers: icons::Launchers,
    release: release::Release,
    /// Whether folders open in Fubako is being changed.
    changing_desktop: bool,
    glance: Glance,
    /// The pictures of the user's own folders.
    special: HashMap<Location, Art>,
    toast: Option<Toast>,
    toasts: u64,
    geometry: WindowSize,
    /// The size of the window as it is, also when it is maximized.
    window: Size,
    /// What the window is to choose for another program, if that is what it is for.
    choosing: Option<Choosing>,
    /// The way to other windows, once there is one.
    device: Option<Device>,
    drag: Option<Dragging>,
    /// The keys held down, as far as the window has the keyboard.
    modifiers: Modifiers,
    /// What this window last copied.
    copied: Option<Copied>,
    /// The files cut, until they are pasted.
    cut: HashSet<Location>,
    /// There are files on the clipboard.
    can_paste: bool,
    jobs: Vec<Job>,
    next_job: jobs::Id,
    turns: jobs::Turns,
    history: History,
    confirm: Option<Confirm>,
    renaming: Option<Renaming>,
    menu: Option<Menu>,
    /// Counts the menus, to tell late answers apart.
    menus: u64,
    /// The selected files the menu is for; `None` for that of a place.
    menu_for: Option<HashSet<Location>>,
    prompt: Option<Prompt>,
    prompts: u64,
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
        Place::Favorites | Place::Recent | Place::Trash | Place::Computer => None,
    };
    Place::FOLDERS
        .into_iter()
        .filter_map(|place| Some((place.location()?, art(place)?)))
        .collect()
}

impl App {
    fn new(locations: Vec<Location>, selected: &[Location]) -> (Self, Task<Message>) {
        Self::begin_with(None, locations, selected)
    }

    fn begin_with(
        choosing: Option<Choosing>,
        locations: Vec<Location>,
        selected: &[Location],
    ) -> (Self, Task<Message>) {
        let home = Place::Home
            .location()
            .unwrap_or_else(|| Location::local("/"));
        let palette = Palette::DARK;
        let settings = Settings::load();
        let mut app = Self {
            bindings: Bindings::new(&settings.shortcuts),
            settings,
            views: Views::load(),
            system_scheme: None,
            palette,
            theme: style::theme(palette),
            tabs: Vec::new(),
            current: 0,
            other: None,
            behind: 0,
            next_tab: 0,
            closed: Vec::new(),
            path: None,
            paths_asked: 0,
            typed: None,
            letters: 0,
            view_changes: 0,
            bookmarks: Vec::new(),
            favorites: HashSet::new(),
            sections: sidebar::sections(&[], &[], false),
            devices: Vec::new(),
            spaces: Spaces::default(),
            trash_empty: false,
            connections: Vec::new(),
            connected: 0,
            thumbs: Thumbs::default(),
            sync: sync::Sync::default(),
            icons: None,
            launchers: icons::Launchers::default(),
            release: release::Release::new(),
            changing_desktop: false,
            glance: Glance::default(),
            special: special_folders(),
            toast: None,
            toasts: 0,
            geometry: WindowSize::default(),
            window: MIN_SIZE,
            choosing,
            device: None,
            drag: None,
            modifiers: Modifiers::empty(),
            copied: None,
            cut: HashSet::new(),
            can_paste: false,
            jobs: Vec::new(),
            next_job: 0,
            turns: jobs::Turns::default(),
            history: History::default(),
            confirm: None,
            renaming: None,
            menu: None,
            menus: 0,
            menu_for: None,
            prompt: None,
            prompts: 0,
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
        for tab in &mut app.tabs {
            let here = Some(tab.location().clone());
            let files = selected.iter().filter(|file| file.parent() == here);
            tab.folder.await_files(files.cloned().collect());
        }
        (app, Task::batch(opened))
    }

    fn title(&self) -> String {
        if let Some(choosing) = &self.choosing {
            return choosing.title();
        }
        self.title_of(self.tab())
    }

    /// What the title and the tab strip call a tab.
    fn title_of(&self, tab: &Tab) -> String {
        let name = self.name_of(tab.location());
        match tab.search().filter(|_| tab.folder.results) {
            Some(search) if tab.folder.everywhere => format!("“{}” everywhere", search.text.trim()),
            Some(search) => format!("“{}” in {name}", search.text.trim()),
            None => name,
        }
    }

    /// What tabs and the title call `location`.
    fn name_of(&self, location: &Location) -> String {
        if *location == self.home {
            return "Home".to_owned();
        }
        match Place::of(location) {
            Some(Place::Computer) => "File System".to_owned(),
            _ if location.scheme() == "admin" && location.parent().is_some() => {
                format!("{} (as root)", location.label())
            }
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

    fn subscription(&self) -> Subscription<Message> {
        let sync = if self.settings.sync {
            Subscription::run(sync::news).map(Message::Sync)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            sync,
            Subscription::run(appearance::changes).map(Message::SystemScheme),
            Subscription::run(bookmark_changes).map(Message::Bookmarks),
            Subscription::run(favorite_changes).map(|all| Message::Favorites(Ok(all))),
            Subscription::run(device_changes).map(Message::Devices),
            Subscription::run(trash_changes).map(Message::TrashEmpty),
            iced::time::every(spaces::OFTEN).map(|_| Message::Measure),
            iced::time::every(release::OFTEN).map(|_| Message::Release(release::Step::Due)),
            window::resize_events().map(|(id, size)| Message::Resized(id, size)),
            window::close_requests().map(Message::CloseRequested),
            event::listen_with(input::input),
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
        let (before, blocked) = (self.locked(), self.is_blocked());
        let task = match message {
            Message::Thumbs(event) => {
                self.thumbs.update(event);
                Task::none()
            }
            Message::Sync(event) => self.update_sync(event),
            Message::Icons(icons) => {
                self.icons = icons.map(icons::Theme::new);
                Task::none()
            }
            Message::LauncherIcons(found) => {
                self.launchers.take_in(found);
                Task::none()
            }
            Message::Release(step) => self.update_release(step),
            Message::Measure => self.measure_local(),
            Message::Measured(disk, space) => {
                self.measured(disk, space);
                Task::none()
            }
            Message::Choosing(event) => self.update_choosing(event),
            Message::DesktopChanged(standing, error) => self.desktop_changed(standing, error),
            Message::Glanced(number, content) => {
                self.glance_found(number, content);
                Task::none()
            }
            Message::GlanceResized(border) => {
                self.glance_resized(border);
                Task::none()
            }
            Message::GlanceSettled => {
                self.save_glance_width();
                Task::none()
            }
            Message::LinkFollowed(link) => self.follow_link(&link),
            Message::PanesResized(share) => {
                self.settings.pane_share = share;
                Task::none()
            }
            Message::PanesSettled => {
                let share = self.settings.pane_share;
                self.settings.change(|settings| settings.pane_share = share);
                Task::none()
            }
            Message::InPane(id, message) => {
                self.use_pane_of(id);
                self.take_in(*message)
            }
            message @ (Message::Connection(..)
            | Message::Devices(_)
            | Message::OpenDevice(_)
            | Message::RemoveDevice(_)
            | Message::ConnectTo) => self.update_connections(message),
            message => self.take_in(message),
        };
        self.drop_connections();
        let task = Task::batch([
            task,
            self.fetch_thumbs(),
            self.fetch_launchers(),
            self.fetch_sync(),
            self.follow_selection(),
        ]);
        let now = self.locked();
        if let Some((_, field)) = now.as_ref().filter(|now| Some(*now) != before.as_ref()) {
            // The field is on top now, perhaps after another dialog was closed.
            let begin = operation::focus(field.clone()).chain(operation::select_all(field.clone()));
            return Task::batch([task, begin]);
        }
        if self.is_blocked() && !blocked && self.prompt.is_none() {
            // What is typed is not for a field below the dialog. Prompts take the focus themselves.
            return Task::batch([task, operate(unfocus())]);
        }
        task
    }

    /// Who asks for a password in the dialog on top, and the field to begin with.
    fn locked(&self) -> Option<(Asking, iced::widget::Id)> {
        if self.confirm.is_some() || self.prompt.is_some() {
            return None;
        }
        if let Some((job, question)) = self.question() {
            return matches!(question, jobs::Question::Password { .. })
                .then(|| (Asking::Job(job.id), archives::password_field()));
        }
        let connection = self.asking()?;
        Some((Asking::Connection(connection.id), connection.field()?))
    }

    fn take_in(&mut self, message: Message) -> Task<Message> {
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
                if let Some(index) = self.index_of(id) {
                    self.show_tab(index);
                }
            }
            Message::CloseTab(id) => return self.close_tab(id),
            Message::MoveTab(id, before) => self.move_tab(id, before),
            Message::Go(location) => return self.go(location, Way::To),
            Message::OpenTab(location) => return self.open_tab_behind(location),
            Message::OpenAcross(location) => return self.open_across(location),
            Message::PathPressed if self.is_blocked() => {}
            Message::PathPressed => return self.extend_path(),
            Message::Path(event) => {
                if let Some(path) = &mut self.path {
                    return path.update(event).map(Message::Path);
                }
            }
            Message::PathDone => return self.path_done(),
            Message::PathFound(number, location, found) => {
                return self.path_found(number, location, found);
            }
            Message::SortBy(by) => return self.sort_by(by),
            Message::ShowColumns(columns) => return self.show_columns(columns),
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
                self.bookmarks = bookmarks;
                self.list_places();
            }
            Message::TrashEmpty(empty) => {
                self.trash_empty = empty;
                self.list_places();
            }
            Message::SaveViews(_) | Message::Display(None) => {}
            Message::SystemScheme(scheme) => {
                self.system_scheme = Some(scheme);
                self.restyle();
            }
            Message::Resized(id, size) => {
                self.window = size;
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
                self.menu = None;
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
            Message::Modifiers(modifiers) => return self.modifiers_changed(modifiers),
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
            Message::Dismissed => return self.dismiss(),
            Message::NameEdited(name) => self.name_edited(name),
            Message::NameDone => return self.finish_rename(),
            Message::MainMenu => return self.open_main_menu(false),
            Message::SearchTyped(text) => return self.search_typed(text),
            Message::SearchDone => return self.search_done(),
            Message::SearchEnds => return self.end_search(),
            message => return self.update_actions(message),
        }
        Task::none()
    }

    /// A dialog has to be answered first.
    fn is_blocked(&self) -> bool {
        self.confirm.is_some()
            || self.prompt.is_some()
            || self.question().is_some()
            || self.asking().is_some()
    }

    /// Closes the dialog on top, unless it is one that an operation waits for.
    fn dismiss(&mut self) -> Task<Message> {
        if self.confirm.take().is_some() {
            return Task::none();
        }
        self.leave_prompt()
    }

    fn reload(&mut self) -> Task<Message> {
        // Programs may have brought their icons since.
        self.launchers = icons::Launchers::default();
        let tab = self.tab_mut();
        let id = tab.id;
        tab.reload().map(move |event| Message::Tab(id, event))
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
            Command::Reload => return self.reload(),
            Command::EditPath => return self.edit_path(None),
            Command::Search | Command::SearchEverywhere => return self.begin_search(command),
            Command::Menu => return self.open_main_menu(true),
            Command::NewTab
            | Command::CloseTab
            | Command::ReopenTab
            | Command::NextTab
            | Command::PreviousTab
            | Command::Tab(_)
            | Command::TogglePanes
            | Command::SwitchPane
            | Command::CopyAcross
            | Command::MoveAcross => return self.tab_command(command),
            Command::Settings if self.choosing.is_some() => {}
            Command::Settings => return self.show_settings(settings::Section::Appearance),
            Command::NewWindow => return self.open_window(&self.tab().location().clone()),
            Command::Quit => {
                return window::latest().and_then(|id| Task::done(Message::CloseRequested(id)));
            }
            Command::Fullscreen => return toggle_fullscreen(),
            Command::ToggleHidden => return self.toggle_hidden(),
            Command::ToggleSidebar => {
                let sidebar = !self.settings.sidebar;
                self.settings.change(|settings| settings.sidebar = sidebar);
            }
            Command::TogglePreview => {
                let preview = !self.settings.preview;
                self.settings.change(|settings| settings.preview = preview);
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
            Command::Bookmark => return self.toggle_bookmark(&self.tab().location().clone()),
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
            Command::Run
            | Command::RunInTerminal
            | Command::OpenInEditor
            | Command::OpenWith
            | Command::CopyTo
            | Command::MoveTo
            | Command::CopyPath
            | Command::Duplicate
            | Command::Compress
            | Command::Pin
            | Command::Favorite
            | Command::ExtractHere
            | Command::ExtractTo
            | Command::Terminal
            | Command::AsRoot
            | Command::Properties
            | Command::Restore
            | Command::RestoreTo
            | Command::EmptyTrash => return self.act(command),
            Command::Escape => return self.escape(),
        }
        Task::none()
    }

    /// Ends the typing or the search, closes a dialog, or selects nothing any more.
    fn escape(&mut self) -> Task<Message> {
        if self.typed.is_some() {
            self.end_typing();
        } else if self.tab().search().is_some() {
            return self.end_search();
        } else if self.choosing.is_some() {
            return self.command(Command::Quit);
        } else {
            self.tab_mut().folder.clear_selection();
        }
        Task::none()
    }

    fn toast(&mut self, text: String) -> Task<Message> {
        self.toast_with(text, None)
    }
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

/// Whether the trash is empty, now and after every change; none in tests, which must not depend
/// on it.
fn trash_changes() -> impl futures::Stream<Item = bool> {
    let Some(trash) = Place::Trash.location().filter(|_| !cfg!(test)) else {
        return futures::stream::empty().boxed();
    };
    let (watch, changes) = Watch::new(&trash);
    futures::stream::once(futures::future::ready(()))
        .chain(changes)
        .then(move |()| {
            let _watching = &watch;
            work::run(places::is_trash_empty)
        })
        .map(|empty| empty.flatten().unwrap_or(false))
        .boxed()
}

/// The favorites now and after every change; none in tests, which must not touch the user's.
fn favorite_changes() -> impl futures::Stream<Item = Vec<Location>> {
    if cfg!(test) {
        return futures::stream::empty().boxed();
    }
    favorites::watch()
}

/// The devices now and after every change; none in tests, which must not depend on them.
fn device_changes() -> impl futures::Stream<Item = Vec<Drive>> {
    if cfg!(test) {
        return futures::stream::empty().boxed();
    }
    devices::watch().boxed()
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

#[cfg(test)]
mod tests;
