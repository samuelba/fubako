//! The keys of the commands: how they are chosen, and how that looks.

use fubako_ui::icon::Icon;
use fubako_ui::{radius, space, widget};
use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};
use iced::widget::{Column, Row, button, column, container, row, scrollable, text};
use iced::{Alignment, Background, Border, Element, Length, Padding};

use super::view::Look;
use super::{Edit as Setting, Panel};
use crate::app::keys::Command;
use crate::app::keys::bindings::{Bindings, GROUPS, Own, Shortcut, given, objection};
use crate::app::keys::chord::Chord;
use crate::app::{App, Message, style};

/// So that the whole section is as high as the others.
const LIST: f32 = 270.0;

#[derive(Debug, Clone, Copy)]
pub enum Edit {
    /// Waits for keys to add to those of a command.
    Record(Command),
    /// Takes the keys that were pressed from the command that has them.
    Take,
    Stop,
    Remove(Command, Chord),
    Reset(Command),
    ResetAll,
}

/// The command that gets the keys pressed next.
#[derive(Debug)]
pub struct Recording {
    command: Command,
    problem: Option<Problem>,
}

#[derive(Debug, PartialEq, Eq)]
enum Problem {
    Words(String),
    /// Another command has these keys.
    Taken(Chord, Command),
}

/// Whether other keys are to follow this one.
fn is_modifier(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            Named::Alt
                | Named::AltGraph
                | Named::CapsLock
                | Named::Control
                | Named::Fn
                | Named::FnLock
                | Named::Hyper
                | Named::Meta
                | Named::NumLock
                | Named::ScrollLock
                | Named::Shift
                | Named::Super
                | Named::Symbol
                | Named::SymbolLock
        )
    )
}

impl App {
    /// Has the commands follow the keys in the settings.
    pub(super) fn rebind(&mut self) {
        self.bindings = Bindings::new(&self.settings.shortcuts);
    }

    pub(super) fn change_shortcut(&mut self, edit: Edit) {
        let recording = self.panel().and_then(|panel| panel.recording.take());
        match edit {
            Edit::Record(command) => self.record(command, None),
            Edit::Take => {
                if let Some(recording) = recording
                    && let Some(Problem::Taken(chord, _)) = recording.problem
                {
                    self.add_keys(recording.command, chord);
                }
            }
            Edit::Stop => {}
            Edit::Remove(command, chord) => {
                let rest = self.bindings.of(command).filter(|it| *it != chord);
                self.give_keys(command, &rest.collect::<Vec<_>>());
            }
            Edit::Reset(command) => {
                let usual = Shortcut::of(command).map(|it| it.usual().collect::<Vec<_>>());
                self.give_keys(command, &usual.unwrap_or_default());
            }
            Edit::ResetAll => {
                self.settings.change(|it| it.shortcuts = Own::new());
                self.rebind();
            }
        }
    }

    fn record(&mut self, command: Command, problem: Option<Problem>) {
        if let Some(panel) = self.panel() {
            panel.recording = Some(Recording { command, problem });
        }
    }

    fn give_keys(&mut self, command: Command, chords: &[Chord]) {
        self.settings
            .change(|it| it.shortcuts = given(&it.shortcuts, command, chords));
        self.rebind();
    }

    fn add_keys(&mut self, command: Command, chord: Chord) {
        let mut chords: Vec<_> = self.bindings.of(command).collect();
        if !chords.contains(&chord) {
            chords.push(chord);
            self.give_keys(command, &chords);
        }
    }

    /// Whether the settings wait for keys, which then do nothing else. Escape ends that.
    pub(in crate::app) fn takes_keys(&mut self, key: &Key) -> bool {
        let waits = self.panel().is_some_and(|panel| panel.recording.is_some());
        waits && self.confirm.is_none() && *key != Key::Named(Named::Escape)
    }

