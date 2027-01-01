//! The pictures of files: Fubako's own, or those of the desktop's icon theme.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use fubako_core::apps::Icon as Named;
use fubako_core::icons::{self, Icons};
use fubako_core::launcher::Launcher;
use fubako_core::{Entry, Kind};
use fubako_ui::art::Art;
use iced::widget::{image, svg};
use iced::{Element, Length, Task};

use super::thumbs::{Thumb, in_sight};
use super::{App, Message, programs};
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
        let (side, scale) = measure(side, scale);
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

/// The size a picture is looked up for, and the scale of the window.
type Measure = (i32, i32);

fn measure(side: f32, scale: f32) -> Measure {
    #[allow(clippy::cast_possible_truncation)] // a few hundred at most
    (side.round() as i32, scale.ceil().clamp(1.0, 4.0) as i32)
}

/// The icons that launchers bring, as far as they were in sight.
#[derive(Debug, Default)]
pub struct Launchers {
    icons: Option<Arc<Icons>>,
    /// `None` where there is no picture.
    found: HashMap<Named, (Measure, Option<Picture>)>,
    looking: bool,
}

/// What was looked up for launchers.
#[derive(Debug, Clone)]
pub struct Found {
    icons: Option<Arc<Icons>>,
    measure: Measure,
    pictures: Vec<(Named, Option<Picture>)>,
}

impl Launchers {
    fn get(&self, launcher: &Launcher) -> Option<Picture> {
        let (_, picture) = self.found.get(launcher.icon.as_ref()?)?;
        picture.clone()
    }

    /// Shows this for an icon, as none are looked up in tests.
    #[cfg(test)]
    pub fn put(&mut self, icon: Named, picture: Picture) {
        self.found.insert(icon, ((0, 0), Some(picture)));
    }

    pub fn take_in(&mut self, found: Found) {
        self.looking = false;
        self.icons = found.icons.or(self.icons.take());
        for (icon, picture) in found.pictures {
            self.found.insert(icon, (found.measure, picture));
        }
    }

    /// The icons of the files `in_sight` that are not there in this size.
    fn missing<'a>(
        &self,
        in_sight: impl Iterator<Item = &'a Entry>,
        measure: Measure,
    ) -> HashSet<Named> {
        let icons = in_sight.filter_map(|entry| entry.launcher.as_ref()?.icon.as_ref());
        let missing = |icon: &&Named| self.found.get(*icon).is_none_or(|(of, _)| *of != measure);
        icons.filter(missing).cloned().collect()
    }

    /// Looks up these icons, all at once and off the window's thread.
    fn look_up(&mut self, missing: HashSet<Named>, measure: Measure) -> Task<Found> {
        self.looking = true;
        let (known, wanted) = (self.icons.clone(), missing.clone());
        let work = work::run(move || {
            let icons = known.unwrap_or_else(|| Arc::new(Icons::of_programs()));
            let pictures = wanted.into_iter().map(|icon| {
                let picture = programs::look_up(&icons, &icon, measure);
                (icon, picture)
            });
            let pictures = pictures.collect();
            Found {
                icons: Some(icons),
                measure,
                pictures,
            }
        });
        Task::perform(work, move |found| {
            // They are not to be asked for again and again.
            let none = || missing.iter().map(|icon| (icon.clone(), None)).collect();
            found.unwrap_or_else(|| Found {
                icons: None,
                measure,
                pictures: none(),
            })
        })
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
        let launcher = entry.launcher.as_ref();
        if let Some(own) = launcher.and_then(|launcher| self.launchers.get(launcher)) {
            return own;
        }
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

    /// Fetches the icons of the launchers on screen.
    pub(super) fn fetch_launchers(&mut self) -> Task<Message> {
        if self.launchers.looking || cfg!(test) {
            return Task::none();
        }
        let (in_sight, side) = in_sight(&self.tabs, self.current, self.other);
        let measure = measure(side, self.thumbs.scale);
        let missing = self.launchers.missing(in_sight.into_iter(), measure);
        if missing.is_empty() {
            return Task::none();
        }
        let found = self.launchers.look_up(missing, measure);
        found.map(Message::LauncherIcons)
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

#[cfg(test)]
mod tests {
    use fubako_core::Location;

    use super::*;
    use crate::app::folder::tests::entry;

    #[test]
    fn icons_are_looked_up_once_for_each_size() {
        let icon = Named::Named(vec!["paint".to_owned()]);
        let launcher = Launcher {
            name: "Paint".to_owned(),
            icon: Some(icon.clone()),
        };
        let files = [
            entry(&Location::local("/srv"), "notes"),
            Entry {
                launcher: Some(Box::new(launcher)),
                ..entry(&Location::local("/srv"), "paint.desktop")
            },
        ];
        let mut launchers = Launchers::default();
        let small = measure(20.0, 1.0);
        assert_eq!(
            launchers.missing(files.iter(), small),
            HashSet::from([icon.clone()])
        );
        launchers.looking = true;
        launchers.take_in(Found {
            icons: None,
            measure: small,
            pictures: vec![(icon, None)],
        });
        assert!(!launchers.looking);
        assert!(launchers.missing(files.iter(), small).is_empty());
        assert_eq!(launchers.missing(files.iter(), (64, 1)).len(), 1);
    }
}
