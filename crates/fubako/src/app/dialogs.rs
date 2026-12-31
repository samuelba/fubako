//! What lies over the window: questions to answer, and the operations under way.

use fubako_core::entry::plain;
use fubako_core::ops::{Choice, Conflict, Remedy, Trouble};
use fubako_core::{Entry, Location};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::advanced::widget::operate;
use iced::advanced::widget::operation::{
    self,
    focusable::{find_focused, focus_next, focus_previous},
};
use iced::widget::{
    Column, Id, Row, checkbox, column, container, opaque, progress_bar, row, scrollable,
    space as gap, text,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Task};

use super::archives::Secret;
use super::changes::Confirm;
use super::jobs::{self, Job, Question};
use super::prompt::{Prompt, compress};
use super::{App, Message, format, style};

const WIDTH: f32 = 460.0;
const WIDE: f32 = 640.0;
const WIDEST: f32 = 720.0;
const PANEL_WIDTH: f32 = 340.0;
/// The most operations shown at once.
const MOST_JOBS: usize = 3;

fn card() -> Id {
    Id::new("dialog")
}

/// Goes to the next text field of the dialog, or to the one before, and selects what it holds.
/// Those below the dialog stay out of it.
pub(super) fn next_field(back: bool) -> Task<Message> {
    let there = if back {
        operate(operation::scope(card(), focus_previous()))
    } else {
        operate(operation::scope(card(), focus_next()))
    };
    there.chain(operate(find_focused()).then(iced::widget::operation::select_all))
}