    /// Keys pressed while the settings wait for them.
    pub(in crate::app) fn take_keys(
        &mut self,
        key: &Key,
        physical: Physical,
        modifiers: Modifiers,
    ) {
        let recording = self.panel().and_then(|panel| panel.recording.as_ref());
        let Some(command) = recording.map(|recording| recording.command) else {
            return;
        };
        if is_modifier(key) {
            return;
        }
        let problem = match Chord::of(key, physical, modifiers) {
            None if modifiers.logo() => {
                Problem::Words("Keys with Super are for the desktop.".to_owned())
            }
            None => Problem::Words("This key cannot be used.".to_owned()),
            Some(chord) => match (objection(chord), self.bindings.command(chord)) {
                (Some(words), _) => Problem::Words(words),
                (None, Some(other)) if other != command => Problem::Taken(chord, other),
                _ => {
                    self.add_keys(command, chord);
                    return self.change_shortcut(Edit::Stop);
                }
            },
        };
        self.record(command, Some(problem));
    }

    pub(super) fn shortcut_settings<'a, F>(
        &'a self,
        panel: &'a Panel,
        look: Look<F>,
    ) -> Element<'a, Message>
    where
        F: Fn(Setting) -> Message + Copy + 'static,
    {
        let palette = look.palette;
        let groups = GROUPS.iter().map(|(name, shortcuts)| {
            let rows = shortcuts.iter().map(|shortcut| {
                let recording = panel.recording.as_ref();
                let recording = recording.filter(|it| it.command == shortcut.command);
                self.shortcut(shortcut, recording, look)
            });
            let title = container(text(*name).size(12).color(palette.muted));
            let title = title.padding(Padding::default().top(space::S).bottom(2));
            column![title, Column::with_children(rows)].into()
        });
        // The scrollbar is beside the buttons, not over them.
        let list = Column::with_children(groups).padding(Padding::default().right(space::M));
        let list = scrollable(list)
            .width(Length::Fill)
            .height(LIST)
            .direction(style::down())
            .style(style::scroller(palette));
        let reset = Setting::Shortcut(Edit::ResetAll);
        let reset = (!self.settings.shortcuts.is_empty()).then(|| (look.send)(reset));
        column![
            look.words(
                "Keys for commands",
                "The arrow keys, Esc, and Alt+1 to 9 for the tabs stay as they are."
            ),
            list,
            widget::secondary_button("Reset All", palette, reset),
        ]
        .spacing(space::S)
        .into()
    }

    /// A command with its keys, and buttons to change them.
    fn shortcut<'a, F>(
        &'a self,
        shortcut: &'static Shortcut,
        recording: Option<&'a Recording>,
        look: Look<F>,
    ) -> Element<'a, Message>
    where
        F: Fn(Setting) -> Message + Copy + 'static,
    {
        const HEIGHT: f32 = 30.0;
        let (palette, command) = (look.palette, shortcut.command);
        let send = move |edit| (look.send)(Setting::Shortcut(edit));
        let label = text(shortcut.label).size(13).width(Length::Fill);
        let mut line = row![label]
            .height(HEIGHT)
            .spacing(space::XS)
            .align_y(Alignment::Center);
        if let Some(recording) = recording {
            let wait = text("Press the keys").size(12).color(palette.accent_text);
            let stop = Some(send(Edit::Stop));
            let stop = widget::small_icon_button(Icon::Close, "Cancel (Esc)", palette, stop);
            let line = line.push(wait).push(stop);
            let Some(problem) = &recording.problem else {
                return line.into();
            };
            return column![line, problem.view(look)].into();
        }
        let keys: Vec<_> = self.bindings.of(command).collect();
        let chips = keys.iter().map(|chord| {
            let keys = chord.to_string();
            let color = widget::distinct(palette.text, &keys);
            let content = row![
                text(keys).size(12).color(color),
                style::icon(Icon::Close, 10.0, palette.muted),
            ]
            .spacing(space::XS)
            .align_y(Alignment::Center);
            let chip = button(content)
                .padding([2.0, space::S])
                .style(move |_, status| button::Style {
                    background: Some(Background::Color(match status {
                        button::Status::Hovered | button::Status::Pressed => palette.surface[2],
                        _ => palette.surface[1],
                    })),
                    border: Border {
                        color: palette.border,
                        width: 1.0,
                        radius: radius::CONTROL.into(),
                    },
                    ..button::Style::default()
                })
                .on_press(send(Edit::Remove(command, *chord)));
            widget::hint(chip.into(), "Remove", palette)
        });
        line = line.push(Row::with_children(chips).spacing(space::XS));
        let usual: Vec<_> = shortcut.usual().collect();
        if keys != usual {
            let usual: Vec<_> = usual.iter().map(ToString::to_string).collect();
            let words = match usual.as_slice() {
                [] => "Back to no keys".to_owned(),
                usual => format!("Back to {}", usual.join(", ")),
            };
            let reset = Some(send(Edit::Reset(command)));
            line = line.push(widget::small_icon_button(Icon::Undo, words, palette, reset));
        }
        let add = Some(send(Edit::Record(command)));
        line.push(widget::small_icon_button(
            Icon::Plus,
            "Add keys",
            palette,
            add,
        ))
        .into()
    }
}

