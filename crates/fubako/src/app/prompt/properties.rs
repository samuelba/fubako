//! Shows what there is to know about files, and changes who may do what with them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use fubako_core::details::{self, Amount, Details};
use fubako_core::entry::{describe, plain};
use fubako_core::{Entry, Error, Location, apps, list};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use futures::channel::mpsc;
use gio::prelude::CancellableExt as _;
use iced::widget::{Column, button, checkbox, column, container, row, text};
use iced::{Alignment, Element, Length, Task};

use super::Event;
use crate::app::programs::{self, Program};
use crate::app::{App, Message, format, style};
use crate::work;

const LABEL: f32 = 104.0;
/// The least time between two reports of how much there is.
const PAUSE: Duration = Duration::from_millis(120);

#[derive(Debug)]
pub struct Properties {
    files: Vec<Location>,
    /// The file, if there is only one.
    entry: Option<Box<Entry>>,
    details: Option<Details>,
    amount: Amount,
    /// All is counted.
    counted: bool,
    /// The program that opens files of this kind.
    usual: Option<Program>,
    /// It is known, even if there is none.
    usual_known: bool,
    sum: Sum,
    error: Option<String>,
    cancellable: gio::Cancellable,
    /// The pixels to a unit of the window.
    scale: f32,
}

/// The checksum, which is only worked out when it is asked for.
#[derive(Debug, Default)]
enum Sum {
    #[default]
    Unasked,
    /// After this many bytes.
    Counting(u64),
    Known(String),
    Copied(String),
}

impl Drop for Properties {
    fn drop(&mut self) {
        self.cancellable.cancel();
    }
}

impl Properties {
    pub fn new(files: Vec<Location>, scale: f32) -> Self {
        Self {
            files,
            entry: None,
            details: None,
            amount: Amount::default(),
            counted: false,
            usual: None,
            usual_known: false,
            sum: Sum::default(),
            error: None,
            cancellable: gio::Cancellable::new(),
            scale,
        }
    }

    /// Looks everything up.
    pub fn look(&self) -> Task<Event> {
        let (sender, receiver) = mpsc::unbounded();
        let (files, cancellable) = (self.files.clone(), self.cancellable.clone());
        let measured = work::run(move || {
            let mut told = Instant::now();
            let amount = details::measure(&files, &cancellable, |amount| {
                if told.elapsed() >= PAUSE {
                    told = Instant::now();
                    let _ = sender.unbounded_send(Event::Measured(amount, false));
                }
            });
            if let Ok(amount) = amount {
                let _ = sender.unbounded_send(Event::Measured(amount, true));
            }
        });
        let measured = Task::future(measured).discard();
        let mut tasks = vec![Task::stream(receiver), measured];
        if let [only] = self.files.as_slice() {
            let (file, cancellable) = (only.clone(), self.cancellable.clone());
            let entry = work::run(move || list::entry(&file, &cancellable));
            tasks.push(Task::perform(entry, |entry| {
                let entry = entry.unwrap_or(Err(Error::Cancelled));
                Event::Entry(entry.map(Box::new))
            }));
            tasks.push(look_closer(only.clone()));
        }
        Task::batch(tasks)
    }

    /// The checksum, which is shown as copied from now on.
    pub fn copy_sum(&mut self) -> Option<String> {
        let (Sum::Known(sum) | Sum::Copied(sum)) = &self.sum else {
            return None;
        };
        let sum = sum.clone();
        self.sum = Sum::Copied(sum.clone());
        Some(sum)
    }

