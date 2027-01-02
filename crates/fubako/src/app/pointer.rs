//! What the pointer does to the files of a folder.

use fubako_core::Location;
use iced::Task;

use super::dragging::Zone;
use super::folder::Pick;
use super::keys::Command;
use super::{App, Message, files, tab};

impl App {
    pub(super) fn files_event(&mut self, id: tab::Id, event: files::Event) -> Task<Message> {
        use files::Event;
        if let Event::Over(over) = event {
            let spot = match over {
                Some(files::Spot::File(at)) if !self.is_folder_at(id, at) => files::Spot::Folder,
                Some(spot) => spot,
                None => return self.dragged_over(Zone::Files(id, files::Spot::Folder), None),
            };
            let into = self.drop_place(id, spot);
            return self.dragged_over(Zone::Files(id, spot), into);
        }
        let busy = self.is_blocked() || self.menu.is_some() || self.renaming.is_some();
        if matches!(event, Event::MenuByKey(_)) && busy {
            self.menu = None;
            return Task::none();
        }
        if let Event::NameClicked(position) = event {
            let tab = self.tab();
            let folder = &tab.folder;
            let only = folder.selected_count() == 1 && folder.is_selected(position);
            return if busy || self.drag.is_some() || tab.id != id || !only {
                Task::none()
            } else {
                self.command(Command::Rename)
            };
        }
        let mut renamed = Task::none();
        if !matches!(event, Event::Resized(_) | Event::Scrolled(_)) {
            self.path = None;
            renamed = self.leave_rename();
            self.leave_typing();
        }
        // What only follows from the window or the pointer moving changes nothing about that.
        if !matches!(
            event,
            Event::Resized(_) | Event::Scrolled(_) | Event::BandStretched(_) | Event::BandEnded
        ) {
            self.use_pane_of(id);
        }
        let done = self.files_event_in(id, event);
        if matches!(event, Event::Pressed(Some(_), modifiers) if modifiers.is_empty()) {
            self.take_name();
        }
        let menu = match event {
            Event::Menu(_, at) => self.open_menu(at, false),
            Event::MenuByKey(at) => self.open_menu(at, true),
            _ => Task::none(),
        };
        Task::batch([renamed, done, menu])
    }

    pub(super) fn is_folder_at(&mut self, id: tab::Id, position: usize) -> bool {
        let entry = self.find_tab(id).and_then(|tab| tab.folder.get(position));
        entry.is_some_and(fubako_core::Entry::is_folder)
    }

    /// The folder files dropped there go into.
    pub(super) fn drop_place(&mut self, id: tab::Id, spot: files::Spot) -> Option<Location> {
        let folder = &self.find_tab(id)?.folder;
        let into = match spot {
            files::Spot::File(position) => folder.get(position)?.destination(),
            // Files put there would not be seen among those found.
            files::Spot::Folder if folder.gathers() => return None,
            files::Spot::Folder => &folder.location,
        };
        Some(into.clone())
    }

    pub(super) fn files_event_in(&mut self, id: tab::Id, event: files::Event) -> Task<Message> {
        use files::Event;
        let Some(tab) = self.find_tab(id) else {
            return Task::none();
        };
        let folder = &mut tab.folder;
        match event {
            Event::Resized(size) => folder.resize(size),
            Event::Scrolled(scroll) => folder.scroll_to(scroll),
            Event::Pressed(None, modifiers) => {
                if !modifiers.control() && !modifiers.shift() {
                    folder.clear_selection();
                }
            }
            Event::Pressed(Some(position), modifiers) => {
                if modifiers.shift() {
                    folder.pick(position, Pick::Range);
                } else if modifiers.control() {
                    // A selected one may be dragged with the others, so it is until it is let go.
                    if !folder.is_selected(position) {
                        folder.pick(position, Pick::Toggle);
                    }
                } else if folder.get(position).is_some() && !folder.is_selected(position) {
                    folder.pick(position, Pick::Only);
                }
            }
            // A plain click on one of many selected files leaves only that one; until it is let
            // go, it could have been the start of dragging them all.
            Event::Clicked(Some(position), modifiers) => {
                if !modifiers.control() && !modifiers.shift() {
                    folder.pick(position, Pick::Only);
                }
            }
            Event::Unpicked(position) => {
                if folder.is_selected(position) {
                    folder.pick(position, Pick::Toggle);
                }
            }
            Event::Menu(Some(position), _) => {
                if folder.get(position).is_some() && !folder.is_selected(position) {
                    folder.pick(position, Pick::Only);
                }
            }
            Event::Menu(None, _) => folder.clear_selection(),
            Event::BandStarted(modifiers) => {
                folder.start_band(modifiers.control() || modifiers.shift());
            }
            Event::BandStretched(area) => folder.stretch_band(area),
            Event::Clicked(None, _)
            | Event::NameClicked(_)
            | Event::MenuByKey(_)
            | Event::BandEnded
            | Event::Over(_) => {}
            Event::Dragged(_) => return self.drag_out(),
            Event::Opened(position) => {
                folder.pick(position, Pick::Only);
                return self.open_selection(false);
            }
            Event::MiddleClicked(position) => {
                if let Some(entry) = folder.get(position)
                    && entry.is_folder()
                {
                    let location = entry.destination().clone();
                    return self.open_tab_behind(location);
                }
            }
            Event::Zoomed(steps) => {
                let view = folder.view.zoomed(steps);
                return self.set_view(view);
            }
        }
        Task::none()
    }
}
