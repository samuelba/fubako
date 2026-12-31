//! Keys pressed together, and how they are written: `Ctrl+Shift+N`.

use std::fmt;

use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};

/// The keys with a name that can be in a shortcut.
const NAMES: [(Named, &str); 38] = [
    (Named::ArrowLeft, "Left"),
    (Named::ArrowRight, "Right"),
    (Named::ArrowUp, "Up"),
    (Named::ArrowDown, "Down"),
    (Named::PageUp, "PageUp"),
    (Named::PageDown, "PageDown"),
    (Named::Home, "Home"),
    (Named::End, "End"),
    (Named::Enter, "Enter"),
    (Named::Backspace, "Backspace"),
    (Named::Delete, "Del"),
    (Named::Insert, "Insert"),
    (Named::Space, "Space"),
    (Named::Tab, "Tab"),
    (Named::F1, "F1"),
    (Named::F2, "F2"),
    (Named::F3, "F3"),
    (Named::F4, "F4"),
    (Named::F5, "F5"),
    (Named::F6, "F6"),
    (Named::F7, "F7"),
    (Named::F8, "F8"),
    (Named::F9, "F9"),
    (Named::F10, "F10"),
    (Named::F11, "F11"),
    (Named::F12, "F12"),
    (Named::F13, "F13"),
    (Named::F14, "F14"),
    (Named::F15, "F15"),
    (Named::F16, "F16"),
    (Named::F17, "F17"),
    (Named::F18, "F18"),
    (Named::F19, "F19"),
    (Named::F20, "F20"),
    (Named::F21, "F21"),
    (Named::F22, "F22"),
    (Named::F23, "F23"),
    (Named::F24, "F24"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stroke {
    Named(Named),
    /// In lower case.
    Letter(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub stroke: Stroke,
}

impl Chord {
    /// The keys that were pressed, if they can be a shortcut. Those with Super are the desktop's.
    pub fn of(key: &Key, physical: Physical, modifiers: Modifiers) -> Option<Self> {
        if modifiers.logo() {
            return None;
        }
        let stroke = match key {
            Key::Named(named) => Stroke::Named(NAMES.iter().find(|(it, _)| it == named)?.0),
            key => Stroke::Letter(lower(key.to_latin(physical)?)),
        };
        Some(Self::new(
            modifiers.control(),
            modifiers.alt(),
            modifiers.shift(),
            stroke,
        ))
    }

    fn new(control: bool, alt: bool, shift: bool, stroke: Stroke) -> Self {
        // Whether a sign such as + needs Shift depends on the keyboard.
        let is_sign = matches!(stroke, Stroke::Letter(letter) if !letter.is_alphanumeric());
        Self {
            control,
            alt,
            shift: shift && !is_sign,
            stroke,
        }
    }

    /// Reads what [`fmt::Display`] writes.
    pub fn read(text: &str) -> Option<Self> {
        let mut rest = text;
        let mut starts_with = |modifier| {
            let after = rest.strip_prefix(modifier);
            rest = after.unwrap_or(rest);
            after.is_some()
        };
        let control = starts_with("Ctrl+");
        let alt = starts_with("Alt+");
        let shift = starts_with("Shift+");
        let mut letters = rest.chars();
        let stroke = match (letters.next()?, letters.next()) {
            (letter, None) if !letter.is_whitespace() && !letter.is_control() => {
                Stroke::Letter(lower(letter))
            }
            _ => Stroke::Named(NAMES.iter().find(|(_, name)| *name == rest)?.0),
        };
        Some(Self::new(control, alt, shift, stroke))
    }
}

fn lower(letter: char) -> char {
    letter.to_lowercase().next().unwrap_or(letter)
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (pressed, name) in [
            (self.control, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if pressed {
                f.write_str(name)?;
            }
        }
        match self.stroke {
            Stroke::Named(named) => {
                let name = NAMES.iter().find(|(it, _)| *it == named);
                f.write_str(name.map_or("", |(_, name)| name))
            }
            Stroke::Letter(letter) => {
                let mut upper = letter.to_uppercase();
                match (upper.next(), upper.next()) {
                    (Some(upper), None) => write!(f, "{upper}"),
                    _ => write!(f, "{letter}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Code;

    use super::*;

    #[test]
    fn chords_are_read_as_they_are_written() {
        for text in [
            "Ctrl+T",
            "Ctrl+Shift+N",
            "Alt+Left",
            "Ctrl++",
            "Ctrl+,",
            "F5",
            "Shift+Del",
            "Space",
            "Ctrl+Alt+Shift+F24",
            "Ctrl+Ö",
            "Ctrl+ß",
        ] {
            let chord = Chord::read(text);
            assert_eq!(chord.map(|it| it.to_string()).as_deref(), Some(text));
        }
        for text in [
            "",
            "Ctrl+",
            "Ctrl+Escape",
            "Super+T",
            "Shift+Ctrl+T",
            "Ctrl+ ",
        ] {
            assert_eq!(Chord::read(text), None, "{text}");
        }
    }

    #[test]
    fn letters_work_on_any_layout() {
        let pressed = |letter: &str, code, modifiers| {
            let key = Key::Character(letter.into());
            Chord::of(&key, Physical::Code(code), modifiers).map(|it| it.to_string())
        };
        let control = Modifiers::CTRL;
        assert_eq!(pressed("l", Code::KeyL, control).unwrap(), "Ctrl+L");
        assert_eq!(pressed("д", Code::KeyL, control).unwrap(), "Ctrl+L");
        let shifted = control | Modifiers::SHIFT;
        assert_eq!(pressed("+", Code::Digit1, shifted).unwrap(), "Ctrl++");
        assert_eq!(pressed("n", Code::KeyN, shifted).unwrap(), "Ctrl+Shift+N");
        assert_eq!(pressed("l", Code::KeyL, Modifiers::LOGO), None);
    }
}