impl App {
    /// The dialog that must be answered before anything else.
    pub(super) fn dialog(&self) -> Option<Element<'_, Message>> {
        let palette = self.palette;
        let content = if let Some(confirm) = &self.confirm {
            self.confirmation(confirm)
        } else if let Some(prompt) = &self.prompt {
            self.prompt_view(prompt)
        } else if let Some((job, question)) = self.question() {
            match question {
                Question::Conflict {
                    conflict, for_all, ..
                } => self.conflict(job, conflict, *for_all),
                Question::Trouble { trouble, .. } => trouble_with(job, trouble, palette),
                Question::Password {
                    archive,
                    wrong,
                    typed,
                    shown,
                    ..
                } => password_for(job.id, archive, *wrong, typed, *shown, palette),
            }
        } else {
            self.asking()?.view(palette)?
        };
        let width = match &self.prompt {
            // Two names stand beside each other.
            Some(Prompt::Rename(_)) if self.confirm.is_none() => WIDE,
            Some(Prompt::Settings(_)) if self.confirm.is_none() => WIDEST,
            _ => WIDTH,
        };
        // It scrolls in a window that is too small for it.
        let content = scrollable(container(content).padding(space::XL))
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .style(style::scroller(palette));
        let card = container(content)
            .id(card())
            .max_width(width)
            .style(widget::floating(palette));
        let over = container(card)
            .center(Length::Fill)
            .padding(space::L)
            .style(style::scrim(palette));
        Some(opaque(over))
    }

    fn confirmation(&self, confirm: &Confirm) -> Element<'_, Message> {
        let palette = self.palette;
        let (title, words, yes, no) = match confirm {
            Confirm::Delete(files) => (
                Self::deletion(files),
                "This cannot be undone.".to_owned(),
                "Delete",
                "Cancel",
            ),
            Confirm::Replace(file, _, end) => (
                format!("Replace “{}”?", file.label()),
                match end {
                    Some(end) => format!(
                        "It is a link. What it leads to is written instead: “{end}”. What is in \
                         there now will be lost."
                    ),
                    None => format!(
                        "It is in “{}” already. What is in it now will be lost.",
                        file.parent()
                            .map(|it| self.name_of(&it))
                            .unwrap_or_default()
                    ),
                },
                "Replace",
                "Cancel",
            ),
            Confirm::Close(_) => (
                "Stop and close?".to_owned(),
                format!(
                    "{} still running. Files that are not done stay where they are.",
                    match self.jobs.len() {
                        1 => "1 operation is".to_owned(),
                        count => format!("{count} operations are"),
                    }
                ),
                "Stop and close",
                "Keep working",
            ),
        };
        let buttons = vec![
            widget::secondary_button(no, palette, Message::Dismissed),
            widget::danger_button(yes, palette, Message::Confirmed),
        ];
        let icon = (Icon::Warning, palette.warning);
        dialog(icon, &title, words, None, buttons, palette)
    }

    fn conflict<'a>(
        &'a self,
        job: &'a Job,
        conflict: &'a Conflict,
        for_all: bool,
    ) -> Element<'a, Message> {
        let (palette, id) = (self.palette, job.id);
        let folder = conflict.target.location.parent();
        let folder = folder.map(|folder| folder.label()).unwrap_or_default();
        let choices = conflict.choices();
        let words = if conflict.same {
            "It is the same file, or a link to it."
        } else if choices.contains(&Choice::Merge) {
            "Merging puts the files of both folders together."
        } else if choices.contains(&Choice::Replace) {
            "Replacing it cannot be undone."
        } else {
            "One is a folder and the other is not."
        };
        let newer = conflict.source.modified > conflict.target.modified;
        let compared = column![
            self.compared("Already there", &conflict.target, !newer),
            self.compared("New", &conflict.source, newer),
            checkbox(for_all)
                .label("Do the same with all others")
                .on_toggle(move |all| Message::AnswerForAll(id, all))
                .size(16)
                .text_size(13)
                .style(style::check(palette)),
        ]
        .spacing(space::M);
        let mut buttons = vec![
            widget::secondary_button("Cancel", palette, Message::CancelJob(id)),
            gap().width(Length::Fill).into(),
        ];
        buttons.extend(choices.iter().rev().map(|choice| {
            let (label, message) = (jobs::choice(*choice), Message::Answer(id, *choice));
            match choice {
                Choice::Replace => widget::danger_button(label, palette, message),
                Choice::Merge => widget::accent_button(label, palette, message),
                _ => widget::secondary_button(label, palette, message),
            }
        }));
        let title = format!("“{}” is already in “{folder}”", conflict.target.name);
        let more = Some(compared.into());
        let icon = (Icon::Copy, palette.warning);
        dialog(icon, &title, words.to_owned(), more, buttons, palette)
    }

    /// One of two files of the same name.
    fn compared<'a>(&self, label: &'a str, entry: &Entry, newer: bool) -> Element<'a, Message> {
        let palette = self.palette;
        let mut facts = Vec::new();
        facts.extend(entry.size.map(format::size));
        if entry.is_folder() {
            facts.push("Folder".to_owned());
        }
        facts.extend(entry.modified.map(format::date));
        if newer {
            facts.push("newer".to_owned());
        }
        let facts = facts.join(", ");
        let color = widget::distinct(palette.text, &facts);
        row![
            self.picture_view(entry, 40.0),
            column![
                text(label).size(12).color(palette.muted),
                text(facts).size(13).color(color),
            ]
            .spacing(2),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center)
        .into()
    }

    /// The operations that take their time, at the lower right.
    pub(super) fn jobs_panel(&self) -> Option<Element<'_, Message>> {
        let palette = self.palette;
        let shown: Vec<&Job> = self.jobs.iter().filter(|job| job.shown).collect();
        if shown.is_empty() {
            return None;
        }
        let mut list = Column::new().spacing(space::M);
        for job in shown.iter().take(MOST_JOBS) {
            list = list.push(job_card(job, palette));
        }
        let more = shown.len().saturating_sub(MOST_JOBS);
        if more > 0 {
            let words = format!("and {more} more");
            list = list.push(text(words).size(12).color(palette.muted));
        }
        let panel = container(list)
            .width(PANEL_WIDTH)
            .padding(space::L)
            .style(widget::floating(palette));
        Some(
            container(opaque(panel))
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding::from(space::L).bottom(40))
                .align_x(Alignment::End)
                .align_y(Alignment::End)
                .into(),
        )
    }
}

fn job_card(job: &Job, palette: Palette) -> Element<'_, Message> {
    let line = |words: String, size: f32, color| {
        let color = widget::distinct(color, &words);
        let line = text(words).size(size).color(color);
        container(line.wrapping(text::Wrapping::None))
            .width(Length::Fill)
            .clip(true)
    };
    let stop = (!job.cancelled).then_some(Message::CancelJob(job.id));
    let bar = progress_bar(0.0..=1.0, job.share().unwrap_or(0.0))
        .girth(4)
        .style(move |_| progress_bar::Style {
            background: Background::Color(palette.surface[2]),
            bar: Background::Color(palette.accent),
            border: Border {
                radius: 2.0.into(),
                ..Border::default()
            },
        });
    column![
        row![
            line(job.title.clone(), 13.0, palette.text),
            widget::small_icon_button(Icon::Close, "Stop", palette, stop),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center),
        bar,
        line(job.details(), 12.0, palette.muted),
    ]
    .spacing(space::XS + 2.0)
    .into()
}

