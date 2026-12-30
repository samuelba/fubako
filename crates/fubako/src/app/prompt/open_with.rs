//! Chooses a program to open files in.

use std::sync::Arc;

use fubako_core::apps::App as Program;
use fubako_core::{Location, entry, fold};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Column, Id, button, checkbox, column, operation, scrollable, text, text_input};
use iced::{Element, Length, Task};

use super::Event;
use crate::app::dialogs::dialog;
use crate::app::{Message, format, style};

const ROW: f32 = 30.0;
const HEIGHT: f32 = 270.0;

#[derive(Debug)]
pub struct OpenWith {
    pub files: Vec<Location>,
    /// The MIME type of all the files, if it is one.
    pub kind: Option<Arc<str>>,
    programs: Option<Vec<Program>>,
    search: String,
    /// The place of the chosen program among those found.
    at: usize,
    pub always: bool,
}

pub fn search_field() -> Id {
    Id::new("program-search")
}

fn list() -> Id {
    Id::new("programs")
}

impl OpenWith {
    pub fn new(files: Vec<Location>, kind: Option<Arc<str>>) -> Self {
        Self {
            files,
            kind,
            programs: None,
            search: String::new(),
            at: 0,
            always: false,
        }
    }

    fn found(&self) -> Vec<&Program> {
        let search = fold::fold(&self.search);
        let programs = self.programs.iter().flatten();
        programs
            .filter(|program| fold::fold(&program.name).contains(&search))
            .collect()
    }

    pub fn chosen(&self) -> Option<&Program> {
        self.found().get(self.at).copied()
    }

    pub fn update(&mut self, event: Event) {
        match event {
            Event::Programs(programs) => self.programs = Some(programs),
            Event::Search(search) => {
                self.search = search;
                self.at = 0;
            }
            Event::Pick(at) => self.at = at,
            Event::Always(always) => self.always = always,
            _ => {}
        }
    }

    pub fn step(&mut self, by: isize) -> Task<Message> {
        let last = self.found().len().saturating_sub(1);
        self.at = self.at.saturating_add_signed(by).min(last);
        #[allow(clippy::cast_precision_loss)] // there are some hundred programs at most
        let y = (self.at as f32 * ROW - HEIGHT / 2.0).max(0.0);
        operation::scroll_to(list(), scrollable::AbsoluteOffset { x: 0.0, y })
    }

    pub fn view(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Element<'_, Message> {
        let search = text_input("Search", &self.search)
            .id(search_field())
            .on_input(move |search| send(Event::Search(search)))
            .on_submit(send(Event::Submit))
            .size(14)
            .padding(space::S)
            .style(style::input(palette, false));
        let found = self.found();
        let rows = found.iter().enumerate().map(|(index, program)| {
            let color = widget::distinct(palette.text, &program.name);
            let name = text(program.name.clone()).size(13).color(color);
            let chosen = (index == self.at).then_some(palette.surface[2]);
            button(name.wrapping(text::Wrapping::None))
                .width(Length::Fill)
                .height(ROW)
                .padding([6.0, space::S])
                .style(widget::ghost(palette, chosen))
                .on_press(send(Event::Pick(index)))
                .into()
        });
        let programs = scrollable(Column::with_children(rows).padding([0.0, space::S]))
            .id(list())
            .width(Length::Fill)
            .height(HEIGHT)
            .style(style::scroller(palette));
        let mut fields = column![search, programs].spacing(space::M);
        if let Some(kind) = &self.kind {
            let label = format!("Always use it for this kind: {}", entry::describe(kind));
            let always = checkbox(self.always)
                .label(label)
                .on_toggle(move |always| send(Event::Always(always)))
                .size(16)
                .text_size(13)
                .style(style::check(palette));
            fields = fields.push(always);
        }
        let title = match self.files.as_slice() {
            [only] => format!("Open “{}” with", only.label()),
            files => format!("Open {} with", format::count(files.len(), "item")),
        };
        let words = match &self.programs {
            None => "Looking for programs…",
            Some(_) if found.is_empty() => "No program has that in its name.",
            Some(_) => "Choose one of the installed programs.",
        };
        let buttons = vec![
            widget::secondary_button("Cancel", palette, Message::Dismissed),
            widget::accent_button("Open", palette, send(Event::Submit)),
        ];
        dialog(
            (Icon::Package, palette.accent),
            &title,
            words.to_owned(),
            Some(fields.into()),
            buttons,
            palette,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_narrows_the_programs_down() {
        let program = |name: &str| Program {
            id: format!("{name}.desktop"),
            name: name.to_owned(),
            icon: None,
        };
        let mut open = OpenWith::new(vec![Location::local("/a")], None);
        assert_eq!(open.chosen(), None);
        open.update(Event::Programs(
            ["Éditeur", "Files", "Text Editor"].map(program).into(),
        ));
        let _ = open.step(9);
        assert_eq!(open.chosen().unwrap().name, "Text Editor");
        open.update(Event::Search("edit".to_owned()));
        assert_eq!(open.chosen().unwrap().name, "Éditeur");
        let _ = open.step(1);
        assert_eq!(open.chosen().unwrap().name, "Text Editor");
        open.update(Event::Search("nothing".to_owned()));
        assert_eq!(open.chosen(), None);
    }
}
