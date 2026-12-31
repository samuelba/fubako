//! The window as a dialog in which files are chosen for another program.

use std::sync::Arc;

use fubako_core::entry::{plain, split_extension};
use fubako_core::ops::names;
use fubako_core::sieve::Sieve;
use fubako_core::{Entry, Error, Location, list};
use fubako_ui::{space, widget};
use iced::widget::text_input;
use iced::widget::{Id, Row, checkbox, column, container, operation, row, text};
use iced::{Alignment, Element, Length, Task, window};
use unicode_segmentation::UnicodeSegmentation as _;

use super::changes::Confirm;
use super::folder::State;
use super::keys::Command;
use super::tab::Way;
use super::{App, Message, style, tabs};
use crate::chooser::{self, Answer, Ask, Extra, What};
use crate::storage::{paths, store};
use crate::work;

/// Remembers the folder something was last chosen in.
const LAST: &str = "chosen.ron";
/// The widest a drop-down list of the program that asks gets.
const WIDEST: f32 = 220.0;
/// How many letters of what that program says are shown.
const LONGEST_BUTTON: usize = 40;
const LONGEST_LABEL: usize = 200;
/// How many files that are to be saved together are named.
const MOST_NAMED: usize = 5;

#[derive(Debug, Clone)]
pub enum Event {
    Named(String),
    /// The filter with this number is wanted.
    Filtered(usize),
    /// The extra with this number has this answer.
    Extra(usize, String),
    Accept,
    Cancel,
    /// What became of the files that were accepted with this number.
    Settled(u64, Result<Settled, String>),
}

/// Files that are to be the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    /// They are there.
    These(Vec<Location>),
    /// One to be written.
    New(Location),
    /// Some to be written in a folder, under names like these.
    AllNew(Location, Vec<Vec<u8>>),
}

/// What accepting files leads to. They are addresses that any program can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// It is a folder, to be shown.
    Into(Location),
    /// There is such a file already, which may be a link to the last.
    Taken(Location, String, Option<String>),
    Done(Vec<String>),
}

#[derive(Debug)]
pub struct Choosing {
    ask: Ask,
    /// The name to save a file under.
    pub name: String,
    /// It was typed since a file was last picked.
    pub typed: bool,
    /// Counts what was accepted, to tell late answers apart.
    accepted: u64,
    /// What was accepted last.
    sent: Option<Wanted>,
    pub answer: Option<Answer>,
}

const CANCEL: &str = "Cancel";

pub fn name_field() -> Id {
    Id::new("name to save")
}

impl Choosing {
    pub fn new(mut ask: Ask) -> Self {
        let name = match &ask.what {
            // What another program suggests is only a name, and is what it looks like.
            What::Save { name } => plain(name.rsplit('/').next().unwrap_or_default()).into_owned(),
            _ => String::new(),
        };
        ask.filter = ask.filter.min(ask.filters.len().saturating_sub(1));
        Self {
            ask,
            name,
            typed: false,
            accepted: 0,
            sent: None,
            answer: None,
        }
    }

    /// The folder to begin in, and what to select there.
    pub fn start(&self) -> (Option<Location>, Vec<Location>) {
        let start = self.ask.start.as_deref().and_then(Location::from_uri);
        let start = start.or_else(last).filter(|it| it.scheme() != "admin");
        match start.as_ref().and_then(Location::path) {
            Some(path) if path.is_file() => (
                start.as_ref().and_then(Location::parent),
                start.into_iter().collect(),
            ),
            Some(path) if !path.is_dir() => {
                (start.as_ref().and_then(tabs::nearest_folder), Vec::new())
            }
            _ => (start, Vec::new()),
        }
    }

    pub fn title(&self) -> String {
        let title = short(self.ask.title.trim(), LONGEST_LABEL);
        if !title.is_empty() {
            return title;
        }
        match self.ask.what {
            What::Files { several: false } => "Open a file",
            What::Files { several: true } => "Open files",
            What::Folders { several: false } => "Choose a folder",
            What::Folders { several: true } => "Choose folders",
            What::Save { .. } => "Save a file",
            What::SaveAll { .. } => "Save files",
        }
        .to_owned()
    }

    fn button(&self) -> String {
        let asked = self.ask.accept.as_deref().map(without_mnemonic);
        // It is not to be taken for the other button.
        let asked = asked.filter(|label| {
            let label = label.trim();
            !label.is_empty() && !label.eq_ignore_ascii_case(CANCEL)
        });
        asked.unwrap_or_else(|| {
            match self.ask.what {
                What::Files { .. } => "Open",
                What::Folders { .. } => "Choose",
                What::Save { .. } => "Save",
                What::SaveAll { .. } => "Save Here",
            }
            .to_owned()
        })
    }

