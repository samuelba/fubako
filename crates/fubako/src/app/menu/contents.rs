//! What is in a menu, for files, a folder, or a place in the sidebar. Every entry is there also
//! when it is not possible now, so that they stay where they are; those that never make sense
//! for what was clicked are left out.

use std::sync::Arc;

use fubako_archive::Format;
use fubako_core::devices::Device;
use fubako_core::entry::plain;
use fubako_core::places::Place;
use fubako_core::sort::SortBy;
use fubako_core::templates::Template;
use fubako_core::{Entry as File, Location};
use fubako_sync::Status;
use fubako_ui::icon::Icon;

use super::super::columns::Column;
use super::super::keys::Command;
use super::super::opening::Runnable;
use super::super::programs::Program;
use super::super::sync::{Event as Sync, Synced};
use super::super::{Message, sidebar};
use super::{Does, Entry, Item};
use crate::storage::settings::{Action, For, MenuPart};
use crate::storage::views::{Columns, Mode, View};

pub const OPEN_WITH: &str = "Open With";
pub const NEW_FILE: &str = "New File";
/// The most programs listed; the others are behind “Other Program…”.
const MOST_PROGRAMS: usize = 8;

/// What can be done as root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    Possible,
    /// GVfs has no support for it.
    Missing,
    /// It is being done already, or the folder is on a server.
    Never,
}

/// What the entries depend on beside the files.
#[allow(clippy::struct_excessive_bools)] // none follows from another
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    pub here: &'a Location,
    /// There may be files on the clipboard.
    pub can_paste: bool,
    pub root: Root,
    pub actions: &'a [Action],
    pub view: View,
    pub show_hidden: bool,
    /// Whether what was clicked is bookmarked.
    pub bookmarked: bool,
    /// Whether all files selected are favorites.
    pub favorite: bool,
    /// The files are in many folders.
    pub results: bool,
    /// Whether files can go to the other pane, if there is one.
    pub across: Option<bool>,
    /// What the only file selected is, if it can be run.
    pub runs: Option<Runnable>,
    /// Where the only file selected, or else the folder, is synced.
    pub synced: Option<Synced<'a>>,
    /// The program that syncs has a page to open.
    pub sync_page: bool,
}

/// Entries in groups with lines between them.
#[derive(Default)]
struct Groups(Vec<Item>);

impl Groups {
    fn with(mut self, group: impl IntoIterator<Item = Option<Entry>>) -> Self {
        let mut group = group.into_iter().flatten().map(Item::Entry).peekable();
        if group.peek().is_some() && !self.0.is_empty() {
            self.0.push(Item::Line);
        }
        self.0.extend(group);
        self
    }
}

fn entry(icon: Icon, label: &str, does: Does) -> Entry {
    Entry {
        icon: Some(icon),
        program: None,
        label: label.to_owned(),
        command: None,
        part: None,
        keys: String::new(),
        does,
    }
}

fn sends(icon: Icon, label: &str, message: Message) -> Entry {
    entry(icon, label, Does::Send(Box::new(message)))
}

fn command(icon: Icon, label: &str, command: Command) -> Entry {
    Entry {
        command: Some(command),
        part: MenuPart::of(command),
        ..sends(icon, label, Message::Command(command))
    }
}

impl Entry {
    fn part(self, part: MenuPart) -> Self {
        let part = Some(part);
        Self { part, ..self }
    }

    /// Cannot be left out if it is there to `undo` something.
    fn kept_if(self, undo: bool) -> Self {
        let part = self.part.filter(|_| !undo);
        Self { part, ..self }
    }

    fn bare(self) -> Self {
        Self { icon: None, ..self }
    }

    fn when(self, possible: bool) -> Self {
        let does = if possible { self.does } else { Does::Nothing };
        Self { does, ..self }
    }

    /// With a check mark if it is `on`, and no icon otherwise.
    fn checked(self, on: bool) -> Self {
        let icon = on.then_some(Icon::Done);
        Self { icon, ..self }
    }
}

