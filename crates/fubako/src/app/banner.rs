//! Strips above the files of some folders, which say what is special there.

use fubako_core::Location;
use fubako_ui::icon::Icon;
use fubako_ui::{space, widget};
use iced::widget::{Row, button, container, responsive, row, space as gap, text};
use iced::{Alignment, Background, Color, Element, Length};

use super::keys::Command;
use super::tab::Tab;
use super::{App, Message, sidebar, style};

/// With less than this, the trash goes without its name.
const ROOM_FOR_TITLE: f32 = 330.0;
/// With less than this, files are only restored from their menu.
const ROOM_FOR_RESTORE: f32 = 260.0;

impl App {
    /// A warning that everything can be changed here, with a way out of it to `user`.
    pub(super) fn root_banner(&self, user: Location) -> Element<'_, Message> {
        let palette = self.palette;
        let words = "You are here as root. A mistake can damage the system.";
        let leave = button(text("Leave").size(13).color(palette.text))
            .padding([2.0, space::S])
            .style(widget::ghost(palette, Some(palette.surface[2])))
            .on_press(Message::Go(user));
        let content = row![
            style::icon(Icon::Shield, 16.0, palette.warning),
            text(words).size(13).color(palette.text).width(Length::Fill),
            leave,
        ];
        strip(content, palette.warning.scale_alpha(0.16))
    }

    /// What can be done with the files in the trash, which `tab` shows.
    pub(super) fn trash_banner(&self, tab: &Tab) -> Element<'_, Message> {
        let palette = self.palette;
        let selection = tab.folder.selection();
        let known = selection.iter().all(|file| file.trashed.is_some());
        let can_restore = known && !selection.is_empty();
        let content = responsive(move |size| {
            let command = |label, command, possible: bool| {
                let message = possible.then_some(Message::Command(command));
                widget::secondary_button(label, palette, message)
            };
            let title = row![
                style::icon(sidebar::trash_icon(self.trash_empty), 16.0, palette.muted),
                text("Trash").size(13).color(palette.text),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center);
            let restore = || command("Restore Selected", Command::Restore, can_restore);
            row![
                (size.width >= ROOM_FOR_TITLE).then_some(title),
                gap().width(Length::Fill),
                (size.width >= ROOM_FOR_RESTORE).then(restore),
                command("Empty Trash…", Command::EmptyTrash, !self.trash_empty),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center)
            .into()
        });
        let content = row![container(content).height(widget::CONTROL)];
        strip(content, palette.surface[1])
    }
}

fn strip(content: Row<'_, Message>, ground: Color) -> Element<'_, Message> {
    container(content.spacing(space::S).align_y(Alignment::Center))
        .padding([space::XS + 2.0, space::M])
        .style(move |_| container::Style {
            background: Some(Background::Color(ground)),
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use fubako_ui::Palette;
    use iced_test::Simulator;

    use super::*;
    use crate::app::preview::{WINDOW, alone, demo, in_trash};

    /// What a click on `label` does; `None` if it is not there.
    fn click(app: &App, label: &str) -> Option<Vec<Command>> {
        let _alone = alone();
        let mut window = Simulator::with_size(iced::Settings::default(), WINDOW, app.view());
        window.click(label).ok()?;
        let commands = window.into_messages().filter_map(|message| match message {
            Message::Command(command) => Some(command),
            _ => None,
        });
        Some(commands.collect())
    }

    #[tokio::test]
    async fn the_trash_is_emptied_from_its_banner() {
        let mut app = in_trash(Palette::DARK);
        let empty = |app: &App| click(app, "Empty Trash…");
        assert_eq!(empty(&app), Some(vec![Command::EmptyTrash]));
        let _ = app.update(Message::TrashEmpty(true));
        assert_eq!(empty(&app), Some(Vec::new()), "nothing is in it");
        assert_eq!(empty(&demo(Palette::DARK)), None, "only the trash has it");
    }

    #[tokio::test]
    async fn the_banner_restores_what_is_selected() {
        let mut app = in_trash(Palette::DARK);
        let restore = |app: &App| click(app, "Restore Selected");
        assert_eq!(restore(&app), Some(Vec::new()), "nothing is selected");
        app.tab_mut().folder.select_all();
        assert_eq!(restore(&app), Some(vec![Command::Restore]));
    }

    #[tokio::test]
    async fn no_banner_is_in_the_way_of_choosing_files() {
        let mut app = in_trash(Palette::DARK);
        let (chooser, _) = App::choosing(crate::chooser::Ask::default());
        app.choosing = chooser.choosing;
        assert_eq!(click(&app, "Empty Trash…"), None);
    }
}