    pub fn is_saving(&self) -> bool {
        matches!(self.ask.what, What::Save { .. })
    }

    /// Only folders can be the answer.
    fn is_for_folders(&self) -> bool {
        matches!(self.ask.what, What::Folders { .. } | What::SaveAll { .. })
    }

    fn several(&self) -> bool {
        matches!(
            self.ask.what,
            What::Files { several: true } | What::Folders { several: true }
        )
    }

    /// What of a folder is shown.
    pub fn sieve(&self) -> Option<Arc<Sieve>> {
        if self.is_for_folders() {
            return Some(Arc::new(Sieve::folders()));
        }
        let filter = self.ask.filters.get(self.ask.filter)?;
        Some(Arc::new(Sieve::any(&filter.rules)))
    }

    /// Words for a folder in which the sieve leaves nothing.
    pub fn nothing(&self) -> &'static str {
        if self.is_for_folders() {
            "There are no folders in here"
        } else {
            "There are no files of this kind in here"
        }
    }
}

/// The label of a button without the marks for its key: `_Open` is `Open`, and `__` is `_`.
fn without_mnemonic(label: &str) -> String {
    let mut shown = String::new();
    let mut letters = label.chars();
    while let Some(letter) = letters.next() {
        if letter == '_' {
            shown.extend(letters.next());
        } else {
            shown.push(letter);
        }
    }
    short(&shown, LONGEST_BUTTON)
}

/// At most so many letters of what another program says.
fn short(text: &str, most: usize) -> String {
    let mut letters = text.graphemes(true);
    let mut shown: String = letters.by_ref().take(most).collect();
    if letters.next().is_some() {
        shown.push('…');
    }
    plain(&shown).into_owned()
}

