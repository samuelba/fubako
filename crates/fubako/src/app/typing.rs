//! Finding files in the folder by typing a few letters of their names.

use std::time::Duration;

use iced::Task;

use super::folder::Pick;
use super::{App, Message, geometry};
use crate::storage::settings::Typing;

/// How long after the last letter the typed name is forgotten.
const TYPING_ENDS: Duration = Duration::from_secs(3);

/// A name being typed to find a file in the folder.
#[derive(Debug, Clone, Default)]
pub(super) struct Typed {
    pub text: String,
    pub matches: Vec<usize>,
    /// The match the keyboard is at.
    pub at: usize,
    pub letters: u64,
}

impl Typed {
    /// How many files match, and which of them the keyboard is at if the others show too.
    pub fn count(&self, typing: Typing) -> String {
        match (self.matches.len(), typing) {
            (0, _) => "nothing here".to_owned(),
            (1, _) => "1 match".to_owned(),
            (found, Typing::Filter) => format!("{found} matches"),
            (found, Typing::Jump) => format!("{} of {found}", self.at + 1),
        }
    }
}

impl App {
    /// Looks for `text` among the names of this folder, and nowhere else.
    pub(super) fn type_name(&mut self, text: String) -> Task<Message> {
        if text.is_empty() {
            self.end_typing();
            return Task::none();
        }
        self.letters += 1;
        let letters = self.letters;
        let filter = self.settings.typing == Typing::Filter;
        let folder = &mut self.tab_mut().folder;
        if filter {
            folder.set_filter(text.clone());
        }
        let matches = folder.matches(&text);
        if let Some(first) = matches.first() {
            folder.pick(*first, Pick::Only);
            folder.reveal(*first);
        }
        if let Some(choosing) = &mut self.choosing {
            choosing.typed &= matches.is_empty();
        }
        self.typed = Some(Typed {
            text,
            matches,
            at: 0,
            letters,
        });
        Task::perform(tokio::time::sleep(TYPING_ENDS), move |()| {
            Message::TypingEnds(letters)
        })
    }

    pub(super) fn end_typing(&mut self) {
        self.typed = None;
        self.tab_mut().folder.set_filter(String::new());
    }

    /// Goes on to something else. A filter stays, and so does what tells of it.
    pub(super) fn leave_typing(&mut self) {
        if self.settings.typing == Typing::Jump {
            self.typed = None;
        }
    }

    /// Moves the keyboard; from match to match while a name is typed that all files stay for.
    pub(super) fn step(&mut self, step: geometry::Step, extend: bool) {
        use geometry::Step;
        if self.settings.typing == Typing::Jump
            && let Some(typed) = &mut self.typed
            && !typed.matches.is_empty()
            && let Step::Up | Step::Down = step
        {
            let count = typed.matches.len();
            let by = if step == Step::Down { 1 } else { count - 1 };
            typed.at = (typed.at + by) % count;
            let position = typed.matches[typed.at];
            let folder = &mut self.tab_mut().folder;
            folder.pick(position, Pick::Only);
            folder.reveal(position);
            return;
        }
        self.leave_typing();
        self.tab_mut().folder.step(step, extend);
        self.take_name();
    }

    /// Finds the matches again after the files moved.
    pub(super) fn match_again(&mut self) {
        let Some(typed) = &mut self.typed else {
            return;
        };
        let folder = &self.tabs[self.current].folder;
        typed.matches = folder.matches(&typed.text);
        let cursor = folder.cursor();
        let at = typed.matches.iter().position(|it| Some(*it) == cursor);
        typed.at = at.unwrap_or(0);
    }
}
