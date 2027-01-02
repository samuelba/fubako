//! The small pictures in place of icons: which of them are fetched, and which are kept.
//!
//! Only files in sight are looked at, and work for those that have left it is stopped, so that
//! scrolling through thousands of videos ends with the ones on screen.

use std::collections::HashMap;
use std::sync::Arc;

use fubako_core::thumbs::{Picture, Size, Thumbnails};
use fubako_core::{Entry, Location};
use gio::prelude::*;
use iced::widget::image::Handle;
use iced::{Rectangle, Task, window};

use super::tab::{self, Tab};
use super::{App, Message};
use crate::work;

/// How many are made at once.
const AT_ONCE: usize = 4;
/// The memory that pictures may take before those not in sight are let go.
const MOST_BYTES: usize = 160 * 1024 * 1024;
/// What a file without a picture counts as.
const LEAST_BYTES: usize = 512;

/// A picture ready to be drawn.
#[derive(Debug, Clone)]
pub struct Thumb {
    pub handle: Handle,
    pub width: u32,
    pub height: u32,
    /// Nothing shines through, so it has edges to draw a frame around.
    pub solid: bool,
    /// It is as small as this itself, and was not made smaller.
    small: bool,
}

#[allow(clippy::cast_precision_loss)] // no side is longer than some thousand pixels
impl Thumb {
    pub fn new(picture: Picture, most: u32) -> Self {
        let Picture {
            width,
            height,
            pixels,
        } = picture;
        Self {
            solid: pixels.as_chunks::<4>().0.iter().all(|[.., a]| *a == 255),
            small: width.max(height) < most,
            handle: Handle::from_rgba(width, height, pixels),
            width,
            height,
        }
    }

    /// Where it goes within `area` of a window with this scale: in the middle, as large as it
    /// fits, but not blown up.
    pub fn place(&self, area: Rectangle, scale: f32) -> Rectangle {
        let (width, height) = (self.width.max(1) as f32, self.height.max(1) as f32);
        let fits = (area.width / width).min(area.height / height);
        let zoom = if self.small {
            fits.min(1.0 / scale)
        } else {
            fits
        };
        let (width, height) = ((width * zoom).max(1.0), (height * zoom).max(1.0));
        Rectangle {
            x: area.center_x() - width / 2.0,
            y: area.center_y() - height / 2.0,
            width,
            height,
        }
    }

    fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// What tells one version of a file from another: when it was changed, and its size.
type Stamp = (Option<i64>, Option<u64>);

#[derive(Debug, Clone)]
pub enum Found {
    Picture(Thumb),
    Nothing,
    /// It was stopped before there was an answer.
    Stopped,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The programs that make them are known.
    Ready(Arc<Thumbnails>),
    /// The window has this many pixels to a unit.
    Rescaled(f32),
    Found(Location, Stamp, Size, Found),
}

#[derive(Debug, Default)]
struct File {
    /// The picture, with the version of the file it is of.
    thumb: Option<(Stamp, Thumb)>,
    /// What was last asked for.
    asked: Option<(Stamp, Size)>,
    work: Option<gio::Cancellable>,
    /// The last round it was in sight.
    seen: u64,
}

impl File {
    fn bytes(&self) -> usize {
        let thumb = self.thumb.as_ref();
        thumb.map_or(LEAST_BYTES, |(_, thumb)| thumb.bytes())
    }
}

#[derive(Debug)]
pub struct Thumbs {
    /// `None` until it is ready, and in tests, which must not touch the user's cache.
    maker: Option<Arc<Thumbnails>>,
    pub scale: f32,
    files: HashMap<Location, File>,
    round: u64,
    running: usize,
}

impl Default for Thumbs {
    fn default() -> Self {
        Self {
            maker: None,
            scale: 1.0,
            files: HashMap::new(),
            round: 0,
            running: 0,
        }
    }
}

impl Thumbs {
    /// Finds out what the system can make pictures of, and how fine the window is.
    pub fn start() -> Task<Event> {
        if cfg!(test) {
            return Task::none();
        }
        let maker = Task::future(work::run(|| Arc::new(Thumbnails::new())));
        let scale = window::latest().and_then(window::scale_factor);
        Task::batch([
            maker.and_then(|maker| Task::done(Event::Ready(maker))),
            scale.map(Event::Rescaled),
        ])
    }

    pub fn maker(&self) -> Option<Arc<Thumbnails>> {
        self.maker.clone()
    }

    pub fn get(&self, file: &Location) -> Option<&Thumb> {
        let (_, thumb) = self.files.get(file)?.thumb.as_ref()?;
        Some(thumb)
    }

    /// Shows this for a file, as nothing is made in tests.
    #[cfg(test)]
    pub fn put(&mut self, file: Location, thumb: Thumb) {
        let thumb = Some(((None, None), thumb));
        let file = self.files.entry(file).or_default();
        file.thumb = thumb;
    }