fn trouble_with<'a>(job: &'a Job, trouble: &Trouble, palette: Palette) -> Element<'a, Message> {
    let id = job.id;
    let name = trouble.file.label();
    let by_root = trouble.file.scheme() == "admin";
    let button =
        |label, remedy| widget::secondary_button(label, palette, Message::Remedied(id, remedy));
    let mut buttons = vec![
        widget::secondary_button("Cancel", palette, Message::CancelJob(id)),
        gap().width(Length::Fill).into(),
        button("Skip all", Remedy::SkipAll),
        button("Skip", Remedy::Skip),
    ];
    if trouble.untrashable {
        for (label, remedy) in [
            ("Delete all", Remedy::DeleteAll),
            ("Delete", Remedy::Delete),
        ] {
            let message = Message::Remedied(id, remedy);
            buttons.push(widget::danger_button(label, palette, message));
        }
        let title = format!("“{name}” cannot go to the trash");
        let words = if by_root {
            "There is no trash for root. It can only be deleted for good."
        } else {
            "There is no trash where it is. It can only be deleted for good."
        };
        let words = words.to_owned();
        let icon = (Icon::Trash, palette.warning);
        return dialog(icon, &title, words, None, buttons, palette);
    }
    let retry = Message::Remedied(id, Remedy::Retry);
    buttons.push(widget::accent_button("Try again", palette, retry));
    let title = if by_root {
        format!("There is a problem with “{name}” as root")
    } else {
        format!("There is a problem with “{name}”")
    };
    let words = format!("{}.", trouble.error);
    let doing = text(job.title.clone()).size(12).color(palette.muted);
    let doing = Some(doing.into());
    let icon = (Icon::Warning, palette.warning);
    dialog(icon, &title, words, doing, buttons, palette)
}

/// Asks for the password of an archive.
fn password_for<'a>(
    id: jobs::Id,
    archive: &Location,
    wrong: bool,
    typed: &'a Secret,
    shown: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let field = compress::password(
        typed,
        shown,
        "Password",
        palette,
        move |password| Message::PasswordTyped(id, password),
        move |shown| Message::PasswordShown(id, shown),
        Message::PasswordDone(id),
    );
    let buttons = vec![
        widget::secondary_button("Cancel", palette, Message::CancelJob(id)),
        widget::accent_button("Unlock", palette, Message::PasswordDone(id)),
    ];
    let title = format!("“{}” is locked", archive.label());
    let (words, tone) = if wrong {
        ("That password is wrong.", palette.warning)
    } else {
        ("It opens with a password.", palette.accent_text)
    };
    let icon = (Icon::Lock, tone);
    dialog(
        icon,
        &title,
        words.to_owned(),
        Some(field),
        buttons,
        palette,
    )
}

/// What is in a dialog: an icon in its color, a title, some words, and what follows them.
pub(super) fn dialog<'a>(
    (icon, tone): (Icon, Color),
    title: &str,
    words: String,
    more: Option<Element<'a, Message>>,
    buttons: Vec<Element<'a, Message>>,
    palette: Palette,
) -> Element<'a, Message> {
    let title = plain(title).into_owned();
    let title_color = widget::distinct(palette.text, &title);
    let words_color = widget::distinct(palette.muted, &words);
    let heading = row![
        style::icon(icon, 22.0, tone),
        column![
            text(title).size(16).color(title_color),
            text(words).size(13).color(words_color),
        ]
        .width(Length::Fill)
        .spacing(space::XS),
    ]
    .spacing(space::M);
    let mut content = column![heading].spacing(space::L);
    if let Some(more) = more {
        content = content.push(container(more).padding(Padding::default().left(34)));
    }
    let buttons = Row::with_children(buttons).spacing(space::S);
    content
        .push(
            container(buttons)
                .width(Length::Fill)
                .align_x(Alignment::End),
        )
        .into()
}
