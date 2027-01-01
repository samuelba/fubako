//! The path bar: the folders on the way here as buttons, or their path as text to edit, completed
//! while it is typed.

use fubako_core::complete::Typed;
use fubako_core::entry::plain;
use fubako_core::places::Place;
use fubako_core::{Entry, Error, Location, list};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, radius, space, widget};
use gio::prelude::CancellableExt as _;
use iced::widget::{Column, Id, Row, button, container, mouse_area, row, text, text_input};
use iced::{Alignment, Background, Border, Element, Length, Task, mouse, widget::operation};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{drops, sidebar, style};
use crate::work;

pub const HEIGHT: f32 = 34.0;
/// The most completions offered at once.
const MOST: usize = 10;

pub fn input() -> Id {
    Id::new("path")
}

#[derive(Debug, Clone)]
pub enum Event {
    Edited(String),
    /// The names in a folder, to complete with.
    Listed(Location, Result<Vec<Entry>, Error>),
    /// Takes the completion with this number, or the one marked.
    Accept(Option<usize>),
    /// Marks the next or the previous completion.
    Mark(isize),
    /// Selects the whole text.
    SelectAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub name: String,
    pub folder: bool,
    /// The whole text once it is taken.
    pub text: String,
    /// Where it leads. The text may not say, as names need not be text.
    location: Location,
}

/// The path as it is being typed.
#[derive(Debug)]
pub struct Editing {
    /// The text in the field, which ends with a completion not typed yet.
    pub shown: String,
    /// Where that leads, when it was not typed.
    pub target: Option<Location>,
    /// The number of the search for where the text leads, until it is changed.
    pub pending: Option<u64>,
    /// What was typed of it.
    typed: String,
    /// Relative paths start here.
    current: Location,
    /// Files are offered too, not only folders.
    files: bool,
    names: Option<(Location, Vec<Entry>)>,
    asked: Option<(Location, gio::Cancellable)>,
    completions: Vec<Completion>,
    marked: Option<usize>,
    /// The text just grew, so it may be completed in place.
    grew: bool,
    /// Why the text led nowhere.
    pub error: Option<String>,
}

impl Drop for Editing {
    fn drop(&mut self) {
        if let Some((_, cancellable)) = &self.asked {
            cancellable.cancel();
        }
    }
}

impl Editing {
    /// Starts with `text`, selected whole if it is to be replaced by typing.
    pub fn start(
        text: String,
        select: bool,
        current: Location,
        files: bool,
    ) -> (Self, Task<Event>) {
        let mut editing = Self {
            shown: text.clone(),
            // A path that is only shown is the current folder's.
            target: select.then(|| current.clone()),
            pending: None,
            typed: text,
            current,
            files,
            names: None,
            asked: None,
            completions: Vec::new(),
            marked: None,
            grew: false,
            error: None,
        };
        let cursor = if select {
            operation::select_all(input())
        } else {
            operation::move_cursor_to_end(input())
        };
        // A path that is only shown needs no completions yet.
        let listing = if select {
            Task::none()
        } else {
            editing.complete()
        };
        let focus = operation::focus(input()).chain(cursor);
        (editing, Task::batch([focus, listing]))
    }

