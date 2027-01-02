//! Which keys give which command: the usual ones, after Nemo wherever it has a key for it, and
//! the user's own in their place.

use std::collections::BTreeMap;

use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};

use super::super::geometry::Step;
use super::Command;
use super::chord::{Chord, Stroke};
use crate::storage::views::Mode;

/// The user's own keys, as they are kept: chords by the name of a command.
pub type Own = BTreeMap<String, Vec<String>>;

/// A command that keys can be chosen for.
#[derive(Debug)]
pub struct Shortcut {
    pub command: Command,
    /// What it is called in the settings file. This must not change.
    pub name: &'static str,
    pub label: &'static str,
    usual: &'static [&'static str],
}

impl Shortcut {
    const fn new(
        command: Command,
        name: &'static str,
        label: &'static str,
        usual: &'static [&'static str],
    ) -> Self {
        Self {
            command,
            name,
            label,
            usual,
        }
    }

    pub fn usual(&self) -> impl Iterator<Item = Chord> {
        self.usual.iter().filter_map(|text| Chord::read(text))
    }

    pub fn all() -> impl Iterator<Item = &'static Self> {
        GROUPS.iter().flat_map(|(_, shortcuts)| shortcuts.iter())
    }

    pub fn of(command: Command) -> Option<&'static Self> {
        Self::all().find(|shortcut| shortcut.command == command)
    }
}

type Group = (&'static str, &'static [Shortcut]);

