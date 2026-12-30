//! What keys do, after Nemo wherever it has a key for it.

use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};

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
    NewTab,
    CloseTab,
    ReopenTab,
    NextTab,
    PreviousTab,
    /// The tab with this number, from 0.
    Tab(usize),
    NewWindow,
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
    Show(Mode),
    Zoom(isize),
    ZoomReset,
    SelectAll,
    InvertSelection,
    Open,
    OpenInTab,
    Bookmark,
    Copy,
    Cut,
    Paste,
    MakeLink,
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
    EmptyTrash,
    Step(Step, bool),
    Escape,
}

/// The command of a key pressed while no text is being edited.
pub fn command(key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Command> {
    let (control, alt, shift) = (modifiers.control(), modifiers.alt(), modifiers.shift());
    if modifiers.logo() {
        return None;
    }
    if let Key::Named(named) = key {
        return match (control, alt) {
            (false, false) => plain(*named, shift),
            (true, false) => with_control(*named, shift),
            (false, true) => with_alt(*named),
            (true, true) => None,
        };
    }
    let letter = key.to_latin(physical)?.to_ascii_lowercase();
    match (control, alt, shift) {
        (true, false, false) => Some(match letter {
            'l' => Command::EditPath,
            'f' => Command::Search,
            'r' => Command::Reload,
            't' => Command::NewTab,
            'w' => Command::CloseTab,
            'n' => Command::NewWindow,
            ',' => Command::Settings,
            'q' => Command::Quit,
            'h' => Command::ToggleHidden,
            'd' => Command::Bookmark,
            'a' => Command::SelectAll,
            'c' => Command::Copy,
            'x' => Command::Cut,
            'v' => Command::Paste,
            'm' => Command::MakeLink,
            'z' => Command::Undo,
            'y' => Command::Redo,
            'o' => Command::Open,
            '1' => Command::Show(Mode::Grid),
            '2' => Command::Show(Mode::List),
            '0' => Command::ZoomReset,
            '+' | '=' => Command::Zoom(1),
            '-' => Command::Zoom(-1),
            _ => return None,
        }),
        (true, false, true) => Some(match letter {
            'i' => Command::InvertSelection,
            't' => Command::ReopenTab,
            'n' => Command::NewFolder,
            'c' => Command::CopyPath,
            'z' => Command::Redo,
            '+' | '=' | '*' => Command::Zoom(1),
            _ => return None,
        }),
        (false, true, false) => {
            let number = letter.to_digit(10).filter(|number| *number > 0)?;
            Some(Command::Tab(number as usize - 1))
        }
        _ => None,
    }
}

fn plain(key: Named, shift: bool) -> Option<Command> {
    if let Some(step) = step(key) {
        return Some(Command::Step(step, shift));
    }
    Some(match key {
        Named::Enter => Command::Open,
        Named::Escape => Command::Escape,
        Named::Backspace => Command::Up,
        Named::Delete if shift => Command::Delete,
        Named::Delete => Command::Trash,
        Named::F2 => Command::Rename,
        Named::F3 => Command::TogglePanes,
        Named::F4 => Command::Terminal,
        Named::F5 => Command::Reload,
        Named::F6 => Command::SwitchPane,
        Named::F9 => Command::ToggleSidebar,
        Named::F11 => Command::Fullscreen,
        _ => return None,
    })
}

fn step(key: Named) -> Option<Step> {
    Some(match key {
        Named::ArrowLeft => Step::Left,
        Named::ArrowRight => Step::Right,
        Named::ArrowUp => Step::Up,
        Named::ArrowDown => Step::Down,
        Named::PageUp => Step::PageUp,
        Named::PageDown => Step::PageDown,
        Named::Home => Step::First,
        Named::End => Step::Last,
        _ => return None,
    })
}

fn with_control(key: Named, shift: bool) -> Option<Command> {
    Some(match key {
        Named::PageUp => Command::PreviousTab,
        Named::Tab if shift => Command::PreviousTab,
        Named::PageDown | Named::Tab => Command::NextTab,
        Named::Enter => Command::OpenInTab,
        _ => return None,
    })
}

fn with_alt(key: Named) -> Option<Command> {
    Some(match key {
        Named::ArrowLeft => Command::Back,
        Named::ArrowRight => Command::Forward,
        Named::ArrowUp => Command::Up,
        Named::ArrowDown => Command::Open,
        Named::Home => Command::Home,
        Named::Enter => Command::Properties,
        _ => return None,
    })
}

/// The text a key types, unless it is part of a shortcut.
pub fn typed(text: Option<&str>, modifiers: Modifiers) -> Option<&str> {
    let shortcut = modifiers.control() || modifiers.alt() || modifiers.logo();
    text.filter(|text| !shortcut && !text.is_empty() && !text.contains(char::is_control))
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Code;

    use super::*;

    const ANY: Physical = Physical::Code(Code::KeyA);

    #[test]
    fn letters_work_on_any_layout() {
        let l = |letter: &str, code| {
            let key = Key::Character(letter.into());
            command(&key, Physical::Code(code), Modifiers::CTRL)
        };
        assert_eq!(l("l", Code::KeyL), Some(Command::EditPath));
        assert_eq!(l("д", Code::KeyL), Some(Command::EditPath));
        assert_eq!(l("j", Code::KeyJ), None);
    }

    #[test]
    fn shift_extends_the_selection() {
        let down = Key::Named(Named::ArrowDown);
        let pressed = |modifiers| command(&down, ANY, modifiers);
        assert_eq!(
            pressed(Modifiers::empty()),
            Some(Command::Step(Step::Down, false))
        );
        assert_eq!(
            pressed(Modifiers::SHIFT),
            Some(Command::Step(Step::Down, true))
        );
        assert_eq!(pressed(Modifiers::ALT), Some(Command::Open));
        assert_eq!(pressed(Modifiers::LOGO), None);
    }

    #[test]
    fn tabs_have_numbers() {
        let three = Key::Character("3".into());
        assert_eq!(command(&three, ANY, Modifiers::ALT), Some(Command::Tab(2)));
        let zero = Key::Character("0".into());
        assert_eq!(command(&zero, ANY, Modifiers::ALT), None);
    }

    #[test]
    fn shortcuts_type_nothing() {
        assert_eq!(typed(Some("a"), Modifiers::empty()), Some("a"));
        assert_eq!(typed(Some("A"), Modifiers::SHIFT), Some("A"));
        assert_eq!(typed(Some("a"), Modifiers::CTRL), None);
        assert_eq!(typed(Some("\u{8}"), Modifiers::empty()), None);
        assert_eq!(typed(None, Modifiers::empty()), None);
    }
}