    pub fn update(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::Edited(text) => {
                self.error = None;
                self.target = None;
                self.pending = None;
                self.grew = text.len() > self.typed.len() && text.starts_with(&self.typed);
                self.shown.clone_from(&text);
                self.typed = text;
                self.complete()
            }
            Event::Listed(folder, names) => {
                if self
                    .asked
                    .as_ref()
                    .is_some_and(|(asked, _)| *asked == folder)
                {
                    self.asked = None;
                }
                // A folder that cannot be listed has nothing to offer; Enter says why.
                self.names = Some((folder, names.unwrap_or_default()));
                self.offer()
            }
            Event::Accept(number) => {
                let number = number.or(self.marked).unwrap_or(0);
                let Some(completion) = self.completions.get(number) else {
                    return Task::none();
                };
                let text = completion.text.clone();
                self.target = Some(completion.location.clone());
                self.pending = None;
                self.grew = false;
                self.shown.clone_from(&text);
                self.typed = text;
                let cursor =
                    operation::focus(input()).chain(operation::move_cursor_to_end(input()));
                Task::batch([self.complete(), cursor])
            }
            Event::Mark(by) => {
                let count = self.completions.len();
                if count == 0 {
                    return Task::none();
                }
                let next = match self.marked {
                    Some(marked) => (marked + count).saturating_add_signed(by) % count,
                    None if by < 0 => count - 1,
                    None => 0,
                };
                self.marked = Some(next);
                self.pending = None;
                self.shown.clone_from(&self.completions[next].text);
                self.target = Some(self.completions[next].location.clone());
                operation::move_cursor_to_end(input())
            }
            Event::SelectAll => operation::focus(input()).chain(operation::select_all(input())),
        }
    }

    pub fn completions(&self) -> &[Completion] {
        &self.completions
    }

    pub fn marked(&self) -> Option<usize> {
        self.marked
    }

    /// Looks up what the text could become.
    fn complete(&mut self) -> Task<Event> {
        self.marked = None;
        let Some(typed) = Typed::read(&self.typed, &self.current) else {
            self.completions.clear();
            return Task::none();
        };
        let known = self.names.as_ref().map(|(folder, _)| folder);
        if known == Some(&typed.folder) {
            return self.offer();
        }
        self.completions.clear();
        if self.asked.as_ref().map(|(folder, _)| folder) == Some(&typed.folder) {
            return Task::none();
        }
        if let Some((_, cancellable)) = self.asked.take() {
            cancellable.cancel();
        }
        let cancellable = gio::Cancellable::new();
        self.asked = Some((typed.folder.clone(), cancellable.clone()));
        let folder = typed.folder.clone();
        let listing = work::run(move || list::list(&folder, &cancellable));
        Task::perform(listing, move |names| {
            let names = names.unwrap_or(Err(Error::Cancelled));
            Event::Listed(typed.folder.clone(), names)
        })
    }

    /// Offers the names that fit, and puts the first behind what was typed, selected so that
    /// typing on replaces it.
    fn offer(&mut self) -> Task<Event> {
        let typed = Typed::read(&self.typed, &self.current);
        let (Some(typed), Some((folder, names))) = (typed, &self.names) else {
            return Task::none();
        };
        if *folder != typed.folder {
            return Task::none();
        }
        self.completions = typed
            .candidates(names, self.files)
            .into_iter()
            .take(MOST)
            .map(|entry| Completion {
                name: entry.name.clone(),
                folder: entry.is_folder(),
                text: typed.completed(entry),
                location: entry.destination().clone(),
            })
            .collect();
        let first = self.completions.first();
        let first = first.filter(|first| {
            self.grew && !typed.partial.is_empty() && first.text.starts_with(&self.typed)
        });
        let Some(first) = first else {
            return Task::none();
        };
        self.shown.clone_from(&first.text);
        self.target = Some(first.location.clone());
        let length = |text: &str| text.graphemes(true).count();
        operation::select_range(input(), length(&self.typed), length(&self.shown))
    }
}

/// A folder on the way to the current one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub location: Location,
    pub label: String,
    pub icon: Option<Icon>,
    /// The folder shown.
    pub current: bool,
}

/// The way to `trail` with `current` on it. It starts at home for what is in there.
pub fn crumbs(
    trail: &Location,
    current: &Location,
    home: &Location,
    trash_empty: bool,
) -> Vec<Crumb> {
    let ancestry = trail.ancestry();
    let from_home = trail.is_within(home) && current.is_within(home);
    ancestry
        .into_iter()
        .filter(|location| !from_home || location.is_within(home))
        .enumerate()
        .map(|(index, location)| {
            let place = if location == *home {
                Some((Icon::Home, "Home"))
            } else {
                match Place::of(&location) {
                    Some(Place::Trash) => Some((sidebar::trash_icon(trash_empty), "Trash")),
                    Some(Place::Favorites) => Some((Icon::Star, "Favorites")),
                    Some(Place::Recent) => Some((Icon::Recent, "Recent")),
                    Some(Place::Computer) => Some((Icon::Computer, "")),
                    _ if index == 0 && location.scheme() == "admin" => Some((Icon::Shield, "Root")),
                    _ if index == 0 => Some((Icon::Server, "")),
                    _ => None,
                }
            };
            let named = place.map(|(_, name)| name).filter(|name| !name.is_empty());
            let label = match (named, &location) {
                (Some(name), _) => name.to_owned(),
                (None, Location::Local(path)) if path.parent().is_none() => String::new(),
                (None, _) => location.label(),
            };
            Crumb {
                current: location == *current,
                icon: place.map(|(icon, _)| icon),
                label,
                location,
            }
        })
        .collect()
}