/// The names of files that are to be saved together, without the folders before them.
fn listed(names: &[Vec<u8>]) -> String {
    let shown = names.iter().take(MOST_NAMED).map(|name| {
        let name = String::from_utf8_lossy(name);
        short(name.rsplit('/').next().unwrap_or_default(), LONGEST_BUTTON)
    });
    let shown = shown.collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(MOST_NAMED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// Where a link leads.
fn end_of(entry: &Entry) -> Option<String> {
    let link = entry.link.as_ref()?;
    let path = entry.location.path();
    let end = path.and_then(|path| std::fs::canonicalize(path).ok());
    let end = end.unwrap_or_else(|| link.target.clone());
    Some(plain(&end.to_string_lossy()).into_owned())
}

fn last() -> Option<Location> {
    let uri: String = store::read(&paths::state(LAST)?)?;
    Location::from_uri(&uri)
}

/// Looks at what is there. Blocks.
fn settle(wanted: Wanted) -> Result<Settled, String> {
    let told = |file: &Location| {
        let path = file.reachable_path();
        path.map(|path| Location::local(path).uri())
            .ok_or_else(|| format!("Other programs cannot reach “{}”", file.label()))
    };
    let writable = |folder: Option<Location>| match folder {
        Some(folder) if folder.is_trash() => Err("Files cannot be saved in the trash".to_owned()),
        Some(folder) if folder.is_listing() => {
            Err(format!("Files cannot be saved in “{}”", folder.label()))
        }
        _ => Ok(()),
    };
    match wanted {
        Wanted::These(files) => {
            let files: Result<_, _> = files.iter().map(told).collect();
            Ok(Settled::Done(files?))
        }
        Wanted::New(file) => {
            writable(file.parent())?;
            let uri = told(&file)?;
            match list::entry(&file, &gio::Cancellable::new()) {
                Ok(entry) if entry.is_folder() => Ok(Settled::Into(entry.destination().clone())),
                Ok(entry) => Ok(Settled::Taken(file, uri, end_of(&entry))),
                Err(Error::NotFound) => Ok(Settled::Done(vec![uri])),
                Err(error) => Err(format!("“{}” cannot be saved: {error}", file.label())),
            }
        }
        Wanted::AllNew(folder, wanted) => {
            writable(Some(folder.clone()))?;
            let there = list::list(&folder, &gio::Cancellable::new());
            let there = there.map_err(|error| format!("Nothing can be saved there: {error}"))?;
            let mut taken: std::collections::HashSet<std::ffi::OsString> = there
                .iter()
                .filter_map(|entry| entry.location.file_name())
                .collect();
            let files: Result<_, _> = wanted
                .into_iter()
                .map(|name| {
                    use std::os::unix::ffi::OsStringExt as _;
                    let name = std::ffi::OsString::from_vec(name);
                    let name = std::path::Path::new(&name).file_name();
                    let mut name = name.ok_or("A file has no name")?.to_owned();
                    if taken.contains(&name) {
                        name = names::another(&name, false, |name| taken.contains(name));
                    }
                    let uri = told(&folder.join(&name));
                    taken.insert(name);
                    uri
                })
                .collect();
            Ok(Settled::Done(files?))
        }
    }
}

impl App {
    /// A window that asks for files.
    pub(super) fn choosing(ask: Ask) -> (Self, Task<Message>) {
        let choosing = Choosing::new(ask);
        let (folder, selected) = choosing.start();
        let saving = choosing.is_saving();
        let stem = split_extension(&choosing.name).0.graphemes(true).count();
        let folders = folder.into_iter().collect();
        let (app, task) = Self::begin_with(Some(choosing), folders, &selected);
        let focus = if saving {
            operation::focus(name_field()).chain(operation::select_range(name_field(), 0, stem))
        } else {
            Task::none()
        };
        (app, Task::batch([task, focus]))
    }

    pub(super) fn sieve(&self) -> Option<Arc<Sieve>> {
        self.choosing.as_ref()?.sieve()
    }

    pub(super) fn is_answered(&self) -> bool {
        let choosing = self.choosing.as_ref();
        choosing.is_some_and(|choosing| choosing.answer.is_some())
    }

    pub(super) fn update_choosing(&mut self, event: Event) -> Task<Message> {
        let blocked = self.is_blocked();
        let wanted = matches!(event, Event::Settled(..))
            .then(|| self.wanted())
            .flatten();
        let Some(choosing) = &mut self.choosing else {
            return Task::none();
        };
        match event {
            Event::Named(name) => {
                choosing.name = name;
                choosing.typed = true;
            }
            Event::Filtered(filter) => {
                choosing.ask.filter = filter;
                let sieve = choosing.sieve();
                for tab in &mut self.tabs {
                    tab.folder.sift(sieve.clone());
                }
                self.match_again();
            }
            Event::Extra(index, chosen) => {
                if let Some(extra) = choosing.ask.extras.get_mut(index) {
                    extra.chosen = chosen;
                }
            }
            Event::Accept if !blocked => return self.accept(),
            Event::Cancel if !blocked => return self.command(Command::Quit),
            // Only if it is still what is wanted, and nothing else is asked meanwhile.
            Event::Settled(number, settled)
                if number == choosing.accepted
                    && wanted.is_some()
                    && wanted == choosing.sent.take() =>
            {
                match settled {
                    _ if blocked => {}
                    Ok(Settled::Into(folder)) => return self.go(folder, Way::To),
                    Ok(Settled::Taken(file, uri, end)) => {
                        self.confirm = Some(Confirm::Replace(file, uri, end));
                    }
                    Ok(Settled::Done(files)) => return self.answer_with(files),
                    Err(error) => return self.toast(error),
                }
            }
            Event::Accept | Event::Cancel | Event::Settled(..) => {}
        }
        Task::none()
    }

    /// Goes into the selected folder, or takes what is selected.
    pub(super) fn open_chosen(&mut self, take: bool) -> Task<Message> {
        if self.choosing.as_ref().is_some_and(|it| !it.typed) {
            self.take_name();
        }
        let selection = self.tab().folder.selection();
        if let [only] = selection.as_slice()
            && only.is_folder()
            && !take
        {
            let folder = only.destination().clone();
            return self.go(folder, Way::To);
        }
        self.accept()
    }

    /// The name of the selected file is the one to save under.
    pub(super) fn take_name(&mut self) {
        let Some(choosing) = self.choosing.as_mut().filter(|it| it.is_saving()) else {
            return;
        };
        let selected = self.tabs[self.current].folder.only_selected();
        if let Some(file) = selected.filter(|entry| !entry.is_folder()) {
            choosing.name.clone_from(&file.name);
            choosing.typed = false;
        }
    }

    /// What would be the answer now, if it can be one.
    fn wanted(&self) -> Option<Wanted> {
        let choosing = self.choosing.as_ref().filter(|it| it.answer.is_none())?;
        let folder = &self.tab().folder;
        if folder.state != State::Ready {
            return None;
        }
        let here = &folder.location;
        if let What::Save { .. } = choosing.ask.what {
            // What a search found is in a folder of its own.
            let picked = folder.only_selected().filter(|entry| !entry.is_folder());
            let beside = picked.and_then(|entry| entry.destination().parent());
            let possible = names::objection(&choosing.name).is_none();
            return possible
                .then(|| Wanted::New(beside.as_ref().unwrap_or(here).join(&choosing.name)));
        }
        let selection = folder.selection();
        if selection.len() > 1 && !choosing.several() {
            return None;
        }
        let fits = |folder: bool| folder == choosing.is_for_folders();
        if !selection.iter().all(|entry| fits(entry.is_folder())) {
            return None;
        }
        let mut chosen: Vec<Location> = selection
            .iter()
            .map(|entry| entry.destination().clone())
            .collect();
        if chosen.is_empty() && choosing.is_for_folders() {
            chosen.push(here.clone());
        }
        match &choosing.ask.what {
            _ if chosen.is_empty() => None,
            What::SaveAll { names } => Some(Wanted::AllNew(chosen.remove(0), names.clone())),
            _ => Some(Wanted::These(chosen)),
        }
    }

    fn accept(&mut self) -> Task<Message> {
        let selection = self.tab().folder.selection();
        if let [only] = selection.as_slice()
            && only.is_folder()
            && let Some(What::Files { .. }) = self.choosing.as_ref().map(|it| &it.ask.what)
        {
            let folder = only.destination().clone();
            return self.go(folder, Way::To);
        }
        let Some(wanted) = self.wanted() else {
            return Task::none();
        };
        let Some(choosing) = &mut self.choosing else {
            return Task::none();
        };
        choosing.accepted += 1;
        choosing.sent = Some(wanted.clone());
        let number = choosing.accepted;
        Task::perform(work::run(move || settle(wanted)), move |settled| {
            let settled = settled.unwrap_or_else(|| Err("That did not work".to_owned()));
            Message::Choosing(Event::Settled(number, settled))
        })
    }

    /// Tells the program that asked, and closes.
    pub(super) fn answer_with(&mut self, files: Vec<String>) -> Task<Message> {
        let here = self.tab().location().uri();
        let Some(choosing) = self.choosing.as_mut().filter(|it| it.answer.is_none()) else {
            return Task::none();
        };
        let extras = choosing.ask.extras.iter();
        let answer = Answer {
            files,
            filter: choosing.ask.filter,
            extras: extras
                .map(|extra| (extra.id.clone(), extra.chosen.clone()))
                .collect(),
        };
        chooser::tell(&answer);
        choosing.answer = Some(answer);
        if let Some(path) = paths::state(LAST)
            && let Err(error) = store::save(&path, &here)
        {
            tracing::warn!(%error, "the folder is not remembered");
        }
        window::latest().and_then(|id| Task::done(Message::CloseRequested(id)))
    }

    /// The lower end of the window, with what is to be answered.
    pub(super) fn choosing_bar(&self) -> Option<Element<'_, Message>> {
        let choosing = self.choosing.as_ref()?;
        let palette = self.palette;
        let send = Message::Choosing;
        let selection = self.tab().folder.selection();
        let into_folder = matches!(choosing.ask.what, What::Files { .. })
            && matches!(selection.as_slice(), [only] if only.is_folder());
        let label = choosing.button();
        let accept: Element<'_, Message> = if into_folder || self.wanted().is_some() {
            widget::accent_button(label, palette, send(Event::Accept))
        } else {
            widget::secondary_button(label, palette, None)
        };
        let folder = Message::Command(Command::NewFolder);
        let note = if selection.len() > 1 && !choosing.several() && !choosing.is_saving() {
            "Only one can be chosen"
        } else {
            ""
        };
        let mut buttons = row![
            widget::secondary_button("New Folder", palette, folder),
            text(note)
                .size(13)
                .style(style::muted(palette))
                .width(Length::Fill),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        let filters = &choosing.ask.filters;
        if let Some(filter) = filters.get(choosing.ask.filter) {
            let options = filters.iter().enumerate();
            let options = options
                .map(|(id, filter)| Named::new(id, &filter.name))
                .collect();
            let chosen = Named::new(choosing.ask.filter, &filter.name);
            buttons = buttons.push(self.pick(options, chosen, move |id| send(Event::Filtered(id))));
        }
        let buttons = buttons
            .push(widget::secondary_button(
                CANCEL,
                palette,
                send(Event::Cancel),
            ))
            .push(accept);
        let mut bar = column![].spacing(space::S).padding([space::S, space::M]);
        if let Some(what) = self.chosen_words(choosing) {
            bar = bar.push(what);
        }
        if !choosing.ask.extras.is_empty() {
            let extras = choosing.ask.extras.iter().enumerate();
            let extras = extras.map(|(index, extra)| self.extra(index, extra));
            let extras = Row::with_children(extras)
                .spacing(space::L)
                .align_y(Alignment::Center);
            bar = bar.push(extras.wrap());
        }
        Some(bar.push(buttons).into())
    }

    /// The field for the name, or which folder is meant.
    fn chosen_words<'a>(&'a self, choosing: &'a Choosing) -> Option<Element<'a, Message>> {
        let palette = self.palette;
        let line = |label: &'static str, element: Element<'a, Message>| {
            row![text(label).size(13).color(palette.muted), element]
                .spacing(space::S)
                .align_y(Alignment::Center)
                .into()
        };
        let words = |words: String| {
            let words = plain(&words).into_owned();
            let color = widget::distinct(palette.text, &words);
            let words = text(words).size(13).color(color);
            container(words.wrapping(text::Wrapping::None))
                .width(Length::Fill)
                .clip(true)
                .into()
        };
        if choosing.is_saving() {
            let error = names::objection(&choosing.name).filter(|_| !choosing.name.is_empty());
            let field = text_input("Name", &choosing.name)
                .id(name_field())
                .on_input(|name| Message::Choosing(Event::Named(name)))
                .on_submit(Message::Choosing(Event::Accept))
                .size(13)
                .padding([6.0, space::S])
                .style(style::input(palette, error.is_some()));
            let mut content = column![field].spacing(space::XS);
            if let Some(error) = error {
                let color = widget::distinct(palette.danger, error);
                content = content.push(text(error).size(12).color(color));
            }
            return Some(line("Name", content.into()));
        }
        if !choosing.is_for_folders() {
            return None;
        }
        let selection = self.tab().folder.selection();
        let name = match selection.as_slice() {
            [] => self.name_of(self.tab().location()),
            [only] => only.name.clone(),
            many => format!("{} folders", many.len()),
        };
        let folder = line("Folder", words(name));
        let What::SaveAll { names } = &choosing.ask.what else {
            return Some(folder);
        };
        let names = listed(names);
        let color = widget::distinct(palette.text, &names);
        let names = text(names).size(13).color(color).width(Length::Fill);
        let names = names.wrapping(text::Wrapping::WordOrGlyph);
        Some(
            column![line("Files", names.into()), folder]
                .spacing(space::XS)
                .into(),
        )
    }

    fn extra<'a>(&self, index: usize, extra: &'a Extra) -> Element<'a, Message> {
        let palette = self.palette;
        let label = short(&extra.label, LONGEST_LABEL);
        let send = move |chosen| Message::Choosing(Event::Extra(index, chosen));
        if extra.options.is_empty() {
            return checkbox(extra.chosen == "true")
                .label(label)
                .on_toggle(move |on| send(on.to_string()))
                .size(16)
                .text_size(13)
                .style(style::check(palette))
                .into();
        }
        let options: Vec<Named> = extra
            .options
            .iter()
            .enumerate()
            .map(|(id, (_, label))| Named::new(id, label))
            .collect();
        let chosen = extra.options.iter().position(|(id, _)| *id == extra.chosen);
        let chosen = options[chosen.unwrap_or(0)].clone();
        let pick = self.pick(options, chosen, move |id| send(extra.options[id].0.clone()));
        row![text(label).size(13).color(palette.muted), pick]
            .spacing(space::S)
            .align_y(Alignment::Center)
            .into()
    }

    fn pick<'a>(
        &self,
        options: Vec<Named>,
        chosen: Named,
        send: impl Fn(usize) -> Message + 'a,
    ) -> Element<'a, Message> {
        let pick =
            widget::small_pick_list(options, chosen, "", self.palette, move |it| send(it.id));
        container(pick).max_width(WIDEST).into()
    }
}

