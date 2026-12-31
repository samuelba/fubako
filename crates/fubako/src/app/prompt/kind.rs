//! Chooses which programs there are for a kind of file, and which of them opens it.

use std::sync::Arc;

use fubako_core::{Location, apps, entry, fold};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Column, column, container, scrollable, text, text_input};
use iced::{Element, Length, Task};

use super::Event;
use super::open_with::search_field;
use crate::app::dialogs::dialog;
use crate::app::programs::{Choice, Program};
use crate::app::{Message, style};
use crate::work;

const HEIGHT: f32 = 300.0;

/// What can be done with the program that is picked, or with all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Usual,
    Add,
    /// Back to what the system has.
    Reset,
}

#[derive(Debug)]
pub struct Programs {
    kind: Arc<str>,
    /// The files whose properties this came from.
    pub files: Vec<Location>,
    choice: Option<Choice>,
    search: String,
    /// The program picked, by its id.
    picked: Option<String>,
    error: Option<String>,
    scale: f32,
}

impl Programs {
    pub fn new(kind: Arc<str>, files: Vec<Location>, scale: f32) -> (Self, Task<Event>) {
        let programs = Self {
            kind,
            files,
            choice: None,
            search: String::new(),
            picked: None,
            error: None,
            scale,
        };
        let look = programs.look();
        (programs, look)
    }

    fn look(&self) -> Task<Event> {
        let (kind, scale) = (self.kind.clone(), self.scale);
        let choice = work::run(move || Choice::of(&kind, scale));
        Task::perform(choice, |choice| {
            Event::Choice(choice.unwrap_or_default(), None)
        })
    }

    pub fn update(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::Choice(choice, error) => {
                self.choice = Some(choice);
                self.error = error;
            }
            Event::Search(search) => {
                self.search = search;
                self.picked = None;
            }
            Event::PickProgram(id) => self.picked = Some(id),
            Event::Change(change) => return self.change(change),
            _ => {}
        }
        Task::none()
    }

    /// Those of `programs` that are looked for.
    fn found<'a>(&'a self, programs: &'a [Program]) -> impl Iterator<Item = &'a Program> {
        let search = fold::fold(&self.search);
        programs
            .iter()
            .filter(move |program| fold::fold(&program.name).contains(&search))
    }

    /// Whether the change would change anything.
    fn makes_sense(&self, change: Change) -> bool {
        let (Some(choice), picked) = (&self.choice, self.picked.as_deref()) else {
            return false;
        };
        let place = choice.listed.iter().position(|it| Some(&*it.id) == picked);
        match change {
            Change::Usual => picked.is_some() && !(choice.has_usual && place == Some(0)),
            Change::Add => picked.is_some() && place.is_none(),
            Change::Reset => true,
        }
    }

    fn change(&mut self, change: Change) -> Task<Event> {
        if !self.makes_sense(change) {
            return Task::none();
        }
        let id = self.picked.clone().unwrap_or_default();
        let (kind, scale) = (self.kind.clone(), self.scale);
        let changed = work::run(move || {
            let done = match change {
                Change::Usual => apps::make_default(&id, &kind),
                Change::Add => apps::add(&id, &kind),
                Change::Reset => {
                    apps::reset(&kind);
                    Ok(())
                }
            };
            let error = done.err().map(|error| error.to_string());
            Event::Choice(Choice::of(&kind, scale), error)
        });
        Task::future(changed).and_then(Task::done)
    }

    pub fn view(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Element<'_, Message> {
        let search = text_input("Search", &self.search)
            .id(search_field())
            .on_input(move |search| send(Event::Search(search)))
            .size(14)
            .padding(space::S)
            .style(style::input(palette, false));
        let row = |program: &Program, note| {
            let chosen = self.picked.as_ref() == Some(&program.id);
            let pick = send(Event::PickProgram(program.id.clone()));
            program.row(note, chosen, palette, pick)
        };
        let title = |words: &'static str| {
            let words = text(words).size(12).color(palette.muted);
            container(words).padding([space::XS, space::S]).into()
        };
        let mut rows = Vec::new();
        if let Some(choice) = &self.choice {
            let usual = choice.listed.first().filter(|_| choice.has_usual);
            let usual = usual.map(|program| &program.id);
            for (words, programs) in [
                ("For this kind", &choice.listed),
                ("Other programs", &choice.others),
            ] {
                let mut found = self.found(programs).peekable();
                if found.peek().is_some() {
                    rows.push(title(words));
                }
                rows.extend(found.map(|program| {
                    let note = (Some(&program.id) == usual).then_some("Default");
                    row(program, note)
                }));
            }
            if rows.is_empty() {
                rows.push(title("No program has that in its name."));
            }
        }
        let list = scrollable(Column::with_children(rows).padding([0.0, space::S]))
            .width(Length::Fill)
            .height(HEIGHT)
            .direction(style::down())
            .style(style::scroller(palette));
        let error = self.error.as_ref().map(|error| {
            let color = widget::distinct(palette.danger, error);
            text(format!("{error}.")).size(13).color(color)
        });
        let button = |label, change| {
            let message = send(Event::Change(change));
            let possible = self.makes_sense(change);
            widget::secondary_button(label, palette, possible.then_some(message))
        };
        let buttons = vec![
            button("Reset", Change::Reset),
            button("Add to List", Change::Add),
            button("Set as Default", Change::Usual),
            widget::accent_button("Done", palette, send(Event::Submit)),
        ];
        let kind = entry::describe(&self.kind);
        dialog(
            (Icon::Package, palette.accent),
            &format!("Programs for “{kind}”"),
            "The default opens all files of this kind. Reset goes back to the system's choice."
                .to_owned(),
            Some(column![search, list, error].spacing(space::M).into()),
            buttons,
            palette,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changes_something_is_offered() {
        let (mut programs, _) = Programs::new("text/plain".into(), Vec::new(), 1.0);
        assert!(!programs.makes_sense(Change::Reset), "not known yet");
        let choice = Choice {
            listed: ["Editor", "Viewer"].map(Program::named).into(),
            others: vec![Program::named("Calculator")],
            has_usual: true,
        };
        let _ = programs.update(Event::Choice(choice, None));
        for (id, usual, add) in [
            ("Editor.desktop", false, false),
            ("Viewer.desktop", true, false),
            ("Calculator.desktop", true, true),
        ] {
            let _ = programs.update(Event::PickProgram(id.to_owned()));
            let offered = [Change::Usual, Change::Add].map(|it| programs.makes_sense(it));
            assert_eq!(offered, [usual, add], "{id}");
        }
        let _ = programs.update(Event::Search("view".to_owned()));
        let listed = &programs.choice.as_ref().unwrap().listed;
        assert_eq!(programs.found(listed).count(), 1);
        assert!(!programs.makes_sense(Change::Usual), "the pick is gone");
    }
}