/// How many of `crumbs` to leave out at the start so that the rest fits into `width`. The
/// current folder always stays.
pub fn left_out(crumbs: &[Crumb], width: f32) -> usize {
    #[allow(clippy::cast_precision_loss)] // names are short
    let wide = |crumb: &Crumb| {
        let letters = crumb.label.chars().count().min(MOST_LETTERS) as f32;
        let icon = if crumb.icon.is_some() { 20.0 } else { 0.0 };
        letters * 7.6 + icon + 2.0 * space::S + 14.0
    };
    let mut left = width;
    let mut first = crumbs.len();
    for (index, crumb) in crumbs.iter().enumerate().rev() {
        left -= wide(crumb);
        if left < 40.0 {
            break;
        }
        first = index;
    }
    let current = crumbs.iter().position(|crumb| crumb.current);
    first.min(current.unwrap_or(crumbs.len().saturating_sub(1)))
}

/// The letters of a folder's name the bar shows.
const MOST_LETTERS: usize = 32;

fn shortened(label: &str) -> String {
    if label.chars().count() <= MOST_LETTERS {
        return label.to_owned();
    }
    let start: String = label.chars().take(MOST_LETTERS - 1).collect();
    format!("{}…", start.trim_end())
}

/// Files being dragged over the window.
pub struct Dropping<Message> {
    pub dragging: bool,
    /// The folder they would go to, by its place on the way.
    pub target: Option<usize>,
    pub on_over: fn(usize, Option<Location>) -> Message,
}

/// What the buttons do.
pub struct Does<Message> {
    pub go: fn(Location) -> Message,
    pub open_tab: fn(Location) -> Message,
    pub menu: fn(Location) -> Message,
    pub edit: Message,
}

/// The bar with buttons, `width` wide. A click beside them edits the path.
pub fn buttons<'a, Message: Clone + 'a>(
    crumbs: Vec<Crumb>,
    width: f32,
    palette: Palette,
    drop: &Dropping<Message>,
    does: Does<Message>,
) -> Element<'a, Message> {
    let skipped = left_out(&crumbs, width);
    let crumb = |label, index, location: Location, current: bool| {
        let fill = if drop.target == Some(index) {
            Some(palette.accent.scale_alpha(0.3))
        } else {
            current.then_some(palette.surface[2])
        };
        let button = button(label)
            .padding([4.0, space::S])
            .style(widget::ghost(palette, fill))
            .on_press((does.go)(location.clone()));
        let button = mouse_area(button)
            .on_middle_press((does.open_tab)(location.clone()))
            .on_right_press((does.menu)(location.clone()));
        let on_over = drop.on_over;
        drops::zone(button, drop.dragging, move |over| {
            on_over(index, over.then(|| location.clone()))
        })
    };
    let mut bar = Row::new().align_y(Alignment::Center).spacing(1);
    if skipped > 0 {
        let hidden = crumbs[skipped - 1].location.clone();
        let label = Row::new().push(text("…").size(13));
        bar = bar.push(crumb(label, skipped - 1, hidden, false));
        bar = bar.push(style::icon(Icon::Right, 12.0, palette.muted));
    }
    for (index, step) in crumbs.into_iter().enumerate().skip(skipped) {
        if index > skipped {
            bar = bar.push(style::icon(Icon::Right, 12.0, palette.muted));
        }
        let color = if step.current {
            palette.text
        } else {
            palette.muted
        };
        let mut label = Row::new().align_y(Alignment::Center).spacing(6);
        if let Some(icon) = step.icon {
            label = label.push(style::icon(icon, 14.0, color));
        }
        if !step.label.is_empty() {
            let color = widget::distinct(color, &step.label);
            let name = text(shortened(&step.label)).size(13).color(color);
            label = label.push(name.wrapping(text::Wrapping::None));
        }
        bar = bar.push(crumb(label, index, step.location, step.current));
    }
    let field = container(bar)
        .padding([0.0, 4.0])
        .height(HEIGHT)
        .width(Length::Fill)
        .align_y(Alignment::Center)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(palette.surface[0])),
            border: Border {
                color: palette.border,
                width: 1.0,
                radius: radius::CONTROL.into(),
            },
            ..container::Style::default()
        });
    mouse_area(field)
        .on_press(does.edit)
        .interaction(mouse::Interaction::Text)
        .into()
}

