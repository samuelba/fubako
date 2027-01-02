//! Context menus: how the pointer and the keys move through one. What is in them, where they go
//! and how they look are apart from each other, so that a window of their own can show them later.

pub mod contents;
pub mod parts;
pub mod place;
mod view;

use std::time::{Duration, Instant};

use fubako_ui::icon::Icon;
use iced::Point;
use iced::keyboard::Key;
use iced::keyboard::key::Named;

use super::Message;
use super::keys::Command;
use super::keys::bindings::Bindings;
use super::programs::Program;
use crate::storage::settings::MenuPart;

/// How long the pointer may cross other entries on its way into a submenu.
pub const CROSSING: Duration = Duration::from_millis(180);

/// How long after a menu opened by key the pointer is taken to lie there by chance.
const SETTLE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone)]
pub enum Item {
    Entry(Entry),
    Line,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub icon: Option<Icon>,
    /// The program it is about, whose icon it has instead.
    pub program: Option<Box<Program>>,
    pub label: String,
    /// The command it stands for, if it is one.
    pub command: Option<Command>,
    /// What it is among the entries that can be left out.
    pub part: Option<MenuPart>,
    /// What stands beside the label: the keys that do the same.
    pub keys: String,
    pub does: Does,
}

#[derive(Debug, Clone)]
pub enum Does {
    /// It is not possible now.
    Nothing,
    Send(Box<Message>),
    Open(Vec<Item>),
}

impl Item {
    /// With the keys of the command it stands for, also in its submenu.
    pub fn with_keys(self, bindings: &Bindings) -> Self {
        let Self::Entry(mut entry) = self else {
            return self;
        };
        if let Some(keys) = entry.command.and_then(|command| bindings.hint(command)) {
            entry.keys = keys;
        }
        if let Does::Open(items) = entry.does {
            let items = items.into_iter().map(|item| item.with_keys(bindings));
            entry.does = Does::Open(items.collect());
        }
        Self::Entry(entry)
    }

    fn entry(&self) -> Option<&Entry> {
        match self {
            Self::Entry(entry) => Some(entry),
            Self::Line => None,
        }
    }

    fn is_possible(&self) -> bool {
        self.entry()
            .is_some_and(|entry| !matches!(entry.does, Does::Nothing))
    }

    fn submenu(&self) -> Option<&[Item]> {
        match self.entry().map(|entry| &entry.does) {
            Some(Does::Open(items)) => Some(items),
            _ => None,
        }
    }
}

/// The menu itself or the submenu that is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Menu,
    Submenu,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The pointer came over an entry.
    Over(Level, usize),
    Pressed(Level, usize),
    /// The pointer has stayed since the move with this number.
    Stayed(u64),
    Scrolled(Level, f32),
    Dismissed,
}

/// What follows from an event or a key.
#[derive(Debug)]
pub enum Then {
    Stay,
    /// Tell [`Event::Stayed`] with this number after [`CROSSING`].
    Wait(u64),
    Close,
    Do(Message),
}

#[derive(Debug, Clone)]
pub struct Menu {
    pub at: Point,
    items: Vec<Item>,
    marked: Option<usize>,
    /// The entry whose submenu is open.
    open: Option<usize>,
    /// The entry marked in the submenu, once the keys or the pointer are in there.
    inner: Option<usize>,
    scroll: f32,
    /// How far the submenu is scrolled.
    inner_scroll: f32,
    moves: u64,
    /// When it was opened by key. The pointer may lie where the menu is without being meant.
    by_key: Option<Instant>,
}

impl Menu {
    pub fn new(at: Point, items: Vec<Item>) -> Self {
        Self {
            at,
            items,
            marked: None,
            open: None,
            inner: None,
            scroll: 0.0,
            inner_scroll: 0.0,
            moves: 0,
            by_key: None,
        }
    }

    #[cfg(test)]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Fills the submenu called `label` with what was looked up meanwhile, if it can be opened.
    pub fn fill(&mut self, label: &str, items: Vec<Item>) {
        let found = self.items.iter_mut().find_map(|item| match item {
            Item::Entry(entry) if entry.label == label => {
                matches!(entry.does, Does::Open(_)).then_some(entry)
            }
            _ => None,
        });
        if let Some(entry) = found {
            entry.does = Does::Open(items);
            self.inner = None;
        }
    }

    /// Marks the first entry, for a menu opened by key.
    pub fn start(&mut self) {
        self.marked = next(&self.items, None, 1);
        self.by_key = Some(Instant::now());
    }

    fn submenu(&self) -> Option<&[Item]> {
        self.items.get(self.open?)?.submenu()
    }