    pub fn update(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::Entry(Ok(entry)) => {
                self.entry = Some(entry);
                return self.find_usual();
            }
            Event::Usual(usual) => {
                self.usual = usual;
                self.usual_known = true;
            }
            Event::Sum => return self.add_up(),
            Event::Summed(bytes) => {
                if let Sum::Counting(before) = &mut self.sum {
                    *before = bytes;
                }
            }
            Event::SumDone(Ok(sum)) => self.sum = Sum::Known(sum),
            Event::SumDone(Err(error)) => {
                self.sum = Sum::Unasked;
                self.error = Some(error.to_string());
            }
            Event::Details(Ok(details)) => {
                let before = self.details.as_ref().map(|details| details.identity);
                if before.is_some_and(|before| before != details.identity) {
                    // What is shown is of a file that is gone; the new one was never looked at.
                    self.error = Some(details::replaced().to_string());
                    if let Some(details) = &mut self.details {
                        details.may_change = false;
                    }
                    return Task::none();
                }
                self.details = Some(details);
            }
            Event::Entry(Err(error)) | Event::Details(Err(error)) => {
                self.error = Some(error.to_string());
            }
            Event::Measured(amount, counted) => {
                self.amount = amount;
                self.counted = counted;
            }
            Event::Mode(bits, set) => return self.change_mode(bits, set),
            _ => {}
        }
        Task::none()
    }

    /// The kind of the file and the file, if it is one that programs open.
    pub fn of_kind(&self) -> Option<(Arc<str>, Vec<Location>)> {
        let entry = self.entry.as_ref().filter(|entry| !entry.is_folder())?;
        let broken = entry.link.as_ref().is_some_and(|link| link.broken);
        (!broken && entry.trashed.is_none())
            .then(|| (entry.content_type.clone(), self.files.clone()))
    }

    fn find_usual(&self) -> Task<Event> {
        let (Some((kind, _)), scale) = (self.of_kind(), self.scale) else {
            return Task::none();
        };
        let usual = work::run(move || {
            let mut apps = apps::for_types(&[&kind]);
            apps.truncate(1);
            programs::dress(apps, scale).pop()
        });
        Task::perform(usual, |usual| Event::Usual(usual.flatten()))
    }

    fn add_up(&mut self) -> Task<Event> {
        let ([file], Sum::Unasked) = (self.files.as_slice(), &self.sum) else {
            return Task::none();
        };
        self.sum = Sum::Counting(0);
        self.error = None;
        let (file, cancellable) = (file.clone(), self.cancellable.clone());
        let (sender, receiver) = mpsc::unbounded();
        let done = work::run(move || {
            let mut told = Instant::now();
            details::checksum(&file, &cancellable, |bytes| {
                if told.elapsed() >= PAUSE {
                    told = Instant::now();
                    let _ = sender.unbounded_send(Event::Summed(bytes));
                }
            })
        });
        let done = Task::perform(done, |sum| {
            Event::SumDone(sum.unwrap_or(Err(Error::Cancelled)))
        });
        Task::batch([Task::stream(receiver), done])
    }

    fn change_mode(&mut self, bits: u32, set: bool) -> Task<Event> {
        let ([file], Some(details)) = (self.files.as_slice(), &mut self.details) else {
            return Task::none();
        };
        self.error = None;
        // At once, and as it really is once that is known.
        details.mode = details
            .mode
            .map(|mode| if set { mode | bits } else { mode & !bits });
        let (file, again, identity) = (file.clone(), file.clone(), details.identity);
        let mode = if set { bits } else { 0 };
        let changed = work::run(move || details::change_mode(&file, identity, mode, bits));
        Task::perform(changed, |changed| changed.unwrap_or(Err(Error::Cancelled))).then(
            move |changed| match changed {
                Ok(()) => look_closer(again.clone()),
                Err(error) => {
                    look_closer(again.clone()).chain(Task::done(Event::Details(Err(error))))
                }
            },
        )
    }

    pub fn view<'a>(
        &'a self,
        app: &'a App,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Element<'a, Message> {
        let palette = app.palette;
        let mut heading = row![].spacing(space::M).align_y(Alignment::Center);
        if let Some(entry) = &self.entry {
            heading = heading.push(app.picture_view(entry, 48.0));
        }
        let title = match self.files.as_slice() {
            [only] => only.label(),
            files => format::count(files.len(), "item"),
        };
        let color = widget::distinct(palette.text, &title);
        heading = heading.push(text(title).size(16).color(color).width(Length::Fill));

        let facts = self.facts().into_iter().map(|(label, value)| {
            let value = plain(&value).into_owned();
            let color = widget::distinct(palette.text, &value);
            fact(label, text(value).size(13).color(color), palette)
        });
        let facts = facts
            .chain(self.program(palette, send))
            .chain(self.checksum(palette, send));
        let mut content =
            column![heading, Column::with_children(facts).spacing(space::S)].spacing(space::L);
        if let Some(permissions) = self.permissions(palette, send) {
            content = content.push(permissions);
        }
        if let Some(error) = &self.error {
            let color = widget::distinct(palette.danger, error);
            content = content.push(text(format!("{error}.")).size(13).color(color));
        }
        let close = widget::secondary_button("Close", palette, Message::Dismissed);
        content
            .push(container(close).width(Length::Fill).align_x(Alignment::End))
            .into()
    }

    /// What files of this kind are opened in, with a way to change it.
    fn program<'a>(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Option<Element<'a, Message>> {
        self.of_kind().filter(|_| self.usual_known)?;
        let (picture, name) = match &self.usual {
            Some(usual) => (Some(usual.picture(18.0, palette)), usual.name.clone()),
            None => (None, "No program yet".to_owned()),
        };
        let color = widget::distinct(palette.text, &name);
        let name = text(name).size(13).color(color).width(Length::Fill);
        let change = small_button("Change…", palette, send(Event::ChangeUsual));
        let content = row![picture, name, change]
            .spacing(space::S)
            .align_y(Alignment::Center);
        Some(fact("Opens with", content, palette))
    }

    fn checksum<'a>(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Option<Element<'a, Message>> {
        let entry = self.entry.as_ref().filter(|entry| !entry.is_folder())?;
        let content: Element<'a, Message> = match &self.sum {
            Sum::Unasked => small_button("Calculate", palette, send(Event::Sum)),
            Sum::Counting(bytes) => {
                #[allow(clippy::cast_precision_loss)] // as good as it shows
                let share = 100.0 * *bytes as f64 / entry.size.unwrap_or(0).max(1) as f64;
                let words = format!("Calculating… {:.0} %", share.min(100.0));
                let color = widget::distinct(palette.text, &words);
                text(words).size(13).color(color).into()
            }
            Sum::Known(sum) | Sum::Copied(sum) => {
                let color = widget::distinct(palette.text, sum);
                let digits = text(sum.clone())
                    .size(12)
                    .font(iced::Font::MONOSPACE)
                    .color(color)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::Glyph);
                let (icon, label) = if matches!(self.sum, Sum::Copied(_)) {
                    (Icon::Done, "Copied")
                } else {
                    (Icon::Copy, "Copy")
                };
                let copy = send(Event::CopySum);
                row![
                    digits,
                    widget::small_icon_button(icon, label, palette, Some(copy))
                ]
                .spacing(space::S)
                .align_y(Alignment::Center)
                .into()
            }
        };
        Some(fact("SHA-256", content, palette))
    }

    fn facts(&self) -> Vec<(&'static str, String)> {
        let mut facts = Vec::new();
        let mut fact = |label, value: Option<String>| {
            facts.extend(value.map(|value| (label, value)));
        };
        let entry = self.entry.as_deref();
        fact("Kind", entry.map(|entry| describe(&entry.content_type)));
        let link = entry.and_then(|entry| entry.link.as_ref());
        fact(
            "Leads to",
            link.map(|link| {
                let broken = if link.broken { " (not there)" } else { "" };
                format!("{}{broken}", link.target.display())
            }),
        );
        fact("Size", Some(self.size()));
        let trashed = entry.and_then(|entry| entry.trashed.as_ref());
        fact("Was at", trashed.map(|it| it.from.display().to_string()));
        let parent = self.files.first().and_then(Location::parent);
        fact("In", parent.map(|parent| parent.display()));
        fact(
            "Modified",
            entry.and_then(|entry| entry.modified).map(format::date),
        );
        let details = self.details.as_ref();
        fact(
            "Accessed",
            details.and_then(|it| it.accessed).map(format::date),
        );
        fact(
            "Created",
            details.and_then(|it| it.created).map(format::date),
        );
        facts
    }

    fn size(&self) -> String {
        format::amount(self.amount, self.files.len() == 1, self.counted)
    }

    /// Who may do what, for one file that is not a link.
    fn permissions<'a>(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Option<Element<'a, Message>> {
        let (entry, details) = (self.entry.as_ref()?, self.details.as_ref()?);
        let mode = details.mode.filter(|_| entry.link.is_none())?;
        let named = |who: &str, name: &Option<String>| match name {
            Some(name) => format!("{who} ({name})"),
            None => who.to_owned(),
        };
        let rows = [
            (named("Owner", &details.owner), 6),
            (named("Group", &details.group), 3),
            ("Others".to_owned(), 0),
        ];
        let enter = if entry.is_folder() { "Enter" } else { "Run" };
        let may_change = details.may_change;
        let rows = rows.into_iter().map(|(who, shift)| {
            let rights = [("Read", 0o4), ("Write", 0o2), (enter, 0o1)];
            let rights = rights.map(|(label, bit)| {
                let bit = bit << shift;
                let toggle = move |set| send(Event::Mode(bit, set));
                checkbox(mode & bit != 0)
                    .label(label)
                    .on_toggle_maybe(may_change.then_some(toggle))
                    .size(16)
                    .text_size(13)
                    .width(74)
                    .style(style::check(palette))
                    .into()
            });
            let color = widget::distinct(palette.muted, &who);
            let who = text(who)
                .size(13)
                .color(color)
                .wrapping(text::Wrapping::None);
            row![container(who).width(Length::Fill).clip(true)]
                .extend(rights)
                .spacing(space::S)
                .align_y(Alignment::Center)
                .into()
        });
        let words = format!("Permissions ({})", format::octal(mode));
        let color = widget::distinct(palette.text, &words);
        let title = row![
            style::icon(Icon::Lock, 14.0, palette.muted),
            text(words).size(13).color(color),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        let list = Column::with_children(rows).spacing(space::S);
        Some(column![title, list].spacing(space::S).into())
    }
}