/// One of some options, by its place among them, as two may have the same name.
#[derive(Debug, Clone)]
struct Named {
    id: usize,
    name: String,
}

impl Named {
    fn new(id: usize, name: &str) -> Self {
        let name = short(name, LONGEST_LABEL);
        Self { id, name }
    }
}

impl PartialEq for Named {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Display for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[cfg(test)]
mod tests {
    use fubako_core::sieve::Rule;
    use iced::keyboard::Modifiers;

    use super::*;
    use crate::app::files;
    use crate::app::folder::Pick;
    use crate::app::folder::tests::entry;
    use crate::chooser::Filter;

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    /// A window that asks, in `/a` with a folder and two files.
    fn asking(what: What) -> App {
        with(Ask {
            what,
            ..Ask::default()
        })
    }

    fn with(ask: Ask) -> App {
        let (mut app, _) = App::choosing(ask);
        let _ = app.go(at("/a"), Way::To);
        let files = ["b/", "one.png", "two.txt"].map(|name| entry(&at("/a"), name));
        app.tab_mut().fill(files.to_vec());
        app
    }

    fn pick(app: &mut App, names: &[&str]) {
        app.tab_mut().folder.clear_selection();
        for name in names {
            let position = app.tab().folder.position(&at("/a").join(name));
            app.tab_mut().folder.pick(position.unwrap(), Pick::Toggle);
        }
    }