    pub fn update(&mut self, event: Event) -> Then {
        match event {
            Event::Over(..) if self.by_key.is_some_and(|at| at.elapsed() < SETTLE) => {}
            Event::Over(level, index) => {
                self.moves += 1;
                return self.over(level, index);
            }
            Event::Stayed(moves) if moves == self.moves && self.inner.is_none() => {
                self.show_marked();
            }
            Event::Stayed(_) => {}
            Event::Pressed(Level::Menu, index) => {
                // The keys may have gone into a submenu since the pointer came here.
                self.inner = None;
                self.marked = Some(index);
                return self.choose();
            }
            Event::Pressed(Level::Submenu, index) => {
                self.inner = Some(index);
                return self.choose();
            }
            Event::Scrolled(Level::Menu, scroll) => self.scroll = scroll,
            Event::Scrolled(Level::Submenu, scroll) => self.inner_scroll = scroll,
            Event::Dismissed => return Then::Close,
        }
        Then::Stay
    }

    fn over(&mut self, level: Level, index: usize) -> Then {
        if level == Level::Submenu {
            self.marked = self.open;
            self.inner = Some(index);
            return Then::Stay;
        }
        self.inner = None;
        self.marked = Some(index);
        if self.open.is_none() {
            self.show_marked();
        } else if self.open != self.marked {
            // The pointer may be on its way into the submenu.
            return Then::Wait(self.moves);
        }
        Then::Stay
    }

    /// Opens the submenu of the marked entry, or closes the one of another.
    fn show_marked(&mut self) {
        let submenu = |index: &usize| self.items[*index].submenu().is_some();
        let open = self.marked.filter(submenu);
        self.open(open);
    }

    fn open(&mut self, entry: Option<usize>) {
        if self.open != entry {
            self.inner_scroll = 0.0;
        }
        self.open = entry;
    }

    fn choose(&mut self) -> Then {
        let entry = match (self.inner, self.submenu()) {
            (Some(inner), Some(items)) => items.get(inner),
            _ => self.marked.and_then(|marked| self.items.get(marked)),
        };
        match entry.and_then(Item::entry).map(|entry| &entry.does) {
            Some(Does::Send(message)) => Then::Do((**message).clone()),
            Some(Does::Open(items)) => {
                self.inner = next(items, None, 1);
                self.open(self.marked);
                Then::Stay
            }
            _ => Then::Stay,
        }
    }

    pub fn key(&mut self, key: &Key) -> Then {
        self.moves += 1;
        match key {
            Key::Named(Named::ArrowDown) => self.step(1),
            Key::Named(Named::ArrowUp) => self.step(-1),
            Key::Named(Named::Home) => self.jump(1),
            Key::Named(Named::End) => self.jump(-1),
            Key::Named(Named::ArrowRight) if self.inner.is_none() => {
                let marked = self.marked.and_then(|marked| self.items.get(marked));
                if marked.is_some_and(|item| item.submenu().is_some()) {
                    return self.choose();
                }
            }
            Key::Named(Named::ArrowLeft | Named::Escape) if self.inner.is_some() => {
                self.inner = None;
                self.open = None;
            }
            Key::Named(Named::Escape | Named::ContextMenu | Named::F10) => return Then::Close,
            Key::Named(Named::Enter | Named::Space) => return self.choose(),
            Key::Character(letter) => return self.letter(letter),
            _ => {}
        }
        Then::Stay
    }

    /// The entries the keys move through, and the one marked there.
    fn current(&mut self) -> (&[Item], &mut Option<usize>) {
        let submenu = self.open.and_then(|open| self.items[open].submenu());
        match submenu {
            Some(items) if self.inner.is_some() => (items, &mut self.inner),
            _ => (&self.items, &mut self.marked),
        }
    }

    fn step(&mut self, by: isize) {
        let (items, marked) = self.current();
        *marked = next(items, *marked, by);
        if self.inner.is_none() {
            self.open = None;
        }
    }

    fn jump(&mut self, by: isize) {
        let (items, marked) = self.current();
        *marked = next(items, None, by);
        if self.inner.is_none() {
            self.open = None;
        }
    }

    /// Goes to the next entry that starts with `letter`, and chooses it if it is the only one.
    fn letter(&mut self, letter: &str) -> Then {
        let (items, marked) = self.current();
        let starts = |item: &Item| {
            let label = item.entry().map(|entry| entry.label.to_lowercase());
            item.is_possible() && label.is_some_and(|it| it.starts_with(&letter.to_lowercase()))
        };
        let fitting: Vec<usize> = (0..items.len()).filter(|it| starts(&items[*it])).collect();
        let after = fitting.iter().find(|index| Some(**index) > *marked);
        let Some(found) = after.or(fitting.first()) else {
            return Then::Stay;
        };
        *marked = Some(*found);
        if fitting.len() == 1 {
            return self.choose();
        }
        Then::Stay
    }
}

/// The next possible entry from `from` in steps of `by`, going round at the ends.
fn next(items: &[Item], from: Option<usize>, by: isize) -> Option<usize> {
    let count = items.len();
    let start = from.unwrap_or(if by > 0 { count.wrapping_sub(1) } else { 0 });
    (1..=count)
        .map(|step| {
            let step = if by > 0 { step } else { count - step };
            (start + step) % count
        })
        .find(|index| items[*index].is_possible())
}

#[cfg(test)]
mod tests;