    pub fn update(&mut self, event: Event) {
        match event {
            Event::Ready(maker) => self.maker = Some(maker),
            Event::Rescaled(scale) => self.scale = scale.max(0.5),
            Event::Found(location, stamp, size, found) => {
                self.running = self.running.saturating_sub(1);
                self.found(&location, stamp, size, found);
                self.let_go(MOST_BYTES);
            }
        }
    }

    fn found(&mut self, location: &Location, stamp: Stamp, size: Size, found: Found) {
        let Some(file) = self.files.get_mut(location) else {
            return;
        };
        if file.asked != Some((stamp, size)) {
            return;
        }
        file.work = None;
        match found {
            Found::Picture(thumb) => file.thumb = Some((stamp, thumb)),
            // A smaller one of the same version is better than none.
            Found::Nothing => file.thumb = file.thumb.take().filter(|(of, _)| *of == stamp),
            Found::Stopped => file.asked = None,
        }
    }

    /// Lets go of the files longest out of sight while all together take more than `most`.
    fn let_go(&mut self, most: usize) {
        let mut bytes: usize = self.files.values().map(File::bytes).sum();
        if bytes <= most {
            return;
        }
        let round = self.round;
        let idle = |file: &File| file.seen != round && file.work.is_none();
        let mut old: Vec<(u64, Location)> = self
            .files
            .iter()
            .filter(|(_, file)| idle(file))
            .map(|(location, file)| (file.seen, location.clone()))
            .collect();
        old.sort_unstable_by_key(|(seen, _)| *seen);
        // Some more than needed, or it would start over with the next picture.
        for (_, location) in old {
            if bytes <= most / 4 * 3 {
                break;
            }
            bytes -= self.files.remove(&location).map_or(0, |file| file.bytes());
        }
    }

    /// Starts on what is missing of the files `in_sight`, shown with a side of `side`, and stops
    /// what is no longer needed.
    pub fn fetch<'a>(
        &mut self,
        in_sight: impl Iterator<Item = &'a Entry>,
        side: f32,
    ) -> Task<Event> {
        let Some(maker) = self.maker.clone() else {
            return Task::none();
        };
        self.round += 1;
        let size = Size::filling(side * self.scale);
        let mut missing = Vec::new();
        for entry in in_sight {
            if entry.is_folder() || entry.modified.is_none() || !maker.can_show(&entry.content_type)
            {
                continue;
            }
            let file = self.files.entry(entry.location.clone()).or_default();
            file.seen = self.round;
            let stamp = (entry.modified, entry.size);
            let asked = |(of, large): (Stamp, Size)| of == stamp && large >= size;
            if !file.asked.is_some_and(asked) {
                missing.push(entry);
            }
        }
        for file in self.files.values() {
            if let Some(work) = file.work.as_ref().filter(|_| file.seen != self.round) {
                work.cancel();
            }
        }
        let room = AT_ONCE.saturating_sub(self.running);
        let started = missing.into_iter().take(room);
        let started: Vec<_> = started
            .map(|entry| self.start_on(&maker, entry, size))
            .collect();
        Task::batch(started)
    }

    fn start_on(&mut self, maker: &Arc<Thumbnails>, entry: &Entry, size: Size) -> Task<Event> {
        let stamp = (entry.modified, entry.size);
        let cancellable = gio::Cancellable::new();
        let file = self.files.entry(entry.location.clone()).or_default();
        if let Some(old) = file.work.replace(cancellable.clone()) {
            old.cancel();
        }
        file.asked = Some((stamp, size));
        self.running += 1;
        let (maker, entry) = (maker.clone(), entry.clone());
        let location = entry.location.clone();
        let work = work::run(move || {
            let picture = maker.get(&entry, size, &cancellable);
            match picture {
                Some(picture) => Found::Picture(Thumb::new(picture, size.side())),
                None if cancellable.is_cancelled() => Found::Stopped,
                None => Found::Nothing,
            }
        });
        Task::perform(work, move |found| {
            let found = found.unwrap_or(Found::Nothing);
            Event::Found(location.clone(), stamp, size, found)
        })
    }
}

/// The files on screen, and the side of the largest icons they are shown with.
pub(super) fn in_sight(tabs: &[Tab], current: usize, other: Option<tab::Id>) -> (Vec<&Entry>, f32) {
    let (mut files, mut side) = (Vec::new(), 0.0_f32);
    for tab in super::panes::shown(tabs, current, other) {
        let geometry = tab.folder.geometry();
        let visible = geometry.visible(tab.folder.scroll);
        files.extend(visible.filter_map(|position| tab.folder.get(position)));
        side = side.max(geometry.icon);
    }
    (files, side)
}

impl App {
    /// Fetches the pictures of the files on screen.
    pub(super) fn fetch_thumbs(&mut self) -> Task<Message> {
        if !self.settings.thumbnails {
            return Task::none();
        }
        let (in_sight, side) = in_sight(&self.tabs, self.current, self.other);
        let fetched = self.thumbs.fetch(in_sight.into_iter(), side);
        fetched.map(Message::Thumbs)
    }

    pub(super) fn thumb(&self, entry: &Entry) -> Option<&Thumb> {
        let shown = self.settings.thumbnails;
        self.thumbs.get(&entry.location).filter(|_| shown)
    }
}

