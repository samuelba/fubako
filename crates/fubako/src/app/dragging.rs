//! Files dragged over the window, out of it, and across it.

use std::time::Duration;

use fubako_core::Location;
use fubako_core::ops::{self, Request};
use fubako_ui::art;
use iced::keyboard::Modifiers;
use iced::{Point, Task, window};

use super::files::Spot;
use super::jobs::Purpose;
use super::{App, Message, tab};
use crate::desktop::transfer::{self, Action, Picture};
use crate::work;

/// How long files are held over a tab before it is shown.
const SPRING: Duration = Duration::from_millis(700);
/// The time the window has to find out what a drop is over.
const SETTLE: Duration = Duration::from_millis(40);
/// The side of the pictures that follow the pointer.
const PICTURE: f32 = 48.0;

/// The parts of the window files can be dropped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// The files of a tab.
    Files(tab::Id, Spot),
    /// A row of the sidebar, by section and place in it.
    Side(usize, usize),
    /// A folder of the path bar, by its place on the way.
    Crumb(usize),
    Tab(tab::Id),
}

impl Zone {
    /// True for one part of the window, wherever in it.
    fn is(self, other: Self) -> bool {
        self == other
            || matches!((self, other), (Self::Files(one, _), Self::Files(two, _)) if one == two)
    }
}

/// Files being dragged over the window.
#[derive(Debug, Clone)]
pub struct Dragging {
    pub at: Point,
    /// What they are, once known.
    files: Vec<Location>,
    /// What they are over.
    over: Option<(Zone, Location)>,
    /// They were let go, to be copied or moved.
    dropped: Option<Action>,
}

impl Dragging {
    fn new(at: Point) -> Self {
        Self {
            at,
            files: Vec::new(),
            over: None,
            dropped: None,
        }
    }

    /// Where a drop would go, if it can go there.
    fn target(&self) -> Option<&Location> {
        let (_, target) = self.over.as_ref()?;
        if target.is_listing() {
            return None;
        }
        let there = |file: &Location| {
            file.parent().as_ref() == Some(target) || target.is_within(file) || file == target
        };
        (!self.files.iter().any(there)).then_some(target)
    }

    #[cfg(test)]
    pub fn goes_to(&self) -> Option<Location> {
        self.target().cloned()
    }

    /// The zone a drop would go to.
    pub fn zone(&self) -> Option<Zone> {
        self.target()?;
        self.over.as_ref().map(|(zone, _)| *zone)
    }
}

/// What dropping `files` does unless keys say otherwise: files move within a disk, and are copied
/// to another.
fn usual(files: &[Location], into: &Location) -> Action {
    let moves = |file: &Location| file.is_trash() || ops::one_disk(file, into);
    if into.is_trash() || (!files.is_empty() && files.iter().all(moves)) {
        Action::Move
    } else {
        Action::Copy
    }
}

impl App {
    pub(super) fn modifiers_changed(&mut self, modifiers: Modifiers) -> Task<Message> {
        self.modifiers = modifiers;
        self.propose()
    }

    /// What a drop into `target` does where it does `usual` without keys. Some compositors leave
    /// the keys to the window; the others keep them to themselves and decide.
    fn action_for(&self, target: &Location, usual: Action) -> Action {
        if self.modifiers.control() && !target.is_trash() {
            Action::Copy
        } else {
            usual
        }
    }

    pub(super) fn transfer(&mut self, event: transfer::Event) -> Task<Message> {
        use transfer::Event;
        match event {
            Event::Ready(device) => self.device = Some(device),
            Event::Over(at) => match &mut self.drag {
                Some(drag) => drag.at = at,
                None => self.drag = Some(Dragging::new(at)),
            },
            Event::Held(files) => {
                if let Some(drag) = &mut self.drag {
                    drag.files = files;
                    return self.propose();
                }
            }
            Event::Left => self.drag = None,
            Event::Ended(_) => self.drag = self.drag.take().filter(|drag| drag.dropped.is_some()),
            Event::Dropped {
                files, action, at, ..
            } => {
                let drag = self.drag.get_or_insert_with(|| Dragging::new(at));
                drag.at = at;
                drag.files = files;
                drag.dropped = Some(action);
                return Task::perform(tokio::time::sleep(SETTLE), |()| Message::DropSettled);
            }
            Event::Clipboard { files } => {
                self.can_paste = files;
                if let Some(device) = &self.device {
                    self.cut = device.cut_files().into_iter().collect();
                }
            }
        }
        Task::none()
    }

    /// Files are dragged over a part of the window, or no longer over it.
    pub(super) fn dragged_over(&mut self, zone: Zone, target: Option<Location>) -> Task<Message> {
        let blocked = self.is_blocked();
        let Some(drag) = &mut self.drag else {
            return Task::none();
        };
        match target {
            Some(target) if !blocked => drag.over = Some((zone, target)),
            // Another part may have said already that they are over it.
            _ if drag.over.as_ref().is_some_and(|(over, _)| over.is(zone)) => drag.over = None,
            _ => return Task::none(),
        }
        let mut tasks = vec![self.propose()];
        if let Zone::Tab(id) = zone {
            tasks.push(Task::perform(tokio::time::sleep(SPRING), move |()| {
                Message::HeldOverTab(id)
            }));
        }
        Task::batch(tasks)
    }

    /// The files in view may have moved below the pointer: a drop goes where it is shown to go.
    pub(super) fn aim_again(&mut self) -> Task<Message> {
        let over = self.drag.as_ref().and_then(|drag| drag.over.as_ref());
        let Some((Zone::Files(id, spot), before)) = over else {
            return Task::none();
        };
        let (id, spot, before) = (*id, *spot, before.clone());
        let spot = match spot {
            Spot::File(at) if !self.is_folder_at(id, at) => Spot::Folder,
            spot => spot,
        };
        match self.drop_place(id, spot) {
            Some(target) if target != before => {
                self.dragged_over(Zone::Files(id, spot), Some(target))
            }
            None => self.dragged_over(Zone::Files(id, spot), None),
            _ => Task::none(),
        }
    }

