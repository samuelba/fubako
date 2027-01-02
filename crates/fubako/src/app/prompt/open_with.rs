//! Chooses a program to open files in.

use std::sync::Arc;

use fubako_core::{Location, entry, fold};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{
    Column, Id, checkbox, column, container, operation, scrollable, stack, text_input,
};
use iced::{Element, Length, Padding, Task};

use super::Event;
use crate::app::dialogs::dialog;
use crate::app::programs::{Program, ROW};
use crate::app::{Message, format, style};

const HEIGHT: f32 = 270.0;
/// The room for the button that clears the search.
const CLEAR: f32 = 34.0;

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

/// The field to search for programs, with a button that clears it.
pub fn search_input(
    search: &str,
    palette: Palette,
    submit: Option<Message>,
    send: impl Fn(Event) -> Message + Copy + 'static,
) -> Element<'_, Message> {
    let input = text_input("Search", search)
        .id(search_field())
        .on_input(move |search| send(Event::Search(search)))
        .on_submit_maybe(submit)
        .size(14)
        .padding(Padding::new(space::S).right(CLEAR))
        .style(style::input(palette, false));
    let clear = (!search.is_empty()).then(|| {
        let clear = send(Event::Search(String::new()));
        widget::small_icon_button(Icon::Close, "Clear", palette, Some(clear))
    });
    let clear = container(clear)
        .padding(Padding::ZERO.right(space::S))
        .align_right(Length::Fill)
        .center_y(Length::Fill);
    stack![input, clear].into()
}

/// Gives the keyboard back to the field after the button that clears it took it.
pub fn keep_typing(search: &str) -> Task<Event> {
    if search.is_empty() {
        operation::focus(search_field())
    } else {
        Task::none()
    }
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

    pub fn update(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::Programs(programs) => self.programs = Some(programs),
            Event::Search(search) => {
                self.search = search;
                self.at = 0;
                return keep_typing(&self.search);
            }
            Event::Pick(at) => self.at = at,
            Event::Always(always) => self.always = always,
            _ => {}
        }
        Task::none()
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
        let submit = send(Event::Submit);
        let search = search_input(&self.search, palette, Some(submit), send);
        let found = self.found();
        let rows = found.iter().enumerate().map(|(index, program)| {
            let pick = send(Event::Pick(index));
            program.row(None, index == self.at, palette, pick)
        });
        let programs = scrollable(Column::with_children(rows).padding([0.0, space::S]))
            .id(list())
            .width(Length::Fill)
            .height(HEIGHT)
            .direction(style::down())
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
    use iced::Point;

    use super::*;

    #[test]
    fn a_search_narrows_the_programs_down() {
        let mut open = OpenWith::new(vec![Location::local("/a")], None);
        assert!(open.chosen().is_none());
        let _ = open.update(Event::Programs(
            ["Éditeur", "Files", "Text Editor"]
                .map(Program::named)
                .into(),
        ));
        let _ = open.step(9);
        assert_eq!(open.chosen().unwrap().name, "Text Editor");
        let _ = open.update(Event::Search("edit".to_owned()));
        assert_eq!(open.chosen().unwrap().name, "Éditeur");
        let _ = open.step(1);
        assert_eq!(open.chosen().unwrap().name, "Text Editor");
        let _ = open.update(Event::Search("nothing".to_owned()));
        assert!(open.chosen().is_none());
    }

    #[test]
    fn a_button_clears_the_search() {
        let cleared = |search: &str| {
            let _alone = crate::app::preview::alone();
            let send = |event| Message::Prompt(0, event);
            let view = search_input(search, Palette::DARK, None, send);
            let mut window = iced_test::simulator(view);
            let field = window.find(search_field()).unwrap().bounds();
            let x = field.x + field.width - CLEAR / 2.0;
            window.point_at(Point::new(x, field.center_y()));
            let _ = window.simulate(iced_test::simulator::click());
            let mut told = window.into_messages();
            told.any(|it| matches!(it, Message::Prompt(_, Event::Search(text)) if text.is_empty()))
        };
        assert!(!cleared(""), "there is nothing to clear");
        assert!(cleared("view"));
    }
}
