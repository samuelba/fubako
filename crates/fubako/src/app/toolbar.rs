//! The buttons around the path, above the files.

use fubako_ui::icon::Icon;
use fubako_ui::{space, widget};
use iced::widget::{Row, row};
use iced::{Alignment, Element, Padding};

use super::keys::Command;
use super::menu::contents::is_real;
use super::{App, Message, pathbar};
use crate::storage::settings::Tool;
use crate::storage::views::Mode;

/// Where the path would get less, the buttons in [`SPARE`] are left to their keys.
const ROOM_FOR_PATH: f32 = 280.0;
/// What is rarely needed in a narrow window, and never in a dialog for another program. The first
/// one goes first.
const SPARE: [Tool; 3] = [Tool::Terminal, Tool::NewTab, Tool::Panes];
/// Back, forward, up and the menu are always there.
const FIXED: usize = 4;

impl Tool {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Sidebar => "Sidebar",
            Self::NewTab => "New tab",
            Self::Terminal => "Open in Terminal",
            Self::Search => "Search",
            Self::Icons => "Icons",
            Self::List => "List",
            Self::Panes => "Second pane",
            Self::Preview => "Preview",
        }
    }

    pub(super) const fn icon(self) -> Icon {
        match self {
            Self::Sidebar => Icon::Sidebar,
            Self::NewTab => Icon::Plus,
            Self::Terminal => Icon::Terminal,
            Self::Search => Icon::Search,
            Self::Icons => Icon::Grid,
            Self::List => Icon::List,
            Self::Panes => Icon::DualPane,
            Self::Preview => Icon::Preview,
        }
    }

    const fn command(self) -> Command {
        match self {
            Self::Sidebar => Command::ToggleSidebar,
            Self::NewTab => Command::NewTab,
            Self::Terminal => Command::Terminal,
            Self::Search => Command::Search,
            Self::Icons => Command::Show(Mode::Grid),
            Self::List => Command::Show(Mode::List),
            Self::Panes => Command::TogglePanes,
            Self::Preview => Command::TogglePreview,
        }
    }
}

/// The width of so many buttons, each with the gap to what is beside it.
#[allow(clippy::cast_precision_loss)] // there are only a few
fn width_of(buttons: usize) -> f32 {
    buttons as f32 * (widget::CONTROL + space::XS)
}

impl App {
    /// The buttons that are shown in a toolbar of this width, in their order.
    fn tools(&self, width: f32) -> Vec<Tool> {
        let hidden = &self.settings.hidden_tools;
        let whole = self.choosing.is_none();
        let mut tools = Tool::ALL.to_vec();
        tools.retain(|tool| !hidden.contains(tool) && (whole || !SPARE.contains(tool)));
        for spare in SPARE {
            let path = width - 2.0 * space::S - width_of(FIXED + tools.len());
            if path >= ROOM_FOR_PATH {
                break;
            }
            tools.retain(|tool| *tool != spare);
        }
        tools
    }

