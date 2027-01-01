//! Asks whether to trust a launcher before it starts its program for the first time.

use std::path::PathBuf;

use fubako_core::Entry;
use fubako_core::details::Identity;
use fubako_core::entry::plain;
use fubako_core::launcher::Launcher;
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, widget};
use iced::widget::space as gap;
use iced::{Element, Length};

use super::Event;
use crate::app::Message;
use crate::app::dialogs::dialog;

#[derive(Debug)]
pub struct Launch {
    /// What was opened, perhaps a link.
    pub entry: Box<Entry>,
    pub launcher: Launcher,
    /// The launcher itself, and what tells it from another in its place.
    pub file: PathBuf,
    pub identity: Identity,
}

impl Launch {
    pub fn view<'a>(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message,
    ) -> Element<'a, Message> {
        let buttons = vec![
            widget::secondary_button("Cancel", palette, Message::Dismissed),
            gap().width(Length::Fill).into(),
            widget::secondary_button("Show", palette, send(Event::Show)),
            widget::accent_button("Trust and Launch", palette, send(Event::Launch)),
        ];
        let title = format!("Trust “{}”?", self.launcher.name);
        let place = self.file.display().to_string();
        let words = format!(
            "The launcher {} is not marked as trusted. The program it starts can do everything \
             you can, so trust only what you know.",
            plain(&place)
        );
        dialog(
            (Icon::Warning, palette.warning),
            &title,
            words,
            None,
            buttons,
            palette,
        )
    }
}
