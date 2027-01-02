//! What can be asked of the window, and by which keys.

pub mod bindings;
pub mod chord;

use iced::keyboard::Modifiers;

use super::geometry::Step;
use crate::storage::views::Mode;

/// Something to ask of the window by key, menu or button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Back,
    Forward,
    Up,
    Home,
    Reload,
    EditPath,
    /// Looks for files in the folder and below.
    Search,
    /// Looks for files on all of this computer.
    SearchEverywhere,
    NewTab,
    CloseTab,
    ReopenTab,
    NextTab,
    PreviousTab,
    /// The tab with this number, from 0.
    Tab(usize),
    NewWindow,
    /// Opens the main menu.
    Menu,
    Settings,
    Quit,
    Fullscreen,
    ToggleHidden,
    ToggleSidebar,
    TogglePreview,
    /// Opens a second pane, or closes the one not in use.
    TogglePanes,
    SwitchPane,
    /// Copies the selected files to the folder in the other pane.
    CopyAcross,
    MoveAcross,
    /// Asks for the folder to copy the selected files to.
    CopyTo,
    MoveTo,
    Show(Mode),
    Zoom(isize),
    ZoomReset,
    SelectAll,
    InvertSelection,
    Open,
    OpenInTab,
    /// Runs the selected file.
    Run,
    RunInTerminal,
    /// Opens the selected script as the text it is.
    OpenInEditor,
    Bookmark,
    Copy,
    Cut,
    Paste,
    MakeLink,
    /// Puts the selected files before the others of their folder, or back among them.
    Pin,
    /// Adds the selected files to the favorites, or takes them out.
    Favorite,
    Trash,
    /// Removes for good.
    Delete,
    Rename,
    NewFolder,
    Undo,
    Redo,
    /// Asks for the program to open the selected files in.
    OpenWith,
    CopyPath,
    Duplicate,
    Compress,
    ExtractHere,
    ExtractTo,
    /// Opens a terminal in the folder.
    Terminal,
    AsRoot,
    Properties,
    /// Puts files in the trash back where they were.
    Restore,
    /// Asks for the folder to put files in the trash into.
    RestoreTo,
    EmptyTrash,
    Step(Step, bool),
    Escape,
}

/// The text a key types, unless it is part of a shortcut.
pub fn typed(text: Option<&str>, modifiers: Modifiers) -> Option<&str> {
    let shortcut = modifiers.control() || modifiers.alt() || modifiers.logo();
    text.filter(|text| !shortcut && !text.is_empty() && !text.contains(char::is_control))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_type_nothing() {
        assert_eq!(typed(Some("a"), Modifiers::empty()), Some("a"));
        assert_eq!(typed(Some("A"), Modifiers::SHIFT), Some("A"));
        assert_eq!(typed(Some("a"), Modifiers::CTRL), None);
        assert_eq!(typed(Some("\u{8}"), Modifiers::empty()), None);
        assert_eq!(typed(None, Modifiers::empty()), None);
    }
}
