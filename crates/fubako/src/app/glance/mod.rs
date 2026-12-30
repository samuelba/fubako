//! The preview beside the files: what is in the selected one, without opening it.

mod look;
mod view;

#[cfg(test)]
pub use look::listing;

use std::time::Duration;

use fubako_core::content::audio::Audio;
use fubako_core::content::color::Colored;
use fubako_core::details::Amount;
use fubako_core::{Entry, Location};
use fubako_ui::Scheme;
use futures::channel::mpsc;
use gio::prelude::CancellableExt as _;
use iced::Task;
use iced::widget::markdown;

use super::thumbs::Thumb;
use super::{App, Message};
use crate::work;
use look::Look;

/// How wide the preview may be, and what it must leave to the files.
const LEAST_WIDTH: f32 = 220.0;
const LEFT_FOR_FILES: f32 = 300.0;
/// Going through files with the arrow keys looks only into the one it stops at.
const PAUSE: Duration = Duration::from_millis(80);
/// Counting a folder is more work, so it waits longer.
const FOLDER_PAUSE: Duration = Duration::from_millis(350);

/// What was found in a file.
#[derive(Debug, Clone)]
pub enum Content {
    /// A picture of it, and its size in pixels if it is a photo itself.
    Picture(Thumb, Option<(u32, u32)>),
    Text {
        pieces: Vec<Colored>,
        /// All of the file is shown.
        whole: bool,
    },
    Markdown {
        items: Vec<markdown::Item>,
        whole: bool,
    },
    Audio(Box<Audio>, Option<Thumb>),
    Archive(Listing),
    /// What is in a folder, and whether that is all.
    Folder(Amount, bool),
    /// Why nothing can be shown.
    Failed(String),
    /// There is nothing to show of files like it.
    Nothing,
}

/// The beginning of what is in an archive, as a tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub rows: Vec<Row>,
    pub files: usize,
    pub bytes: u64,
}

impl Listing {
    /// Not all of it has a row.
    fn is_cut(&self) -> bool {
        self.rows.iter().filter(|row| !row.folder).count() < self.files
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub name: String,
    pub folder: bool,
    pub size: u64,
}

/// What tells whether the preview is still right: the file as it was, and the colors.
#[derive(Debug, Clone, PartialEq)]
struct Subject {
    file: Location,
    modified: Option<i64>,
    size: Option<u64>,
    scheme: Scheme,
}

#[derive(Debug, Default)]
pub struct Glance {
    subject: Option<Subject>,
    content: Option<Content>,
    /// Counts the subjects, to tell late answers apart.
    number: u64,
    work: gio::Cancellable,
}

impl Glance {
    /// Turns to another file, or to none.
    fn turn_to(&mut self, subject: Option<Subject>) {
        self.work.cancel();
        self.work = gio::Cancellable::new();
        self.number += 1;
        let file = |subject: &Option<Subject>| subject.as_ref().map(|it| it.file.clone());
        // A file that changed shows what was in it until that is read again.
        if file(&self.subject) != file(&subject) {
            self.content = None;
        }
        self.subject = subject;
    }
}

impl App {
    /// The width of the preview in a window this wide.
    pub(super) fn glance_width(&self, window: f32) -> f32 {
        let most = (window - LEFT_FOR_FILES).max(LEAST_WIDTH);
        self.settings.preview_width.clamp(LEAST_WIDTH, most)
    }

    pub(super) fn glance_found(&mut self, number: u64, content: Content) {
        if number == self.glance.number {
            self.glance.content = Some(content);
        }
    }

    #[cfg(test)]
    pub(super) fn glance_number(&self) -> u64 {
        self.glance.number
    }

    /// The border of the preview was moved to this place in the window.
    pub(super) fn glance_resized(&mut self, border: f32) {
        self.settings.preview_width = self.window.width - border;
        self.settings.preview_width = self.glance_width(self.window.width);
    }

    /// Looks into the selected file if the preview shows another.
    pub(super) fn follow_selection(&mut self) -> Task<Message> {
        let folder = &self.tabs[self.current].folder;
        let entry = folder.only_selected().filter(|_| self.settings.preview);
        let subject = entry.map(|entry| Subject {
            file: entry.location.clone(),
            modified: entry.modified,
            size: entry.size,
            scheme: self.palette.scheme,
        });
        if self.glance.subject == subject {
            return Task::none();
        }
        let entry = entry.cloned();
        self.glance.turn_to(subject);
        entry.map_or_else(Task::none, |entry| self.look_into(entry))
    }

    fn look_into(&self, entry: Entry) -> Task<Message> {
        // Tests put what is found there themselves.
        if cfg!(test) {
            return Task::none();
        }
        let (sender, receiver) = mpsc::unbounded();
        let (number, cancellable) = (self.glance.number, self.glance.work.clone());
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // at most some thousands
        let side = (self.glance_width(self.window.width) * self.thumbs.scale) as u32;
        let look = Look {
            dark: self.palette.scheme == Scheme::Dark,
            side: side.clamp(256, 2048),
            thumbnails: self.thumbs.maker(),
            cancellable: cancellable.clone(),
        };
        let pause = if entry.is_folder() {
            FOLDER_PAUSE
        } else {
            PAUSE
        };
        let looked = async move {
            tokio::time::sleep(pause).await;
            if cancellable.is_cancelled() {
                return;
            }
            let failed = sender.clone();
            let told = move |content| {
                let _ = sender.unbounded_send(content);
            };
            if work::run(move || look.into(&entry, told)).await.is_none() {
                let words = "It could not be read".to_owned();
                let _ = failed.unbounded_send(Content::Failed(words));
            }
        };
        Task::batch([
            Task::stream(receiver).map(move |content| Message::Glanced(number, content)),
            Task::future(looked).discard(),
        ])
    }

    /// Opens a link in a text, if it leads to the web.
    pub(super) fn follow_link(&mut self, link: &str) -> Task<Message> {
        let web = ["https://", "http://", "mailto:"];
        if !web.iter().any(|scheme| link.starts_with(scheme)) {
            return self.toast("Only links to the web open from here".to_owned());
        }
        let link = link.to_owned();
        self.launch(link.clone(), move |token| {
            fubako_core::apps::open_address(&link, token).map_err(|error| error.to_string())
        })
    }

    pub(super) fn save_glance_width(&mut self) {
        let width = self.settings.preview_width;
        self.settings
            .change(|settings| settings.preview_width = width);
    }
}

#[cfg(test)]
mod tests;
