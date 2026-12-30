//! Asks for new names for many files at once, and shows what they become.

use fubako_core::Location;
use fubako_core::bulk::{self, File, NAME, NUMBER, Named, Rule, Taken};
use fubako_core::entry::plain;
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Column, Id, checkbox, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length};

use super::Event;
use crate::app::dialogs::dialog;
use crate::app::{Message, format, style};

/// The most names shown; those that cannot be come first.
const MOST_SHOWN: usize = 100;
const LIST_HEIGHT: f32 = 220.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Replace,
    Pattern,
}

#[derive(Debug, Clone)]
pub enum Edit {
    Mode(Mode),
    Find(String),
    With(String),
    Extension(bool),
    Pattern(String),
    Start(String),
}

#[derive(Debug)]
pub struct Rename {
    files: Vec<File>,
    taken: Taken,
    mode: Mode,
    find: String,
    with: String,
    extension: bool,
    pattern: String,
    start: String,
    named: Vec<Named>,
}

/// The first field of a way to rename.
pub fn field(mode: Mode) -> Id {
    match mode {
        Mode::Replace => Id::new("rename-find"),
        Mode::Pattern => Id::new("rename-pattern"),
    }
}

impl Rename {
    /// For `files`, with the names `taken` by others beside them.
    pub fn new(files: Vec<File>, taken: Taken) -> Self {
        let mut rename = Self {
            files,
            taken,
            mode: Mode::Replace,
            find: String::new(),
            with: String::new(),
            extension: false,
            pattern: format!("{NAME} {NUMBER}"),
            start: "1".to_owned(),
            named: Vec::new(),
        };
        rename.name();
        rename
    }

    pub fn update(&mut self, edit: Edit) {
        match edit {
            Edit::Mode(mode) => self.mode = mode,
            Edit::Find(find) => self.find = find,
            Edit::With(with) => self.with = with,
            Edit::Extension(extension) => self.extension = extension,
            Edit::Pattern(pattern) => self.pattern = pattern,
            Edit::Start(start) => {
                if start.chars().all(|letter| letter.is_ascii_digit()) && start.len() < 16 {
                    self.start = start;
                }
            }
        }
        self.name();
    }

    fn name(&mut self) {
        let rule = match self.mode {
            Mode::Replace => Rule::Replace {
                find: self.find.clone(),
                with: self.with.clone(),
                extension: self.extension,
            },
            Mode::Pattern => Rule::Pattern {
                text: self.pattern.clone(),
                start: self.start.parse().unwrap_or(0),
            },
        };
        self.named = bulk::names(&self.files, &rule, &self.taken);
    }

    fn pairs(&self) -> impl Iterator<Item = (&File, &Named)> {
        self.files.iter().zip(&self.named)
    }

    fn changes(&self) -> usize {
        self.pairs()
            .filter(|(file, named)| file.name != named.name)
            .count()
    }

    fn objections(&self) -> usize {
        let objections = self.named.iter().filter(|named| named.objection.is_some());
        objections.count()
    }

    pub fn is_ready(&self) -> bool {
        self.changes() > 0 && self.objections() == 0
    }

    /// The files that change, with their new names.
    pub fn renames(&self) -> Vec<(Location, String)> {
        self.pairs()
            .filter(|(file, named)| file.name != named.name)
            .map(|(file, named)| (file.location.clone(), named.name.clone()))
            .collect()
    }