    pub(super) fn toolbar(&self, width: f32) -> Element<'_, Message> {
        let tab = self.tab();
        let searching = tab.search().is_some();
        let up = tab.location().parent().is_some();
        let go = |icon, label, command, possible: bool| {
            let label = self.bindings.label(label, command);
            let message = possible.then_some(Message::Command(command));
            widget::icon_button(icon, label, self.palette, false, message)
        };
        let (before, after): (Vec<_>, Vec<_>) = self
            .tools(width)
            .into_iter()
            .partition(|tool| *tool == Tool::Sidebar);
        let buttons = |tools: Vec<Tool>| {
            let buttons = tools.into_iter().map(|tool| self.tool_button(tool));
            Row::with_children(buttons).spacing(space::XS)
        };
        let menu = self.bindings.label("Menu", Command::Menu);
        let menu = widget::icon_button(
            Icon::Menu,
            menu,
            self.palette,
            false,
            Some(Message::MainMenu),
        );
        row![
            (!before.is_empty()).then(|| buttons(before)),
            go(
                Icon::Back,
                "Back",
                Command::Back,
                tab.can_go_back() || searching
            ),
            go(
                Icon::Forward,
                "Forward",
                Command::Forward,
                tab.can_go_forward()
            ),
            go(Icon::Up, "Up", Command::Up, up),
            self.path_bar(),
            (!after.is_empty()).then(|| buttons(after)),
            menu,
        ]
        .spacing(space::XS)
        .padding(space::S)
        .align_y(Alignment::Center)
        .into()
    }

    fn tool_button(&self, tool: Tool) -> Element<'_, Message> {
        let label = self.bindings.label(tool.name(), tool.command());
        let (active, message) = (self.is_on(tool), self.pressed(tool));
        widget::icon_button(tool.icon(), label, self.palette, active, message)
    }

    fn is_on(&self, tool: Tool) -> bool {
        let tab = self.tab();
        match tool {
            Tool::Sidebar => self.settings.sidebar,
            Tool::Search => tab.search().is_some(),
            Tool::Icons => tab.folder.view.mode == Mode::Grid,
            Tool::List => tab.folder.view.mode == Mode::List,
            Tool::Panes => self.other.is_some(),
            Tool::Preview => self.settings.preview,
            Tool::NewTab | Tool::Terminal => false,
        }
    }

    /// What the button does, if it can do anything now.
    fn pressed(&self, tool: Tool) -> Option<Message> {
        let (tab, command) = (self.tab(), tool.command());
        match tool {
            Tool::Search if tab.search().is_some() => Some(Message::SearchEnds),
            // Its key may mean a selected folder, but the button is beside the path.
            Tool::Terminal => {
                let here = tab.location();
                is_real(here).then(|| Message::At(here.clone(), command))
            }
            _ => Some(Message::Command(command)),
        }
    }

    /// The place right under the path bar.
    pub(super) fn under_path(&self, width: f32) -> Padding {
        let tools = self.tools(width);
        let before = tools.iter().filter(|tool| **tool == Tool::Sidebar).count();
        // The menu is after the path, the other three are before it.
        Padding {
            top: space::S + pathbar::HEIGHT + 4.0,
            left: space::S + width_of(FIXED - 1 + before),
            right: space::S + width_of(tools.len() - before + 1),
            bottom: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use fubako_core::Location;
    use fubako_ui::Palette;

    use super::*;
    use crate::app::folder::Pick;
    use crate::app::preview::{demo, in_trash};
    use crate::chooser::Ask;

    fn without(hidden: &[Tool]) -> Vec<Tool> {
        let all = Tool::ALL.into_iter();
        all.filter(|tool| !hidden.contains(tool)).collect()
    }

    #[tokio::test]
    async fn a_narrow_window_leaves_the_path_its_room() {
        let app = demo(Palette::DARK);
        assert_eq!(app.tools(1180.0), Tool::ALL);
        assert_eq!(app.tools(752.0), Tool::ALL);
        assert_eq!(app.tools(751.0), without(&SPARE[..1]));
        assert_eq!(app.tools(713.0), without(&SPARE[..2]));
        assert_eq!(app.tools(560.0), without(&SPARE));
    }

    #[tokio::test]
    async fn hidden_buttons_make_room_for_others() {
        let mut app = demo(Palette::DARK);
        let hidden = [Tool::Icons, Tool::List];
        app.settings.hidden_tools = hidden.into();
        assert_eq!(app.tools(700.0), without(&hidden));
        app.settings.hidden_tools = Tool::ALL.into();
        assert!(app.tools(1180.0).is_empty());
        let _ = app.toolbar(1180.0);
    }

    #[tokio::test]
    async fn dialogs_for_other_programs_have_no_spare_buttons() {
        let (app, _) = App::choosing(Ask::default());
        assert_eq!(app.tools(1180.0), without(&SPARE));
    }

    #[tokio::test]
    async fn the_completions_are_as_wide_as_the_path() {
        let mut app = demo(Palette::DARK);
        let place = app.under_path(1180.0);
        assert_eq!((place.left, place.right), (160.0, 312.0));
        app.settings.hidden_tools = [Tool::Sidebar, Tool::Search].into();
        let place = app.under_path(1180.0);
        assert_eq!((place.left, place.right), (122.0, 274.0));
    }

    #[tokio::test]
    async fn the_terminal_opens_in_the_folder_shown() {
        let mut app = demo(Palette::DARK);
        let here = Location::local("/srv/documents");
        for _ in 0..2 {
            let pressed = app.pressed(Tool::Terminal);
            assert!(
                matches!(pressed, Some(Message::At(folder, Command::Terminal)) if folder == here)
            );
            // Also when a folder in it is selected.
            app.tab_mut().folder.pick(0, Pick::Only);
            assert!(app.tab().folder.selection()[0].is_folder());
        }
        assert!(in_trash(Palette::DARK).pressed(Tool::Terminal).is_none());
    }
}
