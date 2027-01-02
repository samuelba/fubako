//! Chooses which programs there are for a kind of file, and which of them opens it.

use std::sync::{Arc, Mutex, PoisonError};

use fubako_core::{Location, apps, entry, fold};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Column, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Task};

use super::Event;
use super::open_with::search_field;
use crate::app::dialogs::dialog;
use crate::app::programs::{Choice, Program};
use crate::app::reorder::{Axis, reorder};
use crate::app::{Message, style};
use crate::work;

const HEIGHT: f32 = 300.0;

/// What can be done with a program, given by its id, or with all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Usual(String),
    Add(String),
    Remove(String),
    /// Goes before another in the list, or to its end.
    Move(String, Option<String>),
    /// Back to what the system has.
    Reset,
}

/// GIO reads and writes the user's choices without regard to others that do so meanwhile.
static CHANGING: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub struct Programs {
    kind: Arc<str>,
    /// The files whose properties this came from, if it did.
    pub files: Vec<Location>,
    choice: Option<Choice>,
    search: String,
    /// The program picked, by its id.
    picked: Option<String>,
    error: Option<String>,
    /// Counts the changes: what there was before the last one is not shown any more.
    changes: u64,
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
            changes: 0,
            scale,
        };
        let look = programs.look();
        (programs, look)
    }

    fn look(&self) -> Task<Event> {
        let (kind, scale) = (self.kind.clone(), self.scale);
        let choice = work::run(move || Choice::of(&kind, scale));
        Task::perform(choice, |choice| {
            Event::Choice(0, choice.unwrap_or_default(), None)
        })
    }

    pub fn update(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::Choice(number, choice, error) => {
                if number == self.changes {
                    self.choice = Some(choice);
                    self.error = error;
                }
            }
            Event::Search(search) => {
                self.search = search;
                self.picked = None;
            }
            Event::PickProgram(id) => self.picked = Some(id),
            Event::Change(change) => return self.change(&change),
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

    fn is_usual(&self, id: &str) -> bool {
        let choice = self.choice.as_ref().filter(|choice| choice.has_usual);
        let usual = choice.and_then(|choice| choice.listed.first());
        usual.is_some_and(|usual| usual.id == id)
    }

    fn change(&mut self, change: &Change) -> Task<Event> {
        let Some(choice) = &mut self.choice else {
            return Task::none();
        };
        // It shows at once, and is looked up again when it is done.
        apply(choice, change);
        self.error = None;
        self.changes += 1;
        let order: Vec<String> = choice.listed.iter().map(|it| it.id.clone()).collect();
        let (kind, scale, number) = (self.kind.clone(), self.scale, self.changes);
        let change = change.clone();
        let changed = work::run(move || {
            let _alone = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
            let done = match change {
                Change::Usual(id) => apps::make_default(&id, &kind),
                Change::Add(id) => apps::add(&id, &kind),
                Change::Remove(id) => apps::remove(&id, &kind),
                Change::Move(..) => apps::arrange(&order, &kind),
                Change::Reset => {
                    apps::reset(&kind);
                    Ok(())
                }
            };
            let error = done.err().map(|error| error.to_string());
            Event::Choice(number, Choice::of(&kind, scale), error)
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
        let row = |program: &Program, listed: bool| {
            let chosen = self.picked.as_ref() == Some(&program.id);
            let pick = Event::PickProgram(program.id.clone());
            let note = (listed && self.is_usual(&program.id)).then_some("Default");
            let (icon, label, change) = if listed {
                let change = Change::Remove(program.id.clone());
                (Icon::Close, "Remove from List", change)
            } else {
                (Icon::Plus, "Add to List", Change::Add(program.id.clone()))
            };
            let change = Some(Event::Change(change));
            row![
                program.row(note, chosen, palette, pick),
                widget::small_icon_button(icon, label, palette, change),
            ]
            .align_y(Alignment::Center)
            .into()
        };
        let title = |words: &'static str| {
            let words = text(words).size(12).color(palette.muted);
            container(words).padding([space::XS, space::S]).into()
        };
        let mut rows = Vec::new();
        if let Some(choice) = &self.choice {
            let listed: Vec<&Program> = self.found(&choice.listed).collect();
            if !listed.is_empty() {
                rows.push(title("For this kind"));
                let all = listed.len() == choice.listed.len();
                let keys = listed.iter().filter(|_| all).map(|it| it.id.clone());
                let keys = keys.collect();
                // Only all of them together have an order.
                let listed = Column::with_children(listed.iter().map(|it| row(it, true)));
                let listed = reorder(
                    listed,
                    Axis::Down,
                    keys,
                    (palette.surface[0], palette),
                    |id, before| Event::Change(Change::Move(id, before)),
                );
                rows.push(listed.map(send));
            }
            let mut others = self.found(&choice.others).peekable();
            if others.peek().is_some() {
                rows.push(title("Other programs"));
            }
            rows.extend(others.map(|program| row(program, false).map(send)));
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
        let picked = self.picked.as_ref().filter(|id| !self.is_usual(id));
        let usual = picked.map(|id| send(Event::Change(Change::Usual(id.clone()))));
        let reset = self.choice.is_some();
        let reset = reset.then(|| send(Event::Change(Change::Reset)));
        let buttons = vec![
            widget::secondary_button("Reset", palette, reset),
            widget::secondary_button("Set as Default", palette, usual),
            widget::accent_button("Done", palette, send(Event::Submit)),
        ];
        let kind = entry::describe(&self.kind);
        dialog(
            (Icon::Package, palette.accent),
            &format!("Programs for “{kind}”"),
            "The first one is the default. Drag them into another order. Reset goes back to the \
             system's choice."
                .to_owned(),
            Some(column![search, list, error].spacing(space::M).into()),
            buttons,
            palette,
        )
    }
}

/// What is listed after a change, as far as that is known before it is made.
fn apply(choice: &mut Choice, change: &Change) {
    let take = |programs: &mut Vec<Program>, id: &str| {
        let at = programs.iter().position(|program| program.id == id);
        at.map(|at| programs.remove(at))
    };
    let Choice { listed, others, .. } = choice;
    match change {
        Change::Usual(id) => {
            let usual = take(listed, id).or_else(|| take(others, id));
            if let Some(usual) = usual {
                listed.insert(0, usual);
                choice.has_usual = true;
            }
        }
        Change::Add(id) => listed.extend(take(others, id)),
        Change::Remove(id) => {
            if let Some(gone) = take(listed, id) {
                others.insert(0, gone);
            }
        }
        Change::Move(id, before) => {
            if let Some(moved) = take(listed, id) {
                let before = before.as_ref();
                let to = before.and_then(|id| listed.iter().position(|it| it.id == *id));
                listed.insert(to.unwrap_or(listed.len()), moved);
            }
        }
        Change::Reset => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programs() -> Programs {
        let (mut programs, _) = Programs::new("text/plain".into(), Vec::new(), 1.0);
        let choice = Choice {
            listed: ["Editor", "Viewer", "Pager"].map(Program::named).into(),
            others: vec![Program::named("Calculator")],
            has_usual: true,
        };
        let _ = programs.update(Event::Choice(0, choice, None));
        programs
    }

    fn listed(programs: &Programs) -> Vec<&str> {
        let listed = programs.choice.iter().flat_map(|choice| &choice.listed);
        listed.map(|program| program.name.as_str()).collect()
    }

    #[test]
    fn a_change_shows_at_once() {
        let id = |name: &str| format!("{name}.desktop");
        for (change, after) in [
            (
                Change::Add(id("Calculator")),
                vec!["Editor", "Viewer", "Pager", "Calculator"],
            ),
            (Change::Remove(id("Editor")), vec!["Viewer", "Pager"]),
            (
                Change::Usual(id("Calculator")),
                vec!["Calculator", "Editor", "Viewer", "Pager"],
            ),
            (
                Change::Move(id("Pager"), Some(id("Editor"))),
                vec!["Pager", "Editor", "Viewer"],
            ),
            (
                Change::Move(id("Editor"), None),
                vec!["Viewer", "Pager", "Editor"],
            ),
            (Change::Reset, vec!["Editor", "Viewer", "Pager"]),
        ] {
            let mut programs = programs();
            apply(programs.choice.as_mut().unwrap(), &change);
            assert_eq!(listed(&programs), after, "{change:?}");
            assert!(programs.is_usual(&id(after[0])));
        }
    }

    #[test]
    fn what_was_looked_up_before_a_change_is_not_shown_after_it() {
        let mut programs = programs();
        programs.changes = 2;
        let _ = programs.update(Event::Choice(1, Choice::default(), None));
        assert_eq!(listed(&programs).len(), 3);
        let _ = programs.update(Event::Choice(
            2,
            Choice::default(),
            Some("It failed".into()),
        ));
        assert!(listed(&programs).is_empty() && programs.error.is_some());
    }

    #[test]
    fn a_search_narrows_the_programs_down() {
        let mut programs = programs();
        let _ = programs.update(Event::PickProgram("Viewer.desktop".to_owned()));
        let _ = programs.update(Event::Search("view".to_owned()));
        let listed = &programs.choice.as_ref().unwrap().listed;
        assert_eq!(programs.found(listed).count(), 1);
        assert!(programs.picked.is_none());
    }
}