    fn wanted(app: &mut App, names: &[&str]) -> Option<Vec<String>> {
        pick(app, names);
        match app.wanted()? {
            Wanted::These(files) => Some(files.iter().map(Location::display).collect()),
            other => panic!("{other:?}"),
        }
    }

    fn click(app: &mut App, name: &str) {
        let position = app.tab().folder.position(&at("/a").join(name));
        let event = files::Event::Pressed(position, Modifiers::empty());
        let _ = app.update(Message::Files(app.tab().id, event));
    }

    fn name(app: &App) -> &str {
        &app.choosing.as_ref().unwrap().name
    }

    #[tokio::test]
    async fn only_what_is_asked_for_can_be_chosen() {
        let mut app = asking(What::Files { several: false });
        let one = || Some(vec!["/a/one.png".to_owned()]);
        assert_eq!(wanted(&mut app, &["one.png"]), one());
        for none in [&[] as &[&str], &["b"], &["one.png", "two.txt"]] {
            assert_eq!(wanted(&mut app, none), None, "{none:?}");
        }
        let mut app = asking(What::Files { several: true });
        assert_eq!(
            wanted(&mut app, &["one.png", "two.txt"]).map(|it| it.len()),
            Some(2)
        );
        assert_eq!(wanted(&mut app, &["b", "one.png"]), None);

        let mut app = asking(What::Folders { several: false });
        assert_eq!(app.tab().folder.len(), 1, "files are not shown");
        assert_eq!(app.tab().folder.hidden(), 0, "they are not hidden files");
        assert_eq!(wanted(&mut app, &[]), Some(vec!["/a".to_owned()]));
        assert_eq!(wanted(&mut app, &["b"]), Some(vec!["/a/b".to_owned()]));
        app.tab_mut().folder.fail(Error::Denied);
        assert_eq!(wanted(&mut app, &[]), None, "it is not there");
    }