/// None for a folder the sidebar lists anyway.
fn bookmark(facts: &Facts<'_>, location: &Location) -> Option<Entry> {
    if Place::of(location).is_some() {
        return None;
    }
    let (icon, label) = if facts.bookmarked {
        (Icon::Bookmark, "Remove Bookmark")
    } else {
        (Icon::BookmarkAdd, "Add Bookmark")
    };
    let bookmark = sends(icon, label, Message::Bookmark(location.clone()));
    Some(bookmark.part(MenuPart::Bookmark).kept_if(facts.bookmarked))
}

fn as_root(facts: &Facts<'_>) -> Option<Entry> {
    match facts.root {
        Root::Possible => Some(command(Icon::Shield, "Open as Root", Command::AsRoot)),
        Root::Missing => {
            let label = "Open as Root (needs gvfs-admin)";
            Some(entry(Icon::Shield, label, Does::Nothing).part(MenuPart::Root))
        }
        Root::Never => None,
    }
}

fn terminal(folder: &Location) -> Entry {
    let reachable = folder.reachable_path().is_some();
    command(Icon::Terminal, "Open in Terminal", Command::Terminal).when(reachable)
}

fn actions(facts: &Facts<'_>, fits: impl Fn(&Action) -> bool) -> Vec<Option<Entry>> {
    let fitting = facts.actions.iter().enumerate();
    fitting
        .filter(|(_, action)| fits(action))
        .map(|(index, action)| Some(sends(Icon::Play, &action.name, Message::Act(index)).bare()))
        .collect()
}

/// The same menu for a window that has only one pane.
pub fn without_panes(items: Vec<Item>) -> Vec<Item> {
    let for_panes = |entry: &Entry| match &entry.does {
        Does::Send(message) => matches!(
            **message,
            Message::OpenAcross(_) | Message::Command(Command::TogglePanes)
        ),
        _ => false,
    };
    let items = items.into_iter();
    items
        .filter(|item| !matches!(item, Item::Entry(entry) if for_panes(entry)))
        .collect()
}

/// Whether `file` is an archive that can be unpacked.
pub fn is_archive(file: &File) -> bool {
    let name = file.location.file_name();
    !file.is_folder() && name.is_some_and(|name| Format::of(&name).is_some())
}

/// The menu of the selected `files`, of which there is at least one.
pub fn for_files(files: &[&File], facts: &Facts<'_>) -> Vec<Item> {
    if facts.here.is_trash() {
        return in_trash(files);
    }
    let only = match files {
        [only] => Some(*only),
        _ => None,
    };
    let folder = only.filter(|file| file.is_folder());
    let listed = files.iter().any(|file| file.target.is_some());
    let reachable = files
        .iter()
        .all(|file| file.destination().reachable_path().is_some());
    let archives = files.iter().all(|file| is_archive(file));
    let has = |present: bool, entry: Entry| present.then_some(entry);
    let into = folder.map(|folder| folder.destination().clone());
    let [open, ways @ ..] = opening(files, listed || facts.results);

    Groups::default()
        .with([open].into_iter().chain(running(facts.runs)).chain(ways))
        .with([
            folder.map(|folder| terminal(folder.destination())),
            folder.and_then(|_| as_root(facts)),
        ])
        .with([
            has(!listed, command(Icon::Cut, "Cut", Command::Cut)),
            Some(command(Icon::Copy, "Copy", Command::Copy)),
            into.map(|into| {
                let paste = Message::PasteInto(into);
                sends(Icon::Paste, "Paste into Folder", paste).when(facts.can_paste)
            }),
            Some(command(Icon::Text, "Copy Path", Command::CopyPath)),
        ])
        .with([
            facts.across.map(|can| {
                let command = command(Icon::Copy, "Copy to Other Pane", Command::CopyAcross);
                command.when(can)
            }),
            facts.across.filter(|_| !listed).map(|can| {
                let command = command(Icon::Right, "Move to Other Pane", Command::MoveAcross);
                command.when(can)
            }),
            Some(command(Icon::Copy, "Copy to…", Command::CopyTo)),
            has(!listed, command(Icon::Right, "Move to…", Command::MoveTo)),
        ])
        .with([
            has(!listed, command(Icon::Edit, "Rename…", Command::Rename)),
            has(
                !listed,
                command(Icon::Copy, "Duplicate", Command::Duplicate).bare(),
            ),
            has(!listed, command(Icon::Link, "Make Link", Command::MakeLink)),
        ])
        .with([
            has(
                archives,
                command(Icon::Extract, "Extract Here", Command::ExtractHere).when(reachable),
            ),
            has(
                archives,
                command(Icon::Extract, "Extract To…", Command::ExtractTo)
                    .bare()
                    .when(reachable),
            ),
            has(
                !listed,
                command(Icon::Archive, "Compress…", Command::Compress).when(reachable),
            ),
        ])
        .with(actions(facts, |action| action.fits(files)))
        .with([facts.synced.map(|synced| syncing(synced, facts.sync_page))])
        .with([
            has(can_pin(facts.here) && !listed, pin(files)),
            has(facts.here.scheme() != "admin", favorite(facts)),
            folder.and_then(|folder| bookmark(facts, folder.destination())),
        ])
        .with([
            has(
                !listed,
                command(Icon::Trash, "Move to Trash", Command::Trash),
            ),
            Some(command(Icon::Info, "Properties", Command::Properties)),
        ])
        .0
}