#[cfg(test)]
mod tests {
    use iced::{Point, Size as Area};

    use super::*;
    use crate::app::folder::tests::entry;

    fn picture(width: u32, height: u32) -> Picture {
        let pixels = vec![255; (width * height * 4) as usize];
        Picture {
            width,
            height,
            pixels,
        }
    }

    fn photo(name: &str) -> Entry {
        Entry {
            content_type: "image/png".into(),
            modified: Some(1),
            size: Some(1),
            ..entry(&Location::local("/srv"), name)
        }
    }

    fn thumbs() -> Thumbs {
        Thumbs {
            maker: Some(Arc::new(Thumbnails::with(
                "/nonexistent/thumbnails".into(),
                [],
            ))),
            ..Thumbs::default()
        }
    }

    fn found(thumbs: &mut Thumbs, entry: &Entry, found: Found) {
        let stamp = (entry.modified, entry.size);
        let event = Event::Found(entry.location.clone(), stamp, Size::Normal, found);
        thumbs.update(event);
    }

    #[test]
    fn a_picture_keeps_its_shape_and_small_ones_their_size() {
        let area = Rectangle::new(Point::new(10.0, 10.0), Area::new(96.0, 96.0));
        let wide = Thumb::new(picture(256, 128), 256).place(area, 1.0);
        assert_eq!(
            wide,
            Rectangle::new((10.0, 34.0).into(), (96.0, 48.0).into())
        );
        let small = Thumb::new(picture(16, 16), 256).place(area, 2.0);
        assert_eq!(
            small,
            Rectangle::new((54.0, 54.0).into(), (8.0, 8.0).into())
        );
    }

    #[test]
    fn only_a_few_are_made_at_once_and_those_out_of_sight_are_stopped() {
        let mut thumbs = thumbs();
        let photos: Vec<Entry> = (0..9).map(|i| photo(&format!("{i}.png"))).collect();
        let _ = thumbs.fetch(photos.iter(), 96.0);
        assert_eq!(thumbs.running, AT_ONCE);
        let _ = thumbs.fetch(photos[1..].iter(), 96.0);
        assert_eq!(thumbs.running, AT_ONCE);
        let stopped = |thumbs: &Thumbs, entry: &Entry| {
            let work = thumbs.files[&entry.location].work.as_ref();
            work.is_some_and(CancellableExt::is_cancelled)
        };
        assert!(stopped(&thumbs, &photos[0]));
        assert!(!stopped(&thumbs, &photos[1]));
        found(&mut thumbs, &photos[0], Found::Stopped);
        found(&mut thumbs, &photos[1], Found::Nothing);
        let _ = thumbs.fetch(photos.iter(), 96.0);
        assert!(thumbs.files[&photos[0].location].work.is_some(), "again");
        assert!(thumbs.files[&photos[1].location].work.is_none(), "known");
    }

    #[test]
    fn a_changed_file_gets_a_new_picture_and_shows_the_old_one_until_then() {
        let mut thumbs = thumbs();
        let old = photo("a.png");
        let _ = thumbs.fetch([&old].into_iter(), 96.0);
        let thumb = Thumb::new(picture(2, 2), 128);
        found(&mut thumbs, &old, Found::Picture(thumb));
        let new = Entry {
            modified: Some(2),
            ..old.clone()
        };
        let _ = thumbs.fetch([&new].into_iter(), 96.0);
        assert_eq!(thumbs.running, 1);
        assert!(thumbs.get(&new.location).is_some());
        found(&mut thumbs, &old, Found::Nothing);
        assert!(thumbs.get(&new.location).is_some(), "a late answer");
        thumbs.running = 1;
        found(&mut thumbs, &new, Found::Nothing);
        assert!(thumbs.get(&new.location).is_none());
    }

    #[test]
    fn files_with_no_picture_to_expect_are_left_alone() {
        let mut thumbs = thumbs();
        let folder = entry(&Location::local("/srv"), "a.png/");
        let text = Entry {
            content_type: "text/plain".into(),
            ..photo("notes")
        };
        let _ = thumbs.fetch([&folder, &text].into_iter(), 96.0);
        assert_eq!(thumbs.running, 0);
    }

    #[test]
    fn what_is_longest_out_of_sight_goes_first() {
        let mut thumbs = thumbs();
        let photos: Vec<Entry> = (0..3).map(|i| photo(&format!("{i}.png"))).collect();
        for photo in &photos {
            let _ = thumbs.fetch([photo].into_iter(), 96.0);
            let thumb = Thumb::new(picture(32, 32), 128);
            found(&mut thumbs, photo, Found::Picture(thumb));
        }
        thumbs.let_go(3 * 4096);
        assert_eq!(thumbs.files.len(), 3);
        thumbs.let_go(3 * 4096 - 1);
        assert!(thumbs.get(&photos[0].location).is_none());
        thumbs.let_go(0);
        assert!(thumbs.get(&photos[2].location).is_some(), "it is in sight");
        assert_eq!(thumbs.files.len(), 1);
    }
}