    #[tokio::test]
    async fn opening_goes_into_folders_and_takes_files() {
        let mut app = asking(What::Files { several: false });
        pick(&mut app, &["b"]);
        let _ = app.command(Command::Open);
        assert_eq!(app.tab().location(), &at("/a/b"));
        let mut app = asking(What::Files { several: false });
        pick(&mut app, &["one.png"]);
        let _ = app.command(Command::Open);
        assert_eq!(app.choosing.as_ref().unwrap().accepted, 1);
        let done = Ok(Settled::Done(vec!["file:///a/one.png".into()]));
        let _ = app.update(Message::Choosing(Event::Settled(0, done.clone())));
        assert!(!app.is_answered(), "that was an earlier one");
        let _ = app.update(Message::Choosing(Event::Settled(1, done)));
        let answer = app.choosing.as_ref().unwrap().answer.clone().unwrap();
        assert_eq!(answer.files, ["file:///a/one.png"]);
        assert_eq!(app.wanted(), None, "only once");
    }

    #[tokio::test]
    async fn a_file_is_saved_under_the_name_in_the_field() {
        let mut app = asking(What::Save {
            name: "../x/new\u{202e}.txt".into(),
        });
        assert_eq!(name(&app), "new\u{fffd}.txt");
        click(&mut app, "b");
        assert_eq!(name(&app), "new\u{fffd}.txt", "a folder has no name for it");
        click(&mut app, "two.txt");
        assert_eq!(name(&app), "two.txt");
        assert_eq!(app.wanted(), Some(Wanted::New(at("/a/two.txt"))));
        for (typed, possible) in [("", false), ("a/b", false), ("..", false), ("ok", true)] {
            let _ = app.update(Message::Choosing(Event::Named(typed.into())));
            assert_eq!(app.wanted().is_some(), possible, "{typed}");
        }
    }