fn pin(files: &[&File]) -> Entry {
    let pinned = files.iter().all(|file| file.pinned);
    let (icon, label) = if pinned {
        (Icon::Unpin, "Unpin")
    } else {
        (Icon::Pin, "Pin to Top")
    };
    command(icon, label, Command::Pin).kept_if(pinned)
}

fn favorite(facts: &Facts<'_>) -> Entry {
    let (icon, label) = if facts.favorite {
        (Icon::Unstar, "Remove from Favorites")
    } else {
        (Icon::Star, "Add to Favorites")
    };
    command(icon, label, Command::Favorite).kept_if(facts.favorite)
}

/// The ways to open `files`, which may be `listed` from other folders.
fn opening(files: &[&File], listed: bool) -> [Option<Entry>; 6] {
    let only = match files {
        [only] => Some(*only),
        _ => None,
    };
    let folder = only.filter(|file| file.is_folder());
    let all_folders = files.iter().all(|file| file.is_folder());
    [
        Some(command(Icon::FolderOpen, "Open", Command::Open)),
        all_folders.then_some(command(Icon::Plus, "Open in New Tab", Command::OpenInTab)),
        folder.map(|folder| {
            let message = Message::OpenAcross(folder.destination().clone());
            sends(Icon::DualPane, "Open in Other Pane", message).part(MenuPart::OtherPane)
        }),
        folder.map(|folder| {
            let message = Message::OpenWindow(folder.destination().clone());
            sends(Icon::External, "Open in New Window", message).part(MenuPart::NewWindow)
        }),
        Some(entry(Icon::Package, OPEN_WITH, Does::Open(looking())).part(MenuPart::OpenWith)),
        only.filter(|_| listed).map(|file| {
            let message = Message::Reveal(file.destination().clone());
            sends(Icon::Folder, "Show in Its Folder", message)
        }),
    ]
}

/// What can be done with a program beside opening it.
fn running(runs: Option<Runnable>) -> [Option<Entry>; 3] {
    let in_terminal = "Run in Terminal";
    [
        runs.map(|_| command(Icon::Play, "Run", Command::Run)),
        runs.map(|_| command(Icon::Terminal, in_terminal, Command::RunInTerminal)),
        (runs == Some(Runnable::Script))
            .then(|| command(Icon::Documents, "Open in Editor", Command::OpenInEditor)),
    ]
}

fn in_trash(files: &[&File]) -> Vec<Item> {
    let known = files.iter().all(|file| file.trashed.is_some());
    Groups::default()
        .with([
            Some(command(Icon::Undo, "Restore", Command::Restore).when(known)),
            Some(command(Icon::Folder, "Restore To…", Command::RestoreTo).when(known)),
        ])
        .with([
            Some(command(Icon::Cut, "Cut", Command::Cut)),
            Some(command(Icon::Copy, "Copy", Command::Copy)),
        ])
        .with([Some(command(
            Icon::Trash,
            "Delete Permanently…",
            // Files that are in the trash already go for good by it.
            Command::Trash,
        ))])
        .with([Some(command(Icon::Info, "Properties", Command::Properties))])
        .0
}

