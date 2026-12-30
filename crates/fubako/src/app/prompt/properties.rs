//! Shows what there is to know about files, and changes who may do what with them.

use std::time::{Duration, Instant};

use fubako_core::details::{self, Amount, Details};
use fubako_core::entry::{describe, plain};
use fubako_core::{Entry, Error, Location, list};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use futures::channel::mpsc;
use gio::prelude::CancellableExt as _;
use iced::widget::{Column, checkbox, column, container, row, svg, text};
use iced::{Alignment, Element, Length, Task};

use super::Event;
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
    error: Option<String>,
    cancellable: gio::Cancellable,
}

impl Drop for Properties {
    fn drop(&mut self) {
        self.cancellable.cancel();
    }
}

impl Properties {
    pub fn new(files: Vec<Location>) -> Self {
        Self {
            files,
            entry: None,
            details: None,
            amount: Amount::default(),
            counted: false,
            error: None,
            cancellable: gio::Cancellable::new(),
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

    pub fn update(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::Entry(Ok(entry)) => self.entry = Some(entry),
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
            let picture = app.art(entry).handle(48.0);
            heading = heading.push(svg(picture).width(48).height(48));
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
            row![
                text(label).size(13).color(palette.muted).width(LABEL),
                text(value).size(13).color(color).width(Length::Fill),
            ]
            .spacing(space::S)
            .into()
        });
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
        let Amount {
            files,
            folders,
            bytes,
            closed,
        } = self.amount;
        let size = format::size(bytes);
        let mut words = if self.files.len() == 1 && folders == 0 {
            size
        } else {
            // A single folder is not in itself.
            let inside = folders - u64::from(self.files.len() == 1 && folders > 0);
            let count =
                |count, noun| format::count(usize::try_from(count).unwrap_or(usize::MAX), noun);
            format!(
                "{size} in {} and {}",
                count(files, "file"),
                count(inside, "folder")
            )
        };
        if closed > 0 {
            words.push_str(", without what you may not read");
        }
        if !self.counted {
            words.push_str(" so far…");
        }
        words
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
        let words = format!("Permissions ({mode:03o})");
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
        let mut properties = Properties::new(vec![Location::local("/srv")]);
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
        let mut properties = Properties::new(vec![Location::local("/srv/a")]);
        let details = |number| Details {
            mode: Some(0o600),
            may_change: true,
            identity: Some((1, number)),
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