    #[tokio::test]
    async fn replacing_a_file_is_asked_about_and_not_by_enter() {
        use iced::keyboard::{Key, key::Named};
        let mut app = asking(What::Save {
            name: "two.txt".into(),
        });
        let taken = Settled::Taken(at("/a/two.txt"), "file:///a/two.txt".into(), None);
        let _ = app.update(Message::Choosing(Event::Accept));
        let _ = app.update(Message::Choosing(Event::Settled(1, Ok(taken))));
        let _ = app.dialog_key(&Key::Named(Named::Enter));
        assert!(app.confirm.is_some() && !app.is_answered());
        let _ = app.update(Message::Choosing(Event::Accept));
        assert!(!app.is_answered());
        let _ = app.update(Message::Confirmed);
        assert!(app.is_answered());
    }

    #[tokio::test]
    async fn what_was_changed_since_is_not_answered() {
        let changes: [fn(&mut App); 3] = [
            |app| drop(app.update(Message::Choosing(Event::Named("else".into())))),
            |app| drop(app.go(at("/b"), Way::To)),
            |app| app.confirm = Some(Confirm::Delete(vec![at("/a/b")])),
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let mut app = asking(What::Save { name: "new".into() });
            let _ = app.update(Message::Choosing(Event::Accept));
            change(&mut app);
            let taken = Settled::Taken(at("/a/new"), "file:///a/new".into(), None);
            let _ = app.update(Message::Choosing(Event::Settled(1, Ok(taken))));
            assert!(
                !matches!(app.confirm, Some(Confirm::Replace(..))),
                "{index}"
            );
            let done = Settled::Done(vec!["file:///a/new".into()]);
            let _ = app.update(Message::Choosing(Event::Settled(1, Ok(done))));
            assert!(!app.is_answered(), "{index}");
        }
    }

    #[tokio::test]
    async fn a_typed_name_stays_and_goes_beside_the_picked_file() {
        let mut app = asking(What::Save { name: "new".into() });
        let found = ["sub/one.txt", "two.txt"].map(|name| {
            let (folder, name) = name.rsplit_once('/').unwrap_or(("", name));
            entry(&at("/a").join(folder), name)
        });
        app.tab_mut().fill(found.to_vec());
        let position = app.tab().folder.position(&at("/a/sub/one.txt"));
        let pressed = files::Event::Pressed(position, Modifiers::empty());
        let _ = app.update(Message::Files(app.tab().id, pressed));
        assert_eq!(app.wanted(), Some(Wanted::New(at("/a/sub/one.txt"))));
        let _ = app.update(Message::Choosing(Event::Named("three.txt".into())));
        let _ = app.command(Command::Open);
        assert_eq!(name(&app), "three.txt");
        assert_eq!(app.wanted(), Some(Wanted::New(at("/a/sub/three.txt"))));
    }

    #[tokio::test]
    async fn the_filter_and_the_extras_are_part_of_the_answer() {
        let filter = |name: &str, rule: &str| Filter {
            name: name.into(),
            rules: vec![Rule::Name(rule.into())],
        };
        let mut app = with(Ask {
            filters: vec![filter("Pictures", "*.png"), filter("Text", "*.txt")],
            extras: vec![Extra {
                id: "read-only".into(),
                label: "Read only".into(),
                options: Vec::new(),
                chosen: "false".into(),
            }],
            ..Ask::default()
        });
        let names = |app: &App| {
            let folder = &app.tab().folder;
            (0..folder.len())
                .map(|it| folder.entry(it).name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&app), ["b", "one.png"]);
        let _ = app.update(Message::Choosing(Event::Filtered(1)));
        assert_eq!(names(&app), ["b", "two.txt"]);
        let _ = app.open_tab(at("/a"));
        let files = ["one.png", "two.txt"].map(|name| entry(&at("/a"), name));
        app.tab_mut().fill(files.to_vec());
        assert_eq!(names(&app), ["two.txt"], "in other tabs too");
        let _ = app.update(Message::Choosing(Event::Extra(0, "true".into())));
        let _ = app.answer_with(Vec::new());
        let answer = app.choosing.unwrap().answer.unwrap();
        assert_eq!(answer.filter, 1);
        assert_eq!(answer.extras, [("read-only".into(), "true".into())]);
    }