    pub(super) fn held_over_tab(&mut self, id: tab::Id) {
        let over = self.drag.as_ref().and_then(|drag| drag.over.as_ref());
        if over.is_some_and(|(zone, _)| *zone == Zone::Tab(id))
            && let Some(index) = self.tabs.iter().position(|tab| tab.id == id)
        {
            self.show_tab(index);
        }
    }

    /// Tells the compositor what a drop here would do.
    fn propose(&self) -> Task<Message> {
        let (Some(drag), Some(device)) = (&self.drag, &self.device) else {
            return Task::none();
        };
        let Some(target) = drag.target().cloned() else {
            device.propose(None);
            return Task::none();
        };
        // Where they are only shown, whoever drags them is to keep them.
        let copies = self.action_for(&target, Action::Move) == Action::Copy;
        if self.choosing.is_some() || copies {
            return Task::done(Message::Proposed(target, Action::Copy));
        }
        let (files, asked) = (drag.files.clone(), target.clone());
        Task::perform(work::run(move || usual(&files, &asked)), move |action| {
            Message::Proposed(target.clone(), action.unwrap_or(Action::Copy))
        })
    }

    pub(super) fn proposed(&self, target: &Location, action: Action) {
        if let (Some(drag), Some(device)) = (&self.drag, &self.device)
            && drag.target() == Some(target)
        {
            device.propose(Some(self.action_for(target, action)));
        }
    }

    /// Does what the drop asks for, now that it is known where it went.
    pub(super) fn drop_settled(&mut self) -> Task<Message> {
        let Some(drag) = self.drag.take() else {
            return Task::none();
        };
        let (Some(action), Some(into)) = (drag.dropped, drag.target().cloned()) else {
            return Task::none();
        };
        let files = drag.files;
        if files.is_empty() {
            return Task::none();
        }
        if self.choosing.is_some() {
            return self.reveal(files);
        }
        let request = match action {
            _ if into.is_trash() => Request::Trash(files),
            Action::Copy => Request::Copy { files, into },
            Action::Move => Request::Move { files, into },
        };
        self.start(request, Purpose::Plain)
    }

    /// Hands the selected files to the compositor to be dragged.
    pub(super) fn drag_out(&mut self) -> Task<Message> {
        const MOST: usize = 3;
        let files = self.selected_files();
        let (Some(device), false) = (self.device.clone(), files.is_empty()) else {
            return Task::none();
        };
        let selection = self.tab().folder.selection();
        let arts: Vec<_> = selection
            .into_iter()
            .take(MOST)
            .map(|entry| self.art(entry))
            .collect();
        window::latest().and_then(move |id| {
            let (device, files, arts) = (device.clone(), files.clone(), arts.clone());
            window::scale_factor(id).then(move |factor| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 1 to 4
                let scale = factor.ceil().clamp(1.0, 4.0) as u32;
                let drawn = |copies| art::stack(&arts, PICTURE, scale, copies);
                let picture = drawn(false).zip(drawn(true));
                let picture = picture.map(|((side, pixels), (_, copying))| Picture {
                    width: side,
                    height: side,
                    scale,
                    pixels,
                    copying,
                });
                let (device, files) = (device.clone(), files.clone());
                window::run(id, move |window| {
                    device.drag(window, files, picture.as_ref())
                })
                .map(Message::DragStarted)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    #[test]
    fn files_do_not_go_where_they_are() {
        let mut drag = Dragging::new(Point::ORIGIN);
        assert_eq!(drag.target(), None);
        drag.files = vec![at("/a/b"), at("/a/c")];
        for (target, possible) in [
            ("/a", false),
            ("/a/b", false),
            ("/a/b/d", false),
            ("/a/e", true),
            ("/", true),
        ] {
            drag.over = Some((Zone::Files(0, Spot::Folder), at(target)));
            assert_eq!(drag.target().is_some(), possible, "{target}");
        }
        drag.over = Location::from_uri("recent:///").map(|recent| (Zone::Side(0, 0), recent));
        assert_eq!(drag.target(), None);
    }

    #[tokio::test]
    async fn control_copies_except_into_the_trash() {
        let mut app = crate::app::preview::demo(fubako_ui::Palette::DARK);
        let (folder, trash) = (at("/a"), Location::from_uri("trash:///").unwrap());
        assert_eq!(app.action_for(&folder, Action::Move), Action::Move);
        let _ = app.update(Message::Modifiers(Modifiers::CTRL));
        assert_eq!(app.action_for(&folder, Action::Move), Action::Copy);
        assert_eq!(app.action_for(&trash, Action::Move), Action::Move);
        let _ = app.update(Message::Modifiers(Modifiers::empty()));
        assert_eq!(app.action_for(&folder, Action::Move), Action::Move);
    }

    #[test]
    fn files_move_within_a_disk_only() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a");
        std::fs::write(&file, "").unwrap();
        let (files, into) = ([Location::local(&file)], Location::local(folder.path()));
        assert_eq!(usual(&files, &into), Action::Move);
        assert_eq!(usual(&files, &at("/proc")), Action::Copy);
        assert_eq!(
            usual(&[], &into),
            Action::Copy,
            "nobody knows what they are"
        );
        let trash = Location::from_uri("trash:///").unwrap();
        assert_eq!(usual(&files, &trash), Action::Move);
    }
}