/// Whether files in `folder` can come before the others.
pub fn can_pin(folder: &Location) -> bool {
    is_real(folder) && folder.scheme() != "admin"
}

/// A folder that holds the files it shows.
pub fn is_real(folder: &Location) -> bool {
    !folder.is_trash() && !folder.is_listing()
}

/// The menu of the folder itself, beside its files.
pub fn for_folder(facts: &Facts<'_>, is_empty: bool) -> Vec<Item> {
    let trash = facts.here.is_trash();
    let listing = facts.here.is_listing();
    let real = is_real(facts.here);
    // What is made or put here would not be seen among files found.
    let takes = real && !facts.results;
    let has = |present: bool, entry: Entry| present.then_some(entry);
    let has_files = |present: bool, entry: Entry| has(present, entry.when(!is_empty));

    Groups::default()
        .with([
            has(
                takes,
                command(Icon::NewFolder, "New Folder", Command::NewFolder),
            ),
            has(
                takes,
                entry(Icon::NewFile, NEW_FILE, Does::Open(new_files(&[]))),
            ),
            has_files(
                trash,
                command(Icon::Trash, "Empty Trash…", Command::EmptyTrash),
            ),
        ])
        .with([
            has(
                !listing && !facts.results,
                command(Icon::Paste, "Paste", Command::Paste).when(facts.can_paste),
            ),
            has_files(
                true,
                command(Icon::Ok, "Select All", Command::SelectAll).bare(),
            ),
        ])
        .with([
            has(real, terminal(facts.here)),
            as_root(facts).filter(|_| real),
        ])
        .with([
            Some(entry(Icon::Grid, "View", Does::Open(views(facts))).part(MenuPart::View)),
            Some(
                entry(Icon::Sort, "Sort by", Does::Open(orders(facts.view))).part(MenuPart::SortBy),
            ),
        ])
        .with(actions(facts, |action| {
            real && action.shown_for == For::Background
        }))
        .with([facts.synced.map(|synced| syncing(synced, facts.sync_page))])
        .with([
            real.then(|| bookmark(facts, facts.here)).flatten(),
            has(real, command(Icon::Info, "Properties", Command::Properties)),
        ])
        .0
}

/// The main menu, for what is not about certain files. A `window` of its own, not one in which
/// another program lets choose files, has settings and other windows. What can be undone and done
/// again is in `history`.
pub fn main(facts: &Facts<'_>, history: (bool, bool), window: bool) -> Vec<Item> {
    let takes = is_real(facts.here) && !facts.results;
    let pastes = !facts.here.is_listing() && !facts.results && facts.can_paste;
    let everywhere = "Search Everywhere";
    Groups::default()
        .with([
            Some(command(Icon::NewFolder, "New Folder", Command::NewFolder).when(takes)),
            Some(entry(Icon::NewFile, NEW_FILE, Does::Open(new_files(&[]))).when(takes)),
        ])
        .with([
            Some(command(Icon::Paste, "Paste", Command::Paste).when(pastes)),
            Some(command(Icon::Undo, "Undo", Command::Undo).when(history.0)),
            Some(command(Icon::Redo, "Redo", Command::Redo).when(history.1)),
        ])
        .with([
            Some(command(Icon::Refresh, "Reload", Command::Reload)),
            Some(command(Icon::Search, everywhere, Command::SearchEverywhere)),
            Some(
                command(Icon::Shown, "Hidden Files", Command::ToggleHidden)
                    .checked(facts.show_hidden),
            ),
        ])
        .with([
            window.then(|| command(Icon::External, "New Window", Command::NewWindow)),
            window.then(|| command(Icon::Settings, "Settings", Command::Settings)),
        ])
        .0
}

