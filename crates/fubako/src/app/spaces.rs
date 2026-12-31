//! How full the disks in the sidebar are.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use fubako_core::Location;
use fubako_core::space::{self, Space};
use iced::Task;

use super::sidebar::Item;
use super::{App, Message};
use crate::work;

/// How often it is looked whether other programs changed something.
pub const OFTEN: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
pub struct Spaces {
    known: HashMap<Location, Space>,
    /// Those that did not answer yet. They are not asked again, as a server may never answer.
    asked: HashSet<Location>,
}

impl Spaces {
    pub fn of(&self, disk: &Location) -> Option<Space> {
        self.known.get(disk).copied()
    }
}

impl App {
    /// The disks the sidebar lists.
    fn disks(&self) -> HashSet<Location> {
        let items = self.sections.iter().flat_map(|section| &section.items);
        items.filter_map(Item::disk).cloned().collect()
    }

    /// Finds out how full all disks are.
    pub(super) fn measure(&mut self) -> Task<Message> {
        self.measure_those(|_| true)
    }

    /// Finds out how full those in the computer are. Servers are left to sleep.
    pub(super) fn measure_local(&mut self) -> Task<Message> {
        self.measure_those(Location::is_local)
    }

    fn measure_those(&mut self, wanted: fn(&Location) -> bool) -> Task<Message> {
        let disks = self.disks();
        self.spaces.known.retain(|disk, _| disks.contains(disk));
        let disks = disks.into_iter().filter(wanted);
        Task::batch(disks.filter_map(|disk| {
            if !self.spaces.asked.insert(disk.clone()) {
                return None;
            }
            let asked = disk.clone();
            let space = work::run(move || space::of(&asked));
            Some(Task::perform(space, move |space| {
                Message::Measured(disk.clone(), space.flatten())
            }))
        }))
    }

    pub(super) fn measured(&mut self, disk: Location, space: Option<Space>) {
        self.spaces.asked.remove(&disk);
        // It may have been let go of meanwhile.
        match space.filter(|_| self.disks().contains(&disk)) {
            Some(space) => self.spaces.known.insert(disk, space),
            None => self.spaces.known.remove(&disk),
        };
    }
}

#[cfg(test)]
mod tests {
    use fubako_ui::Palette;

    use super::super::connect::tests::stick;
    use super::super::preview::demo;
    use super::*;

    const HALF: Space = Space {
        total: 1000,
        free: 500,
    };

    #[tokio::test]
    async fn disks_are_forgotten_once_they_are_gone() {
        let mut app = demo(Palette::DARK);
        let disk = Location::local("/media/stick");
        let _ = app.update(Message::Devices(vec![stick(Some("/media/stick"))]));
        assert!(app.spaces.asked.contains(&disk));
        let _ = app.update(Message::Measured(disk.clone(), Some(HALF)));
        assert_eq!(app.spaces.of(&disk), Some(HALF));

        let _ = app.update(Message::Devices(Vec::new()));
        assert_eq!(app.spaces.of(&disk), None);
        let _ = app.update(Message::Measured(disk.clone(), Some(HALF)));
        assert_eq!(app.spaces.of(&disk), None, "a late answer");
    }

    #[tokio::test]
    async fn a_disk_that_does_not_answer_is_asked_once() {
        let mut app = demo(Palette::DARK);
        let asks = |task: &Task<Message>| task.units() > 0;
        assert!(asks(&app.measure()));
        assert!(!asks(&app.measure()));
        let home = app.home.clone();
        let _ = app.update(Message::Measured(home, None));
        assert!(asks(&app.measure()));
    }

    #[tokio::test]
    async fn servers_are_not_asked_all_the_time() {
        let mut app = demo(Palette::DARK);
        let server = Location::from_uri("smb://nas/photos").unwrap();
        let mut device = stick(None);
        device.folder = Some(server.clone());
        app.devices = vec![device];
        app.list_places();
        let _ = app.measure_local();
        assert!(app.spaces.asked.contains(&app.home));
        assert!(!app.spaces.asked.contains(&server));
        let _ = app.measure();
        assert!(app.spaces.asked.contains(&server));
    }
}
