//! Asks what to do with a file that can be run. Only trusted `AppImages` run without asking.

use fubako_core::Entry;
use fubako_core::entry::{describe, plain};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, widget};
use iced::widget::space as gap;
use iced::{Element, Length};

use super::Event;
use crate::app::Message;
use crate::app::dialogs::dialog;

pub fn view<'a>(
    entry: &Entry,
    palette: Palette,
    send: impl Fn(Event) -> Message,
) -> Element<'a, Message> {
    let run = |in_terminal| send(Event::Run { in_terminal });
    let mut buttons = vec![
        widget::secondary_button("Cancel", palette, Message::Dismissed),
        gap().width(Length::Fill).into(),
    ];
    if is_text(&entry.content_type) {
        buttons.push(widget::secondary_button("Show", palette, send(Event::Show)));
    }
    buttons.push(widget::secondary_button(
        "Run in Terminal",
        palette,
        run(true),
    ));
    buttons.push(widget::accent_button("Run", palette, run(false)));
    let title = format!("Run “{}”?", entry.name);
    let place = match &entry.link {
        Some(link) => format!("It is a link to {}", link.target.display()),
        None => format!("It is {}", entry.destination().display()),
    };
    let words = format!(
        "{}. {}. A program can do everything you can, so run only what you trust.",
        describe(&entry.content_type),
        plain(&place)
    );
    dialog(
        (Icon::Terminal, palette.warning),
        &title,
        words,
        None,
        buttons,
        palette,
    )
}

fn is_text(content_type: &str) -> bool {
    gio::content_type_is_a(content_type, "text/plain")
}