    pub fn view(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Element<'_, Message> {
        let edit = move |edit| send(Event::Rename(edit));
        let modes = [(Mode::Replace, "Replace Text"), (Mode::Pattern, "Number")];
        let modes = modes.map(|(mode, label)| {
            widget::pill(label, mode == self.mode, palette, edit(Edit::Mode(mode)))
        });
        let input = move |hint: &'static str, value: &str| {
            text_input(hint, value)
                .on_submit(send(Event::Submit))
                .size(14)
                .padding(space::S)
                .style(style::input(palette, false))
        };
        let fields: Element<'_, Message> = match self.mode {
            Mode::Replace => {
                let find = input("Find", &self.find)
                    .id(field(Mode::Replace))
                    .on_input(move |text| edit(Edit::Find(text)));
                let with =
                    input("Replace with", &self.with).on_input(move |text| edit(Edit::With(text)));
                let extension = checkbox(self.extension)
                    .label("In extensions too")
                    .on_toggle(move |on| edit(Edit::Extension(on)))
                    .size(16)
                    .text_size(13)
                    .style(style::check(palette));
                column![row![find, with].spacing(space::S), extension]
                    .spacing(space::S)
                    .into()
            }
            Mode::Pattern => {
                let pattern = input("New name", &self.pattern)
                    .id(field(Mode::Pattern))
                    .on_input(move |text| edit(Edit::Pattern(text)));
                let start = input("0", &self.start)
                    .width(72)
                    .on_input(move |text| edit(Edit::Start(text)));
                let words = format!("{NAME} is the old name, {NUMBER} the number.");
                let color = widget::distinct(palette.muted, &words);
                let from = text("from").size(13).color(palette.muted);
                let fields = row![pattern, from, start]
                    .spacing(space::S)
                    .align_y(Alignment::Center);
                column![fields, text(words).size(12).color(color)]
                    .spacing(space::S)
                    .into()
            }
        };
        let fields =
            column![row(modes).spacing(space::XS), fields, self.list(palette)].spacing(space::M);
        let (tone, words) = match (self.objections(), self.changes()) {
            (0, 0) => (palette.accent_text, "No name changes yet.".to_owned()),
            (0, changes) => {
                let of = format!("{changes} of {}", format::count(self.files.len(), "name"));
                (palette.accent_text, format!("{of} will change."))
            }
            (wrong, _) => {
                let words = format!("{} not possible.", format::count(wrong, "name"));
                let words =
                    words.replacen(" not", if wrong == 1 { " is not" } else { " are not" }, 1);
                (palette.danger, words)
            }
        };
        let buttons = vec![
            widget::secondary_button("Cancel", palette, Message::Dismissed),
            widget::accent_button("Rename", palette, send(Event::Submit)),
        ];
        dialog(
            (Icon::Edit, tone),
            &format!("Rename {}", format::count(self.files.len(), "item")),
            words,
            Some(fields.into()),
            buttons,
            palette,
        )
    }

    /// The old names with the new ones beside them.
    fn list(&self, palette: Palette) -> Element<'_, Message> {
        let wrong = self.pairs().filter(|(_, named)| named.objection.is_some());
        let right = self.pairs().filter(|(_, named)| named.objection.is_none());
        let word = |words: &str, color| {
            let words = plain(words).into_owned();
            let color = widget::distinct(color, &words);
            let words = text(words)
                .size(13)
                .color(color)
                .wrapping(text::Wrapping::None);
            container(words).clip(true).width(Length::Fill)
        };
        let rows = wrong.chain(right).take(MOST_SHOWN).map(|(file, named)| {
            let color = match named.objection {
                Some(_) => palette.danger,
                None if file.name == named.name => palette.muted,
                None => palette.text,
            };
            let new = if named.name.is_empty() {
                "(nothing)"
            } else {
                &named.name
            };
            let names = row![
                word(&file.name, palette.muted),
                style::icon(Icon::Right, 12.0, palette.muted),
                word(new, color),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center);
            let mut content = column![names];
            if let Some(objection) = named.objection {
                content = content.push(text(objection).size(12).color(palette.danger));
            }
            content.into()
        });
        let mut list = Column::with_children(rows).spacing(space::XS);
        let more = self.files.len().saturating_sub(MOST_SHOWN);
        if more > 0 {
            let words = format!("and {more} more");
            let color = widget::distinct(palette.muted, &words);
            list = list.push(text(words).size(12).color(color));
        }
        scrollable(container(list).padding(space::S).width(Length::Fill))
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .style(style::scroller(palette))
            .height(LIST_HEIGHT)
            .width(Length::Fill)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::folder::tests::entry;

    fn rename(names: &[&str]) -> Rename {
        let folder = Location::local("/x");
        let files = names.iter().map(|name| File::from(&entry(&folder, name)));
        Rename::new(files.collect(), Taken::new())
    }

    #[test]
    fn only_what_changes_is_renamed() {
        let mut rename = rename(&["a1", "b"]);
        assert!(!rename.is_ready(), "nothing is asked for yet");
        rename.update(Edit::Find("1".to_owned()));
        rename.update(Edit::With("2".to_owned()));
        assert!(rename.is_ready());
        let file = Location::local("/x/a1");
        assert_eq!(rename.renames(), [(file, "a2".to_owned())]);
    }

    #[test]
    fn names_that_clash_are_not_given() {
        let mut rename = rename(&["a", "b"]);
        rename.update(Edit::Mode(Mode::Pattern));
        rename.update(Edit::Pattern("same".to_owned()));
        assert!(!rename.is_ready());
        rename.update(Edit::Pattern("same {n}".to_owned()));
        assert!(rename.is_ready());
        rename.update(Edit::Start("7x".to_owned()));
        assert_eq!(rename.start, "1");
        rename.update(Edit::Start("7".to_owned()));
        assert_eq!(rename.renames()[1].1, "same 8");
    }
}