fn fact<'a>(
    label: &'a str,
    value: impl Into<Element<'a, Message>>,
    palette: Palette,
) -> Element<'a, Message> {
    row![
        text(label).size(13).color(palette.muted).width(LABEL),
        container(value).width(Length::Fill),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center)
    .into()
}

fn small_button(label: &str, palette: Palette, on_press: Message) -> Element<'_, Message> {
    button(text(label).size(13).color(palette.text))
        .padding([2.0, space::S])
        .style(widget::ghost(palette, Some(palette.surface[2])))
        .on_press(on_press)
        .into()
}

fn look_closer(file: Location) -> Task<Event> {
    let details = work::run(move || details::details(&file));
    Task::perform(details, |details| {
        Event::Details(details.unwrap_or(Err(Error::Cancelled)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_says_what_was_counted() {
        let mut properties = Properties::new(vec![Location::local("/srv")], 1.0);
        assert_eq!(properties.size(), "0 bytes so far…");
        let amount = Amount {
            files: 2,
            folders: 2,
            bytes: 1500,
            closed: 0,
        };
        let _ = properties.update(Event::Measured(amount, true));
        assert_eq!(properties.size(), "1.5 kB in 2 files and 1 folder");
        let closed = Amount {
            closed: 1,
            ..amount
        };
        let _ = properties.update(Event::Measured(closed, true));
        assert!(properties.size().ends_with("without what you may not read"));
    }

    #[test]
    fn permissions_of_a_file_that_was_replaced_cannot_be_changed() {
        let mut properties = Properties::new(vec![Location::local("/srv/a")], 1.0);
        let details = |number| Details {
            mode: Some(0o600),
            may_change: true,
            identity: Some(details::Known {
                number,
                ..details::Known::default()
            }),
            ..Details::default()
        };
        let _ = properties.update(Event::Details(Ok(details(7))));
        let _ = properties.update(Event::Details(Ok(details(7))));
        assert!(properties.error.is_none());
        let _ = properties.update(Event::Details(Ok(details(8))));
        assert!(properties.error.is_some());
        assert!(!properties.details.as_ref().unwrap().may_change);
    }
}