/// What can be done with the synced folder that the files are in.
fn syncing(Synced { folder, spot }: Synced<'_>, has_page: bool) -> Entry {
    const LONGEST: usize = 24;
    let paused = folder.status == Some(Status::Paused);
    let mut name = plain(&folder.name).into_owned();
    if let Some((end, _)) = name.char_indices().nth(LONGEST) {
        name.truncate(end);
        name.push('…');
    }
    let (icon, verb) = if paused {
        (Icon::Play, "Resume")
    } else {
        (Icon::Pause, "Pause")
    };
    let scan = Message::Sync(Sync::Rescan(spot.clone()));
    let pause = Message::Sync(Sync::Pause(folder.id.clone(), !paused));
    let items = Groups::default()
        .with([
            Some(sends(Icon::Refresh, "Look for Changes", scan).when(!paused)),
            Some(sends(icon, &format!("{verb} “{name}”"), pause)),
        ])
        .with([Some(
            sends(Icon::Globe, "Open Syncthing", Message::Sync(Sync::Page)).when(has_page),
        )]);
    entry(Icon::Sync, "Syncthing", Does::Open(items.0)).part(MenuPart::Syncthing)
}

fn views(facts: &Facts<'_>) -> Vec<Item> {
    let mode = |icon, label, mode| {
        command(icon, label, Command::Show(mode)).checked(facts.view.mode == mode)
    };
    Groups::default()
        .with([
            Some(mode(Icon::Grid, "Icons", Mode::Grid)),
            Some(mode(Icon::List, "List", Mode::List)),
        ])
        .with([
            Some(command(Icon::Zoom, "Larger", Command::Zoom(1)).bare()),
            Some(command(Icon::Zoom, "Smaller", Command::Zoom(-1)).bare()),
            Some(command(Icon::Zoom, "Usual Size", Command::ZoomReset).bare()),
        ])
        .with([
            Some(
                command(Icon::Shown, "Hidden Files", Command::ToggleHidden)
                    .checked(facts.show_hidden),
            ),
            Some(
                command(Icon::Shown, "Second Pane", Command::TogglePanes)
                    .checked(facts.across.is_some()),
            ),
        ])
        .0
}

/// The ways to sort: by what the list usually shows, and what it shows here.
fn orders(View { sort, columns, .. }: View) -> Vec<Item> {
    let by = |by| {
        let label = Column::by(by).title();
        let chosen = sort.by == by;
        let entry = sends(Icon::Done, label, Message::SortBy(by)).checked(chosen);
        // Choosing it again turns it round.
        let keys = match (chosen, sort.reversed) {
            (true, true) => "reversed".to_owned(),
            _ => String::new(),
        };
        Some(Entry { keys, ..entry })
    };
    let offered = |by: &SortBy| Columns::default().has(*by) || columns.has(*by) || sort.by == *by;
    let others = Columns::ALL.into_iter().filter(offered);
    Groups::default()
        .with(std::iter::once(SortBy::Name).chain(others).map(by))
        .0
}

/// The menu of the list's header, to choose from its columns. There is room for those `shown`.
pub fn for_header(chosen: Columns, shown: &[Column]) -> Vec<Item> {
    let name = entry(Icon::Done, Column::Name.title(), Does::Nothing);
    let columns = Columns::ALL.map(|by| {
        let (column, on) = (Column::by(by), chosen.has(by));
        let entry = sends(
            Icon::Done,
            column.title(),
            Message::ShowColumns(chosen.toggled(by)),
        )
        .checked(on);
        let keys = if on && !shown.contains(&column) {
            "no room".to_owned()
        } else {
            String::new()
        };
        Entry { keys, ..entry }
    });
    let usual = sends(
        Icon::Undo,
        "Use Default",
        Message::ShowColumns(Columns::default()),
    )
    .bare();
    Groups::default()
        .with(std::iter::once(name).chain(columns).map(Some))
        .with([Some(usual.when(chosen != Columns::default()))])
        .0
}

/// What stands in “Open With” until the programs are known.
fn looking() -> Vec<Item> {
    vec![Item::Entry(entry(Icon::Waiting, "Looking…", Does::Nothing))]
}

