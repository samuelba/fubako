//! The pictures of files: Fubako's own, or those of the desktop's icon theme.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use fubako_core::icons::{self, Icons};
use fubako_core::{Entry, Kind};
use fubako_ui::art::Art;
use iced::widget::{image, svg};
use iced::{Element, Length, Task};

use super::thumbs::Thumb;
use super::{App, Message};
use crate::work;

#[derive(Debug, Clone)]
pub enum Picture {
    Drawn(svg::Handle),
    Pixels(Thumb),
}

/// What a picture is for: a folder with a meaning, or files of a type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Subject {
    Folder(Art),
    Type(Arc<str>),
}

/// The desktop's theme, with what was looked up in it.
#[derive(Debug)]
pub struct Theme {
    icons: Arc<Icons>,
    /// By what they are for and their size in pixels; `None` where the theme has nothing.
    found: RefCell<HashMap<(Subject, i32), Option<Picture>>>,
}

impl Theme {
    pub fn new(icons: Arc<Icons>) -> Self {
        Self {
            icons,
            found: RefCell::default(),
        }
    }

    fn picture(&self, subject: Subject, side: f32, scale: f32) -> Option<Picture> {
        #[allow(clippy::cast_possible_truncation)] // a few hundred at most
        let (side, scale) = (side.round() as i32, scale.ceil().clamp(1.0, 4.0) as i32);
        let mut found = self.found.borrow_mut();
        let entry = found.entry((subject, side * scale));
        let find = |(subject, _): &(Subject, i32)| {
            let names = match subject {
                Subject::Folder(art) => folder_names(*art),
                Subject::Type(kind) => icons::names(kind),
            };
            self.icons.find(&names, side, scale).and_then(load)
        };
        entry.or_insert_with_key(find).clone()
    }
}

/// Reads a picture of a theme.
pub fn load(path: &Path) -> Option<Picture> {
    if path.extension().is_some_and(|it| it == "svg") {
        return Some(Picture::Drawn(svg::Handle::from_path(path)));
    }
    let picture = icons::read(path)?;
    Some(Picture::Pixels(Thumb::new(picture, 0)))
}

fn folder_names(art: Art) -> Vec<String> {
    let own = match art {
        Art::HomeFolder => "user-home",
        Art::DesktopFolder => "user-desktop",
        Art::DocumentsFolder => "folder-documents",
        Art::DownloadsFolder => "folder-download",
        Art::MusicFolder => "folder-music",
        Art::PicturesFolder => "folder-pictures",
        Art::VideosFolder => "folder-videos",
        Art::ServerFolder => "folder-remote",
        _ => "folder",
    };
    vec![own.to_owned(), "folder".to_owned()]
}

/// Reads the desktop's theme.
pub fn load_theme() -> Task<Message> {
    if cfg!(test) {
        return Task::none();
    }
    Task::perform(work::run(Icons::current), |icons| {
        Message::Icons(icons.flatten().map(Arc::new))
    })
}

impl App {
    /// The picture of a file for drawing at `side` logical pixels.
    pub(super) fn picture(&self, entry: &Entry, side: f32) -> Picture {
        let art = self.art(entry);
        let theme = self.icons.as_ref().filter(|_| self.settings.system_icons);
        let themed = theme.and_then(|theme| {
            let subject = if entry.kind == Kind::Folder {
                Subject::Folder(art)
            } else {
                Subject::Type(entry.content_type.clone())
            };
            theme.picture(subject, side, self.thumbs.scale)
        });
        themed.unwrap_or_else(|| Picture::Drawn(art.handle(side)))
    }

    pub(super) fn picture_view<'a>(&self, entry: &Entry, side: f32) -> Element<'a, Message> {
        view(self.picture(entry, side), side)
    }
}

pub fn view<'a, Message: 'a>(picture: Picture, side: f32) -> Element<'a, Message> {
    match picture {
        Picture::Drawn(handle) => svg(handle).width(side).height(side).into(),
        Picture::Pixels(thumb) => image(thumb.handle)
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .into(),
    }
}