/// The bar as a text field.
pub fn field<'a, Message: Clone + 'a>(
    editing: &Editing,
    palette: Palette,
    on_event: impl Fn(Event) -> Message + 'a,
    on_submit: Message,
) -> Element<'a, Message> {
    text_input("Path or address", &editing.shown)
        .id(input())
        .on_input(move |text| on_event(Event::Edited(text)))
        .on_submit(on_submit)
        .size(13)
        .padding([8.5, 12.0])
        .style(style::input(palette, editing.error.is_some()))
        .into()
}

/// The completions below the bar, or why the path led nowhere.
pub fn offers<'a, Message: Clone + 'a>(
    editing: &Editing,
    palette: Palette,
    on_event: impl Fn(Event) -> Message,
) -> Option<Element<'a, Message>> {
    let content: Element<'a, Message> = if let Some(error) = &editing.error {
        let words = text(error.clone()).size(13);
        row![style::icon(Icon::Warning, 14.0, palette.danger), words]
            .spacing(space::S)
            .padding([6.0, space::S])
            .align_y(Alignment::Center)
            .into()
    } else {
        // The only completion is already in the field.
        let done = |only: &Completion| {
            editing.shown.trim_end_matches('/') == only.text.trim_end_matches('/')
        };
        if matches!(editing.completions(), [only] if done(only)) || editing.completions().is_empty()
        {
            return None;
        }
        let offers = editing
            .completions()
            .iter()
            .enumerate()
            .map(|(index, offer)| {
                let icon = if offer.folder {
                    Icon::Folder
                } else {
                    Icon::File
                };
                let label = row![
                    style::icon(icon, 14.0, palette.muted),
                    text(plain(&offer.name).into_owned())
                        .size(13)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(space::S)
                .align_y(Alignment::Center);
                let marked = editing.marked() == Some(index);
                button(label)
                    .width(Length::Fill)
                    .padding([6.0, space::S])
                    .style(widget::ghost(palette, marked.then_some(palette.surface[2])))
                    .on_press(on_event(Event::Accept(Some(index))))
                    .into()
            });
        Column::with_children(offers).into()
    };
    let card = container(content)
        .padding(4.0)
        .width(Length::Fill)
        .clip(true)
        .style(widget::floating(palette));
    Some(card.into())
}

#[cfg(test)]
mod tests {
    use super::super::folder::tests::entry;
    use super::*;

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    fn typing(text: &str, names: &[&str]) -> Editing {
        typing_with(text, names, false)
    }

    fn typing_with(text: &str, names: &[&str], files: bool) -> Editing {
        let (mut editing, _) = Editing::start("/x/".to_owned(), false, at("/now"), files);
        let folder = at("/x");
        let names = names.iter().map(|name| entry(&folder, name)).collect();
        let _ = editing.update(Event::Listed(folder, Ok(names)));
        let _ = editing.update(Event::Edited(text.to_owned()));
        editing
    }

    #[tokio::test]
    async fn typing_completes_in_place() {
        let mut editing = typing("/x/do", &["docs/", "downloads/", "a"]);
        assert_eq!(editing.shown, "/x/docs/");
        assert_eq!(editing.completions().len(), 2);
        let _ = editing.update(Event::Edited("/x/dow".to_owned()));
        assert_eq!(editing.shown, "/x/downloads/");
        let _ = editing.update(Event::Edited("/x/do".to_owned()));
        assert_eq!(editing.shown, "/x/do", "deleting must not bring it back");
    }