pub const GROUPS: &[Group] = &[
    (
        "Folders",
        &[
            Shortcut::new(Command::Back, "back", "Back", &["Alt+Left"]),
            Shortcut::new(Command::Forward, "forward", "Forward", &["Alt+Right"]),
            Shortcut::new(Command::Up, "up", "Up", &["Alt+Up", "Backspace"]),
            Shortcut::new(Command::Home, "home", "Home", &["Alt+Home"]),
            Shortcut::new(Command::Reload, "reload", "Reload", &["F5", "Ctrl+R"]),
            Shortcut::new(Command::EditPath, "path", "Type a Path", &["Ctrl+L"]),
            Shortcut::new(Command::Search, "search", "Search", &["Ctrl+F"]),
            Shortcut::new(
                Command::SearchEverywhere,
                "search-everywhere",
                "Search Everywhere",
                &["Ctrl+Shift+F"],
            ),
            Shortcut::new(
                Command::Bookmark,
                "bookmark",
                "Bookmark This Folder",
                &["Ctrl+D"],
            ),
            Shortcut::new(
                Command::NewFolder,
                "new-folder",
                "New Folder",
                &["Ctrl+Shift+N"],
            ),
            Shortcut::new(Command::Terminal, "terminal", "Open in Terminal", &["F4"]),
            Shortcut::new(Command::AsRoot, "as-root", "Open as Root", &[]),
            Shortcut::new(Command::EmptyTrash, "empty-trash", "Empty Trash", &[]),
        ],
    ),
    (
        "Files",
        &[
            Shortcut::new(
                Command::Open,
                "open",
                "Open",
                &["Enter", "Ctrl+O", "Alt+Down"],
            ),
            Shortcut::new(
                Command::OpenInTab,
                "open-in-tab",
                "Open in New Tab",
                &["Ctrl+Enter"],
            ),
            Shortcut::new(Command::OpenWith, "open-with", "Open With", &[]),
            Shortcut::new(Command::Run, "run", "Run", &[]),
            Shortcut::new(
                Command::RunInTerminal,
                "run-in-terminal",
                "Run in Terminal",
                &[],
            ),
            Shortcut::new(
                Command::OpenInEditor,
                "open-in-editor",
                "Open in Editor",
                &[],
            ),
            Shortcut::new(Command::Cut, "cut", "Cut", &["Ctrl+X"]),
            Shortcut::new(Command::Copy, "copy", "Copy", &["Ctrl+C"]),
            Shortcut::new(Command::Paste, "paste", "Paste", &["Ctrl+V"]),
            Shortcut::new(
                Command::CopyPath,
                "copy-path",
                "Copy Path",
                &["Ctrl+Shift+C"],
            ),
            Shortcut::new(Command::CopyTo, "copy-to", "Copy To", &[]),
            Shortcut::new(Command::MoveTo, "move-to", "Move To", &[]),
            Shortcut::new(Command::Rename, "rename", "Rename", &["F2"]),
            Shortcut::new(Command::Duplicate, "duplicate", "Duplicate", &[]),
            Shortcut::new(Command::MakeLink, "make-link", "Make Link", &["Ctrl+M"]),
            Shortcut::new(Command::Pin, "pin", "Pin to Top or Unpin", &[]),
            Shortcut::new(
                Command::Favorite,
                "favorite",
                "Add to Favorites or Remove",
                &[],
            ),
            Shortcut::new(Command::Trash, "trash", "Move to Trash", &["Del"]),
            Shortcut::new(Command::Delete, "delete", "Delete for Good", &["Shift+Del"]),
            Shortcut::new(Command::Restore, "restore", "Restore from Trash", &[]),
            Shortcut::new(
                Command::RestoreTo,
                "restore-to",
                "Restore from Trash To",
                &[],
            ),
            Shortcut::new(Command::Compress, "compress", "Compress", &[]),
            Shortcut::new(Command::ExtractHere, "extract-here", "Extract Here", &[]),
            Shortcut::new(Command::ExtractTo, "extract-to", "Extract To", &[]),
            Shortcut::new(
                Command::Properties,
                "properties",
                "Properties",
                &["Alt+Enter"],
            ),
            Shortcut::new(Command::SelectAll, "select-all", "Select All", &["Ctrl+A"]),
            Shortcut::new(
                Command::InvertSelection,
                "invert-selection",
                "Invert Selection",
                &["Ctrl+Shift+I"],
            ),
            Shortcut::new(Command::Undo, "undo", "Undo", &["Ctrl+Z"]),
            Shortcut::new(Command::Redo, "redo", "Redo", &["Ctrl+Y", "Ctrl+Shift+Z"]),
        ],
    ),
    (
        "Tabs and Panes",
        &[
            Shortcut::new(Command::NewTab, "new-tab", "New Tab", &["Ctrl+T"]),
            Shortcut::new(Command::CloseTab, "close-tab", "Close Tab", &["Ctrl+W"]),
            Shortcut::new(
                Command::ReopenTab,
                "reopen-tab",
                "Open Closed Tab",
                &["Ctrl+Shift+T"],
            ),
            Shortcut::new(
                Command::NextTab,
                "next-tab",
                "Next Tab",
                &["Ctrl+Tab", "Ctrl+PageDown"],
            ),
            Shortcut::new(
                Command::PreviousTab,
                "previous-tab",
                "Previous Tab",
                &["Ctrl+Shift+Tab", "Ctrl+PageUp"],
            ),
            Shortcut::new(Command::TogglePanes, "second-pane", "Second Pane", &["F3"]),
            Shortcut::new(
                Command::SwitchPane,
                "other-pane",
                "Go to Other Pane",
                &["F6"],
            ),
            Shortcut::new(
                Command::CopyAcross,
                "copy-across",
                "Copy to Other Pane",
                &[],
            ),
            Shortcut::new(
                Command::MoveAcross,
                "move-across",
                "Move to Other Pane",
                &[],
            ),
        ],
    ),
    (
        "View",
        &[
            Shortcut::new(Command::TogglePreview, "preview", "Preview", &["Space"]),
            Shortcut::new(Command::ToggleSidebar, "sidebar", "Sidebar", &["F9"]),
            Shortcut::new(
                Command::ToggleHidden,
                "hidden-files",
                "Hidden Files",
                &["Ctrl+H"],
            ),
            Shortcut::new(Command::Show(Mode::Grid), "icons", "Icons", &["Ctrl+1"]),
            Shortcut::new(Command::Show(Mode::List), "list", "List", &["Ctrl+2"]),
            Shortcut::new(Command::Zoom(1), "larger", "Larger", &["Ctrl++", "Ctrl+="]),
            Shortcut::new(Command::Zoom(-1), "smaller", "Smaller", &["Ctrl+-"]),
            Shortcut::new(Command::ZoomReset, "usual-size", "Usual Size", &["Ctrl+0"]),
        ],
    ),
    (
        "Window",
        &[
            Shortcut::new(Command::NewWindow, "new-window", "New Window", &["Ctrl+N"]),
            Shortcut::new(Command::Fullscreen, "full-screen", "Full Screen", &["F11"]),
            Shortcut::new(Command::Menu, "menu", "Main Menu", &["F10"]),
            Shortcut::new(Command::Settings, "settings", "Settings", &["Ctrl+,"]),
            Shortcut::new(Command::Quit, "quit", "Close Window", &["Ctrl+Q"]),
        ],
    ),
];