    #[tokio::test]
    async fn what_does_not_belong_in_a_dialog_is_not_there() {
        let mut app = asking(What::Files { several: false });
        for command in [Command::TogglePanes, Command::Settings] {
            let _ = app.command(command);
        }
        assert!(app.other.is_none() && app.prompt.is_none());
        pick(&mut app, &["b"]);
        let _ = app.open_menu(iced::Point::ORIGIN, false);
        let menu = format!("{:?}", app.menu.as_ref().unwrap().items());
        assert!(menu.contains("Open in New Tab") && !menu.contains("Other Pane"));
        let _ = app.update(Message::MainMenu);
        let menu = format!("{:?}", app.menu.as_ref().unwrap().items());
        assert!(menu.contains("Search Everywhere") && !menu.contains("Settings"));
    }

    #[test]
    fn what_is_there_decides_what_becomes_of_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let here = at(folder.path().to_str().unwrap());
        std::fs::create_dir(folder.path().join("sub")).unwrap();
        std::fs::write(folder.path().join("a b"), "").unwrap();
        let uri = |name: &str| here.join(name).uri();
        let new = |name: &str| settle(Wanted::New(here.join(name)));
        assert_eq!(new("c"), Ok(Settled::Done(vec![uri("c")])));
        assert_eq!(new("sub"), Ok(Settled::Into(here.join("sub"))));
        let taken = |name: &str, end| Ok(Settled::Taken(here.join(name), uri(name), end));
        assert_eq!(new("a b"), taken("a b", None));
        for (name, target) in [("link", "a b"), ("broken", "../gone")] {
            std::os::unix::fs::symlink(target, folder.path().join(name)).unwrap();
        }
        let real = std::fs::canonicalize(folder.path().join("a b")).unwrap();
        assert_eq!(new("link"), taken("link", Some(real.display().to_string())));
        assert_eq!(new("broken"), taken("broken", Some("../gone".to_owned())));
        let names = ["a b", "x", "x", "../y"].map(|name| name.as_bytes().to_vec());
        let all = settle(Wanted::AllNew(here.clone(), names.to_vec()));
        let free = ["a b (copy)", "x", "x (copy)", "y"].map(uri);
        assert_eq!(all, Ok(Settled::Done(free.to_vec())));
        let as_root = Location::from_uri("admin:///etc/passwd").unwrap();
        assert!(settle(Wanted::These(vec![as_root])).is_err());
        let trash = Location::from_uri("trash:///").unwrap();
        assert!(settle(Wanted::New(trash.join("a"))).is_err());
    }

    #[test]
    fn it_begins_where_the_program_says_if_that_is_there() {
        let folder = tempfile::tempdir().unwrap();
        let here = at(folder.path().to_str().unwrap());
        std::fs::write(folder.path().join("a"), "").unwrap();
        let start = |uri: String| {
            let start = Some(uri);
            Choosing::new(Ask {
                start,
                ..Ask::default()
            })
            .start()
        };
        assert_eq!(start(here.uri()), (Some(here.clone()), Vec::new()));
        let file = here.join("a");
        assert_eq!(start(file.uri()), (Some(here.clone()), vec![file]));
        let gone = here.join("gone").join("too");
        assert_eq!(start(gone.uri()), (Some(here), Vec::new()));
        assert_eq!(start("admin:///etc".into()), (None, Vec::new()));
    }

    #[test]
    fn what_a_program_says_is_kept_short_and_apart_from_our_own() {
        let button = |label: &str| {
            let accept = Some(label.to_owned());
            let ask = Ask {
                accept,
                ..Ask::default()
            };
            Choosing::new(ask).button()
        };
        assert_eq!(button("_Upload"), "Upload");
        assert_eq!(button(" _cancel "), "Open");
        assert_eq!(
            button(&"a".repeat(1000)).chars().count(),
            LONGEST_BUTTON + 1
        );
        let names = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(|it| it.as_bytes().to_vec()).collect();
            listed(&names)
        };
        assert_eq!(names(&["a", "../.bashrc"]), "a, .bashrc");
        assert_eq!(names(&["a"; 7]), "a, a, a, a, a and 2 more");
    }

    #[test]
    fn labels_lose_the_marks_of_their_keys() {
        for (label, shown) in [("_Open", "Open"), ("Save _As", "Save As"), ("a__b_", "a_b")] {
            assert_eq!(without_mnemonic(label), shown);
        }
    }
}