    #[tokio::test]
    async fn files_are_completed_only_if_asked_for() {
        let names = ["notes.txt", "docs/"];
        for (text, files, shown, offered) in [
            ("/x/n", false, "/x/n", 0),
            ("/x/n", true, "/x/notes.txt", 1),
            ("/x/", false, "/x/", 1),
            ("/x/", true, "/x/", 2),
        ] {
            let editing = typing_with(text, &names, files);
            assert_eq!(editing.shown, shown, "{text} {files}");
            assert_eq!(editing.completions().len(), offered, "{text} {files}");
        }
    }

    #[tokio::test]
    async fn a_name_typed_in_another_case_is_not_changed() {
        let editing = typing("/x/DO", &["docs/"]);
        assert_eq!(editing.shown, "/x/DO");
        assert_eq!(editing.completions()[0].text, "/x/docs/");
    }

    #[tokio::test]
    async fn accepting_goes_on_into_the_folder() {
        let mut editing = typing("/x/d", &["docs/", "downloads/"]);
        let _ = editing.update(Event::Mark(1));
        let _ = editing.update(Event::Mark(1));
        assert_eq!(editing.shown, "/x/downloads/");
        let _ = editing.update(Event::Mark(1));
        assert_eq!(editing.marked(), Some(0), "it goes round");
        let _ = editing.update(Event::Mark(-1));
        let _ = editing.update(Event::Accept(None));
        assert_eq!(editing.shown, "/x/downloads/");
        let asked = editing.asked.as_ref().map(|(folder, _)| folder.clone());
        assert_eq!(asked, Some(at("/x/downloads")));
        assert!(editing.completions().is_empty());
    }

    #[tokio::test]
    async fn a_completed_name_leads_to_its_file_whatever_the_text_says() {
        use std::os::unix::ffi::OsStrExt as _;
        let folder = at("/x");
        let odd = folder.join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        let mut named = entry(&folder, "caf\u{fffd}/");
        named.location = odd.clone();
        let (mut editing, _) = Editing::start("/x/".to_owned(), false, at("/now"), false);
        let _ = editing.update(Event::Listed(folder, Ok(vec![named])));
        assert_eq!(editing.target, None);
        let _ = editing.update(Event::Edited("/x/c".to_owned()));
        assert_eq!(editing.target, Some(odd));
        let _ = editing.update(Event::Edited("/x/ca".to_owned()));
        let _ = editing.update(Event::Edited("/x/c".to_owned()));
        assert_eq!(editing.target, None, "the text was changed since");
    }

    #[tokio::test]
    async fn names_of_a_folder_no_longer_typed_are_not_offered() {
        let mut editing = typing("/y/d", &[]);
        let late = vec![entry(&at("/x"), "docs/")];
        let _ = editing.update(Event::Listed(at("/x"), Ok(late)));
        assert!(editing.completions().is_empty());
        assert_eq!(editing.shown, "/y/d");
    }

    fn labels(trail: &str, current: &str) -> Vec<(String, bool)> {
        crumbs(&at(trail), &at(current), &at("/home/me"), false)
            .into_iter()
            .map(|crumb| (crumb.label, crumb.current))
            .collect()
    }

    #[test]
    fn the_way_starts_at_home_or_the_root() {
        let named = |list: &[(&str, bool)]| -> Vec<(String, bool)> {
            list.iter()
                .map(|(name, on)| ((*name).to_owned(), *on))
                .collect()
        };
        assert_eq!(
            labels("/home/me/a/b", "/home/me/a"),
            named(&[("Home", false), ("a", true), ("b", false)])
        );
        assert_eq!(labels("/etc", "/etc"), named(&[("", false), ("etc", true)]));
        assert_eq!(
            labels("/home/me/a", "/home"),
            named(&[("", false), ("home", true), ("Home", false), ("a", false)])
        );
    }

    #[test]
    fn a_long_way_loses_its_start_but_never_the_current_folder() {
        let deep = "/one/two/three/four/five/six/seven/eight";
        let all = crumbs(&at(deep), &at(deep), &at("/home/me"), false);
        assert_eq!(left_out(&all, 2000.0), 0);
        let some = left_out(&all, 300.0);
        assert!(some > 2 && some < 8, "{some}");
        assert_eq!(left_out(&all, 1.0), 8);
        let up = crumbs(&at(deep), &at("/one"), &at("/home/me"), false);
        assert_eq!(left_out(&up, 200.0), 1);
    }
}