/// The command of keys that always do the same.
fn fixed(chord: Chord) -> Option<Command> {
    let Chord {
        control,
        alt,
        shift,
        stroke,
    } = chord;
    match stroke {
        Stroke::Named(named) if !control && !alt => {
            step(named).map(|step| Command::Step(step, shift))
        }
        Stroke::Letter(letter) if alt && !control && !shift => {
            let number = letter.to_digit(10).filter(|number| *number > 0)?;
            Some(Command::Tab(number as usize - 1))
        }
        _ => None,
    }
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

/// Why these keys cannot be chosen for a command.
pub fn objection(chord: Chord) -> Option<String> {
    let bare = !chord.control && !chord.alt;
    let always = match (fixed(chord), chord.stroke) {
        (Some(Command::Tab(_)), _) => "goes to a tab",
        (Some(_), _) => "moves through the files",
        (None, Stroke::Letter(_)) if bare => {
            return Some(format!(
                "{chord} finds files by name. It needs Ctrl or Alt."
            ));
        }
        (None, Stroke::Named(Named::Tab)) if bare => "goes from field to field",
        (None, Stroke::Named(Named::F10)) if bare && chord.shift => "opens the context menu",
        _ => return None,
    };
    Some(format!("{chord} always {always}."))
}

/// The keys of every command.
#[derive(Debug, Clone)]
pub struct Bindings(Vec<(Chord, Command)>);

impl Bindings {
    /// The user's `own` keys, and the usual ones of the other commands as far as they are free.
    pub fn new(own: &Own) -> Self {
        let (mut chosen, mut usual) = (Vec::new(), Vec::new());
        for shortcut in Shortcut::all() {
            match own.get(shortcut.name) {
                Some(chords) => {
                    let chords = chords.iter().filter_map(|text| Chord::read(text));
                    let chords = chords.filter(|chord| objection(*chord).is_none());
                    chosen.extend(chords.map(|chord| (chord, shortcut.command)));
                }
                None => usual.extend(shortcut.usual().map(|chord| (chord, shortcut.command))),
            }
        }
        let mut all: Vec<(Chord, Command)> = Vec::new();
        for (chord, command) in chosen.into_iter().chain(usual) {
            if !all.iter().any(|(taken, _)| *taken == chord) {
                all.push((chord, command));
            }
        }
        Self(all)
    }

    /// The command of a key pressed while no text is being edited.
    pub fn pressed(&self, key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Command> {
        let bare = !modifiers.control() && !modifiers.alt() && !modifiers.logo();
        if *key == Key::Named(Named::Escape) && bare {
            return Some(Command::Escape);
        }
        let chord = Chord::of(key, physical, modifiers)?;
        fixed(chord).or_else(|| self.command(chord))
    }

    pub fn command(&self, chord: Chord) -> Option<Command> {
        let found = self.0.iter().find(|(it, _)| *it == chord);
        found.map(|(_, command)| *command)
    }

    pub fn of(&self, command: Command) -> impl Iterator<Item = Chord> {
        let own = self.0.iter().filter(move |(_, it)| *it == command);
        own.map(|(chord, _)| *chord)
    }

    /// The keys to show beside a command.
    pub fn hint(&self, command: Command) -> Option<String> {
        self.of(command).next().map(|chord| chord.to_string())
    }

    /// `label` with the keys of the command it is for.
    pub fn label(&self, label: &str, command: Command) -> String {
        match self.hint(command) {
            Some(keys) => format!("{label} ({keys})"),
            None => label.to_owned(),
        }
    }
}

/// `own` after `command` got exactly these keys, which others lose.
pub fn given(own: &Own, command: Command, chords: &[Chord]) -> Own {
    let mut own = own.clone();
    let Some(shortcut) = Shortcut::of(command) else {
        return own;
    };
    for texts in own.values_mut() {
        texts.retain(|text| Chord::read(text).is_none_or(|it| !chords.contains(&it)));
    }
    let texts = chords.iter().map(ToString::to_string).collect();
    own.insert(shortcut.name.to_owned(), texts);
    for shortcut in Shortcut::all() {
        let is_usual = |texts: &Vec<String>| {
            texts.len() == shortcut.usual.len()
                && shortcut
                    .usual
                    .iter()
                    .all(|it| texts.iter().any(|text| text == it))
        };
        if own.get(shortcut.name).is_some_and(is_usual) {
            own.remove(shortcut.name);
        }
    }
    own
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Code;

    use super::*;

    const ANY: Physical = Physical::Code(Code::KeyA);

    fn usual() -> Bindings {
        Bindings::new(&Own::new())
    }

    fn chord(text: &str) -> Chord {
        Chord::read(text).unwrap()
    }

    #[test]
    fn every_command_has_a_name_and_keys_of_its_own() {
        let mut count = 0;
        for shortcut in Shortcut::all() {
            assert_eq!(
                shortcut.usual().count(),
                shortcut.usual.len(),
                "{shortcut:?}"
            );
            for chord in shortcut.usual() {
                assert_eq!(objection(chord), None);
                assert_eq!(usual().command(chord), Some(shortcut.command), "{chord}");
            }
            assert_eq!(Shortcut::of(shortcut.command).unwrap().name, shortcut.name);
            count += 1;
        }
        let names: std::collections::HashSet<_> = Shortcut::all().map(|it| it.name).collect();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn shift_extends_the_selection() {
        let down = Key::Named(Named::ArrowDown);
        let pressed = |modifiers| usual().pressed(&down, ANY, modifiers);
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
        let pressed = |key| usual().pressed(key, ANY, Modifiers::ALT);
        assert_eq!(pressed(&three), Some(Command::Tab(2)));
        assert_eq!(pressed(&Key::Character("0".into())), None);
    }

    #[test]
    fn keys_that_mean_something_else_are_refused() {
        for text in [
            "A",
            "Shift+A",
            "/",
            "Down",
            "Shift+End",
            "Alt+3",
            "Tab",
            "Shift+F10",
        ] {
            assert!(objection(chord(text)).is_some(), "{text}");
        }
        for text in ["Space", "F10", "Ctrl+Down", "Alt+0", "Ctrl+A", "Insert"] {
            assert_eq!(objection(chord(text)), None, "{text}");
        }
    }

    #[test]
    fn own_keys_go_before_the_usual_ones() {
        let own = given(
            &Own::new(),
            Command::Terminal,
            &[chord("F7"), chord("Ctrl+T")],
        );
        let bindings = Bindings::new(&own);
        assert_eq!(bindings.command(chord("Ctrl+T")), Some(Command::Terminal));
        assert_eq!(bindings.command(chord("F7")), Some(Command::Terminal));
        assert_eq!(bindings.hint(Command::NewTab), None);
        assert_eq!(bindings.label("New tab", Command::NewTab), "New tab");
        assert_eq!(bindings.label("Up", Command::Up), "Up (Alt+Up)");

        let own = given(&own, Command::NewTab, &[chord("Ctrl+T")]);
        assert_eq!(own["terminal"], ["F7"], "it lost them");
        assert!(!own.contains_key("new-tab"), "these are the usual ones");
        let own = given(&own, Command::Terminal, &[chord("F4")]);
        assert_eq!(own, Own::new());
        let none = given(&own, Command::Trash, &[]);
        assert_eq!(Bindings::new(&none).command(chord("Del")), None);
    }

    #[test]
    fn what_cannot_be_read_in_the_file_is_left_out() {
        let own = Own::from([
            ("unknown".to_owned(), vec!["Ctrl+T".to_owned()]),
            (
                "rename".to_owned(),
                ["nonsense", "a", "Down", "F7"].map(str::to_owned).into(),
            ),
        ]);
        let bindings = Bindings::new(&own);
        let rename: Vec<_> = bindings.of(Command::Rename).collect();
        assert_eq!(rename, [chord("F7")]);
        assert_eq!(bindings.command(chord("Ctrl+T")), Some(Command::NewTab));
    }
}