impl Problem {
    fn view<'a, F>(&self, look: Look<F>) -> Element<'a, Message>
    where
        F: Fn(Setting) -> Message + Copy + 'static,
    {
        let (chord, other) = match self {
            Self::Words(words) => return look.error(words),
            Self::Taken(chord, other) => (chord, other),
        };
        let other = Shortcut::of(*other).map_or("another command", |it| it.label);
        let words = look.error(&format!("{chord} is for “{other}”."));
        let take = (look.send)(Setting::Shortcut(Edit::Take));
        let take = widget::secondary_button("Use It Here", look.palette, take);
        row![container(words).width(Length::Fill), take]
            .spacing(space::S)
            .align_y(Alignment::Center)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Code;

    use super::*;
    use crate::app::menu::Item;
    use crate::app::preview::demo;
    use crate::app::{Message, prompt};
    use fubako_ui::Palette;

    fn open() -> App {
        let mut app = demo(Palette::DARK);
        let _ = app.show_settings(super::super::Section::Shortcuts);
        app
    }

    fn edit(app: &mut App, edit: Edit) {
        let event = prompt::Event::Setting(Setting::Shortcut(edit));
        let _ = app.update(Message::Prompt(app.prompts, event));
    }

    fn press(app: &mut App, key: Key, code: Code, modifiers: Modifiers) {
        let _ = app.update(Message::Key(key, Physical::Code(code), modifiers, None));
    }

    fn letter(app: &mut App, letter: &str, code: Code, modifiers: Modifiers) {
        press(app, Key::Character(letter.into()), code, modifiers);
    }

    fn keys(app: &App, command: Command) -> Vec<String> {
        app.bindings.of(command).map(|it| it.to_string()).collect()
    }

    fn recording(app: &mut App) -> Option<&Recording> {
        app.panel().and_then(|panel| panel.recording.as_ref())
    }

    #[tokio::test]
    async fn keys_are_recorded_and_count_at_once() {
        let mut app = open();
        edit(&mut app, Edit::Record(Command::Duplicate));
        let control = Key::Named(Named::Control);
        press(&mut app, control, Code::ControlLeft, Modifiers::CTRL);
        assert!(recording(&mut app).unwrap().problem.is_none());
        letter(&mut app, "j", Code::KeyJ, Modifiers::CTRL);
        assert!(recording(&mut app).is_none());
        assert_eq!(keys(&app, Command::Duplicate), ["Ctrl+J"]);
        assert_eq!(app.settings.shortcuts["duplicate"], ["Ctrl+J"]);

        let _ = app.update(Message::Dismissed);
        edit(&mut app, Edit::Record(Command::Duplicate));
        let tabs = app.tabs.len();
        letter(&mut app, "t", Code::KeyT, Modifiers::CTRL);
        assert_eq!(app.tabs.len(), tabs + 1, "the dialog is closed");
    }

    #[tokio::test]
    async fn keys_of_another_command_are_taken_only_when_told() {
        let mut app = open();
        edit(&mut app, Edit::Record(Command::Terminal));
        letter(&mut app, "t", Code::KeyT, Modifiers::CTRL);
        let taken = Problem::Taken(Chord::read("Ctrl+T").unwrap(), Command::NewTab);
        assert_eq!(recording(&mut app).unwrap().problem, Some(taken));
        assert_eq!(keys(&app, Command::NewTab), ["Ctrl+T"]);
        edit(&mut app, Edit::Take);
        assert!(keys(&app, Command::NewTab).is_empty());
        assert_eq!(keys(&app, Command::Terminal), ["F4", "Ctrl+T"]);

        edit(&mut app, Edit::Reset(Command::NewTab));
        assert_eq!(keys(&app, Command::NewTab), ["Ctrl+T"]);
        assert_eq!(keys(&app, Command::Terminal), ["F4"]);
        assert!(app.settings.shortcuts.is_empty());
    }

    #[tokio::test]
    async fn keys_that_cannot_be_used_say_why_and_escape_ends_it() {
        let mut app = open();
        edit(&mut app, Edit::Record(Command::Terminal));
        for (key, modifiers) in [
            (Key::Character("a".into()), Modifiers::empty()),
            (Key::Character("a".into()), Modifiers::LOGO),
            (Key::Named(Named::ArrowDown), Modifiers::empty()),
            (Key::Named(Named::Tab), Modifiers::empty()),
            (Key::Named(Named::AudioVolumeUp), Modifiers::empty()),
        ] {
            press(&mut app, key, Code::KeyA, modifiers);
            let problem = &recording(&mut app).unwrap().problem;
            assert!(matches!(problem, Some(Problem::Words(_))));
        }
        let escape = || Key::Named(Named::Escape);
        press(&mut app, escape(), Code::Escape, Modifiers::empty());
        assert!(recording(&mut app).is_none() && app.prompt.is_some());
        assert!(app.settings.shortcuts.is_empty());
        press(&mut app, escape(), Code::Escape, Modifiers::empty());
        assert!(app.prompt.is_none());
    }

    #[tokio::test]
    async fn a_space_belongs_to_the_name_being_typed() {
        let mut app = demo(Palette::DARK);
        let space = |app: &mut App| {
            let (key, code) = (Key::Named(Named::Space), Physical::Code(Code::Space));
            let text = Some(" ".to_owned());
            let _ = app.update(Message::Key(key, code, Modifiers::empty(), text));
        };
        space(&mut app);
        assert!(app.settings.preview && app.typed.is_none());
        let _ = app.type_name("annual".to_owned());
        space(&mut app);
        assert!(app.settings.preview, "it stays as it is");
        assert_eq!(app.typed.as_ref().unwrap().text, "annual ");
    }

    #[tokio::test]
    async fn menus_show_the_keys_that_are_chosen() {
        let mut app = open();
        edit(&mut app, Edit::Record(Command::SelectAll));
        press(
            &mut app,
            Key::Named(Named::F7),
            Code::F7,
            Modifiers::empty(),
        );
        let all = Chord::read("Ctrl+A").unwrap();
        edit(&mut app, Edit::Remove(Command::SelectAll, all));
        let _ = app.update(Message::Dismissed);
        let _ = app.open_menu(iced::Point::ORIGIN, false);
        let items = app.menu.as_ref().unwrap().items();
        let shown = items.iter().find_map(|item| match item {
            Item::Entry(entry) if entry.label == "Select All" => Some(entry.keys.as_str()),
            _ => None,
        });
        assert_eq!(shown, Some("F7"));
    }

    #[tokio::test]
    async fn keys_are_removed_and_reset() {
        let mut app = open();
        let reload = Chord::read("Ctrl+R").unwrap();
        edit(&mut app, Edit::Remove(Command::Reload, reload));
        assert_eq!(keys(&app, Command::Reload), ["F5"]);
        let space = Chord::read("Space").unwrap();
        edit(&mut app, Edit::Remove(Command::TogglePreview, space));
        assert!(keys(&app, Command::TogglePreview).is_empty());
        edit(&mut app, Edit::ResetAll);
        assert_eq!(keys(&app, Command::Reload), ["F5", "Ctrl+R"]);
        assert_eq!(keys(&app, Command::TogglePreview), ["Space"]);
    }
}
