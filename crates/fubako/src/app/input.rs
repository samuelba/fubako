//! The keys and mouse buttons that are for the window rather than a widget.

use iced::keyboard::{self, Modifiers};
use iced::{Event as Input, Task, event, mouse, window};

use super::changes::Confirm;
use super::keys::{self, Command};
use super::{App, Message, dialogs, thumbs};

impl App {
    pub(super) fn key(
        &mut self,
        key: &keyboard::Key,
        physical: keyboard::key::Physical,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Task<Message> {
        use keyboard::key::Named;
        if self.is_blocked() {
            if self.takes_keys(key) {
                self.take_keys(key, physical, modifiers);
                return Task::none();
            }
            if *key == keyboard::Key::Named(Named::Tab) {
                return dialogs::next_field(modifiers.shift());
            }
            return self.dialog_key(key);
        }
        if self.menu.is_some() {
            // Ctrl+R is not the letter that chooses an entry.
            let letter = matches!(key, keyboard::Key::Character(_));
            if letter && !(modifiers - Modifiers::SHIFT).is_empty() {
                return Task::none();
            }
            return self.menu_key(key);
        }
        if self.path.is_some()
            && let keyboard::Key::Named(
                Named::Tab | Named::ArrowUp | Named::ArrowDown | Named::Escape,
            ) = key
            && modifiers.is_empty()
        {
            return self.path_key(key);
        }
        let backspace = keyboard::Key::Named(Named::Backspace);
        if *key == backspace
            && let Some(typed) = &self.typed
        {
            let mut shorter = typed.text.clone();
            shorter.pop();
            return self.type_name(shorter);
        }
        let text = keys::typed(text, modifiers);
        // A name can have a space in it, whatever that does otherwise.
        let types = self.typed.is_some() && text.is_some();
        if !types && let Some(command) = self.bindings.pressed(key, physical, modifiers) {
            return self.command(command);
        }
        let Some(text) = text else {
            return Task::none();
        };
        match (&self.typed, text) {
            // No name starts like this, so it is a path.
            (None, "/") => self.edit_path(Some("/".to_owned())),
            (None, "~") => self.edit_path(Some("~/".to_owned())),
            (None, " ") => Task::none(),
            (typed, _) => {
                let before = typed.as_ref().map_or("", |typed| typed.text.as_str());
                self.type_name(format!("{before}{text}"))
            }
        }
    }

    /// A key while a dialog is open. What replaces files has none, as it could be hit by mistake.
    pub(super) fn dialog_key(&mut self, key: &keyboard::Key) -> Task<Message> {
        use keyboard::key::Named;
        if self.confirm.is_none() && self.prompt.is_some() {
            return self.prompt_key(key);
        }
        let enter = *key == keyboard::Key::Named(Named::Enter);
        if !enter && *key != keyboard::Key::Named(Named::Escape) {
            return Task::none();
        }
        if self.confirm.is_some() {
            if enter && matches!(self.confirm, Some(Confirm::Replace(..))) {
                return Task::none();
            }
            if enter {
                return self.confirmed();
            }
            self.confirm = None;
        } else if let Some((job, _)) = self.question() {
            let id = job.id;
            if enter {
                self.password_done(id);
            } else {
                self.cancel_job(id);
            }
        } else {
            return self.connection_key(enter);
        }
        Task::none()
    }
}

/// The keys and mouse buttons that are for the window rather than a widget.
pub(super) fn input(input: Input, status: event::Status, _: window::Id) -> Option<Message> {
    use keyboard::key::Named;
    match input {
        Input::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            text,
            ..
        }) => match (&key, status) {
            // A text field takes Escape for itself to give up the focus.
            (keyboard::Key::Named(Named::Escape), event::Status::Captured) => {
                Some(Message::PathKey(key))
            }
            (_, event::Status::Captured) => None,
            _ => {
                let text = text.map(|text| text.to_string());
                Some(Message::Key(key, physical_key, modifiers, text))
            }
        },
        Input::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            Some(Message::Modifiers(modifiers))
        }
        Input::Window(window::Event::Unfocused) => Some(Message::Unfocused),
        Input::Window(window::Event::Rescaled(scale)) => {
            Some(Message::Thumbs(thumbs::Event::Rescaled(scale)))
        }
        Input::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => {
            Some(Message::Command(Command::Back))
        }
        Input::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)) => {
            Some(Message::Command(Command::Forward))
        }
        _ => None,
    }
}