/// The submenu to open `files` in one of `programs`, which can be changed if all are of one `kind`.
pub fn programs(programs: &[Program], files: &[Location], kind: Option<&Arc<str>>) -> Vec<Item> {
    let open = |program: &Program| {
        let message = Message::OpenIn(program.id.clone(), program.name.clone(), files.to_vec());
        Some(Entry {
            program: Some(Box::new(program.clone())),
            ..sends(Icon::Package, &program.name, message)
        })
    };
    let other = command(Icon::More, "Other Program…", Command::OpenWith).bare();
    let edit = kind.map(|kind| {
        sends(
            Icon::Edit,
            "Edit List…",
            Message::EditPrograms(kind.clone()),
        )
    });
    Groups::default()
        .with(programs.iter().take(MOST_PROGRAMS).map(open))
        .with([Some(other), edit])
        .0
}

/// The submenu to make a file, empty or from one of `templates`.
pub fn new_files(templates: &[Template]) -> Vec<Item> {
    let from = |template: &Template| {
        let message = Message::NewFile(Some(template.clone()));
        Some(sends(
            Icon::File,
            fubako_core::entry::split_extension(&template.name).0,
            message,
        ))
    };
    Groups::default()
        .with([Some(sends(
            Icon::NewFile,
            "Empty File",
            Message::NewFile(None),
        ))])
        .with(templates.iter().map(from))
        .0
}

/// The ways to open a folder that is not among the files.
fn ways_to(folder: &Location) -> [Entry; 4] {
    let elsewhere = |part: MenuPart, message: fn(Location) -> Message| {
        sends(part.icon(), part.name(), message(folder.clone())).part(part)
    };
    [
        sends(Icon::FolderOpen, "Open", Message::Go(folder.clone())),
        elsewhere(MenuPart::NewTab, Message::OpenTab),
        elsewhere(MenuPart::OtherPane, Message::OpenAcross),
        elsewhere(MenuPart::NewWindow, Message::OpenWindow),
    ]
}

/// The menu of a folder in the path bar.
pub fn for_step(folder: &Location, facts: &Facts<'_>) -> Vec<Item> {
    let real = is_real(folder);
    let at = |icon, label, command| Entry {
        part: MenuPart::of(command),
        ..sends(icon, label, Message::At(folder.clone(), command))
    };
    let [open, elsewhere @ ..] = ways_to(folder);
    let open = open.when(folder != facts.here);
    let paste = sends(
        Icon::Paste,
        "Paste into Folder",
        Message::PasteInto(folder.clone()),
    );
    let reachable = folder.reachable_path().is_some();
    let root = matches!(facts.root, Root::Possible);
    Groups::default()
        .with([open].into_iter().chain(elsewhere).map(Some))
        .with([
            real.then(|| at(Icon::Terminal, "Open in Terminal", Command::Terminal).when(reachable)),
            if root {
                Some(at(Icon::Shield, "Open as Root", Command::AsRoot))
            } else {
                as_root(facts)
            },
        ])
        .with([
            real.then(|| paste.when(facts.can_paste)),
            Some(at(Icon::Text, "Copy Path", Command::CopyPath)),
        ])
        .with([
            folder
                .is_trash()
                .then(|| command(Icon::Trash, "Empty Trash…", Command::EmptyTrash)),
            real.then(|| bookmark(facts, folder)).flatten(),
            real.then(|| at(Icon::Info, "Properties", Command::Properties)),
        ])
        .0
}

/// The menu of a place in the sidebar.
pub fn for_place(place: &Location, is_bookmark: bool, device: Option<&Device>) -> Vec<Item> {
    Groups::default()
        .with(ways_to(place).map(Some))
        .with([
            place
                .is_trash()
                .then(|| command(Icon::Trash, "Empty Trash…", Command::EmptyTrash)),
            (is_bookmark && Place::of(place).is_none()).then(|| {
                let remove = Message::Bookmark(place.clone());
                sends(Icon::Bookmark, "Remove Bookmark", remove)
            }),
            device.filter(|device| device.removable).map(|device| {
                let message = Message::RemoveDevice(device.id.clone());
                sends(Icon::Eject, sidebar::removal(device.kind), message)
            }),
        ])
        .0
}
