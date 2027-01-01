//! The two panes the window can have beside each other, each with tabs of its own. Commands are
//! for the pane in use; the other shows a folder to work with.

use fubako_core::ops::Request;
use fubako_core::{Location, mount};
use fubako_ui::icon::Icon;
use fubako_ui::{space, widget};
use iced::widget::{Row, button, column, container, mouse_area, row, text};
use iced::{Alignment, Element, Length, Padding, Task};

use super::dragging::Zone;
use super::jobs::Purpose;
use super::keys::Command;
use super::reorder::{Axis, reorder};
use super::splitter::{self, Colors};
use super::tab::{self, Tab, Way};
use super::{App, Message, drops};
use crate::storage::views::Mode;

/// Neither pane gets narrower than this.
const LEAST: f32 = 200.0;

/// The part of the width the left pane gets, of the `wanted` one.
fn share(wanted: f32, width: f32) -> f32 {
    let least = (LEAST / width.max(1.0)).min(0.5);
    wanted.clamp(least, 1.0 - least)
}

/// Those of the `tabs` that are on screen: the current one, and the one in the `other` pane.
pub(super) fn shown(
    tabs: &[Tab],
    current: usize,
    other: Option<tab::Id>,
) -> impl Iterator<Item = &Tab> {
    let is_shown = move |(index, tab): &(usize, &Tab)| *index == current || Some(tab.id) == other;
    tabs.iter().enumerate().filter(is_shown).map(|(_, tab)| tab)
}

impl App {
    /// The tab shown in the pane not in use, if there are two.
    pub(super) fn other_tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|tab| Some(tab.id) == self.other)
    }

    pub(super) fn index_of(&self, id: tab::Id) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// The places of the tabs in the left or the right pane.
    fn in_pane(&self, right: bool) -> Vec<usize> {
        let tabs = self.tabs.iter().enumerate();
        tabs.filter(|(_, tab)| tab.right == right)
            .map(|(index, _)| index)
            .collect()
    }

    /// Shows the tab `steps` after the current one in its pane, going round.
    pub(super) fn step_tab(&mut self, steps: isize) {
        let tabs = self.in_pane(self.tab().right);
        let at = tabs.iter().position(|index| *index == self.current);
        let count = tabs.len().cast_signed();
        let next = (at.unwrap_or(0).cast_signed() + steps).rem_euclid(count);
        self.show_tab(tabs[next.cast_unsigned()]);
    }

    /// Shows the tab with this number in the pane in use.
    pub(super) fn show_tab_number(&mut self, number: usize) {
        if let Some(index) = self.in_pane(self.tab().right).get(number) {
            self.show_tab(*index);
        }
    }

    /// Goes on in the pane that shows this tab.
    pub(super) fn use_pane_of(&mut self, id: tab::Id) {
        if self.other == Some(id)
            && let Some(index) = self.index_of(id)
        {
            self.show_tab(index);
        }
    }

    pub(super) fn switch_pane(&mut self) {
        if let Some(other) = self.other {
            self.use_pane_of(other);
        }
    }

    /// Opens a second pane with the same folder, or closes the pane not in use.
    pub(super) fn toggle_panes(&mut self) -> Task<Message> {
        if self.choosing.is_some() {
            return Task::none();
        }
        if self.other.is_some() {
            let right = self.tab().right;
            let ids: Vec<tab::Id> = self
                .tabs
                .iter()
                .filter(|tab| tab.right != right)
                .map(|tab| tab.id)
                .collect();
            return Task::batch(
                ids.into_iter()
                    .map(|id| self.close_tab(id))
                    .collect::<Vec<_>>(),
            );
        }
        let task = self.open_pane(self.tab().location().clone());
        self.switch_pane();
        task
    }

    /// Opens a second pane on the right with a folder; the first stays in use.
    fn open_pane(&mut self, location: Location) -> Task<Message> {
        self.behind = self.tabs.len();
        let task = self.open_tab_behind(location);
        self.behind = 0;
        let last = self.tabs.len() - 1;
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            tab.right = index == last;
        }
        self.other = Some(self.tabs[last].id);
        task
    }

    /// Shows a folder in the pane not in use, and opens that if there is none.
    pub(super) fn open_across(&mut self, location: Location) -> Task<Message> {
        match self.other {
            _ if self.choosing.is_some() => self.go(location, Way::To),
            Some(other) => self.go_in(other, location, Way::To),
            None => self.open_pane(location),
        }
    }

    /// Where the files selected can be sent to: the folder in the other pane, if it is in view.
    pub(super) fn across(&self) -> Option<Location> {
        let other = self.other_tab()?;
        let there = other.location();
        let holds = !there.is_trash() && !there.is_listing();
        (holds && !other.folder.results && there != self.tab().location()).then(|| there.clone())
    }

    pub(super) fn send_across(&mut self, moving: bool) -> Task<Message> {
        let files = self.selected_files();
        // What only points to a file elsewhere cannot be moved.
        let stays = files.is_empty() || (moving && self.has_pointers());
        let Some(into) = self.across().filter(|_| !stays) else {
            return Task::none();
        };
        self.send(files, into, moving)
    }

    pub(super) fn send(
        &mut self,
        files: Vec<Location>,
        into: Location,
        moving: bool,
    ) -> Task<Message> {
        let request = if moving {
            Request::Move { files, into }
        } else {
            Request::Copy { files, into }
        };
        self.start(request, Purpose::Plain)
    }

    /// The files, in one pane or two, in an area `width` wide that starts at `left`.
    pub(super) fn folder_area(&self, left: f32, width: f32) -> Element<'_, Message> {
        let current = self.tab();
        let panes = match self.other_tab() {
            None => self.pane(current),
            Some(other) => {
                let (first, second) = if current.right {
                    (other, current)
                } else {
                    (current, other)
                };
                let border = splitter::splitter(
                    Colors {
                        line: self.palette.border,
                        held: self.palette.accent,
                        ground: self.palette.background,
                    },
                    move |x| Message::PanesResized(share((x - left) / width, width)),
                    Message::PanesSettled,
                );
                let first_width = (share(self.settings.pane_share, width) * width).round();
                row![
                    container(self.pane(first)).width(first_width),
                    border,
                    container(self.pane(second)).width(Length::Fill),
                ]
                .height(Length::Fill)
                .into()
            }
        };
        column![panes, self.line(), self.status_bar(current)].into()
    }

    /// The tabs of a pane, and the files of the one it shows.
    fn pane<'a>(&'a self, tab: &'a Tab) -> Element<'a, Message> {
        let id = tab.id;
        let in_use = id == self.tab().id;
        // What is pressed in the other pane is for the folder there.
        let there = move |element: Element<'a, Message>| {
            if in_use {
                return element;
            }
            element.map(move |message| Message::InPane(id, Box::new(message)))
        };
        let mut area = column![];
        if self.tabs.len() > 1 {
            area = area.push(self.tab_strip(tab, in_use)).push(self.line());
        }
        if let Some(user) = mount::as_user(tab.location()) {
            area = area.push(there(self.root_banner(user))).push(self.line());
        }
        if tab.location().is_trash() && self.choosing.is_none() {
            area = area.push(there(self.trash_banner(tab))).push(self.line());
        }
        if tab.folder.view.mode == Mode::List && !tab.folder.is_empty() {
            area = area.push(there(self.list_header(tab))).push(self.line());
        }
        area.push(self.files(tab, in_use)).into()
    }

    /// The tabs of the pane that shows `shown`.
    fn tab_strip(&self, shown: &Tab, in_use: bool) -> Element<'_, Message> {
        let palette = self.palette;
        let pane = self.tabs.iter().filter(|tab| tab.right == shown.right);
        let order = pane.clone().map(|tab| tab.id).collect();
        let tabs = pane.map(|tab| {
            let shown = tab.id == shown.id;
            let bright = shown && in_use;
            let color = if bright { palette.text } else { palette.muted };
            let name = self.title_of(tab);
            let color = widget::distinct(color, &name);
            let name = text(name)
                .size(13)
                .color(color)
                .wrapping(text::Wrapping::None);
            let close = widget::small_icon_button(
                Icon::Close,
                self.bindings.label("Close", Command::CloseTab),
                palette,
                Some(Message::CloseTab(tab.id)),
            );
            let content = row![container(name).clip(true).width(Length::Fill), close]
                .spacing(space::XS)
                .align_y(Alignment::Center);
            let ground = if in_use {
                palette.surface[2]
            } else {
                palette.surface[1]
            };
            let tab_button = button(content)
                .padding(Padding {
                    left: space::M,
                    right: space::XS,
                    top: 3.0,
                    bottom: 3.0,
                })
                .width(Length::Fill)
                .style(widget::ghost(palette, shown.then_some(ground)))
                .on_press(Message::ShowTab(tab.id));
            let slot = container(tab_button).max_width(240);
            let (id, location) = (tab.id, tab.location().clone());
            let slot = mouse_area(slot).on_middle_press(Message::CloseTab(id));
            drops::zone(slot, self.drag.is_some(), move |over| {
                Message::DraggedOver(Zone::Tab(id), over.then(|| location.clone()))
            })
        });
        let open = Message::Command(Command::NewTab);
        let open = Message::InPane(shown.id, Box::new(open));
        let label = self.bindings.label("New tab", Command::NewTab);
        let new = widget::small_icon_button(Icon::Plus, label, palette, Some(open));
        let strip = Row::with_children(tabs)
            .push(new)
            .spacing(space::XS)
            .padding([space::XS, space::S])
            .align_y(Alignment::Center);
        let colors = (palette.background, palette);
        reorder(strip, Axis::Across, order, colors, Message::MoveTab)
    }
}

#[cfg(test)]
mod tests {
    use fubako_core::sort::SortBy;
    use fubako_ui::Palette;
    use iced::Point;
    use iced::keyboard::Modifiers;

    use super::*;
    use crate::app::files::{Event, Spot};
    use crate::app::folder::Pick;
    use crate::app::folder::tests::entry;
    use crate::app::preview::demo;

    fn at(path: &str) -> Location {
        Location::local(path)
    }

    /// A window with `/srv/documents` on the left, and `/b` on the right, which is in use.
    fn two() -> App {
        let mut app = demo(Palette::DARK);
        let _ = app.command(Command::TogglePanes);
        let _ = app.go(at("/b"), Way::To);
        app.tab_mut()
            .fill(vec![entry(&at("/b"), "x"), entry(&at("/b"), "y")]);
        app
    }

    fn shown(app: &App) -> (String, Option<String>) {
        let name = |tab: &Tab| tab.location().display();
        (name(app.tab()), app.other_tab().map(name))
    }

    #[tokio::test]
    async fn each_pane_has_its_own_tabs() {
        let mut app = two();
        let documents = || "/srv/documents".to_owned();
        assert_eq!(shown(&app), ("/b".into(), Some(documents())));
        let _ = app.command(Command::NewTab);
        let _ = app.go(at("/c"), Way::To);
        let _ = app.command(Command::NextTab);
        assert_eq!(
            shown(&app),
            ("/b".into(), Some(documents())),
            "it goes round in the pane"
        );
        let _ = app.command(Command::Tab(1));
        assert_eq!(shown(&app), ("/c".into(), Some(documents())));
        let _ = app.command(Command::SwitchPane);
        assert_eq!(shown(&app), (documents(), Some("/c".into())));
        let _ = app.command(Command::NextTab);
        assert_eq!(
            shown(&app),
            (documents(), Some("/c".into())),
            "the only one there"
        );
        let _ = app.command(Command::TogglePanes);
        assert_eq!((shown(&app), app.tabs.len()), ((documents(), None), 1));
        assert_eq!(app.closed.len(), 2, "they can be opened again");
    }

    #[tokio::test]
    async fn tabs_move_within_their_pane() {
        let mut app = two();
        for path in ["/c", "/d"] {
            let _ = app.command(Command::NewTab);
            let _ = app.go(at(path), Way::To);
        }
        let order = |app: &App| -> Vec<String> {
            let tabs = app.tabs.iter().filter(|tab| tab.right);
            tabs.map(|tab| tab.location().label()).collect()
        };
        assert_eq!(order(&app), ["b", "c", "d"]);
        let right: Vec<_> = app.tabs.iter().filter(|tab| tab.right).collect();
        let ids: Vec<_> = right.iter().map(|tab| tab.id).collect();
        let left = app.other.unwrap();
        for (moved, before, after) in [
            (ids[2], Some(ids[0]), ["d", "b", "c"]),
            (ids[2], None, ["b", "c", "d"]),
            (ids[0], Some(ids[2]), ["c", "b", "d"]),
            (ids[0], Some(left), ["c", "d", "b"]),
        ] {
            let _ = app.update(Message::MoveTab(moved, before));
            assert_eq!(order(&app), after);
            assert_eq!(app.tab().location(), &at("/d"), "it stays in sight");
        }
        assert_eq!(app.other, Some(left));
    }

    #[tokio::test]
    async fn a_pane_goes_with_its_last_tab() {
        let mut app = two();
        let _ = app.command(Command::NewTab);
        let _ = app.go(at("/c"), Way::To);
        let _ = app.command(Command::CloseTab);
        assert_eq!(shown(&app).0, "/b");
        assert!(app.other_tab().is_some());
        let _ = app.command(Command::CloseTab);
        assert_eq!(shown(&app), ("/srv/documents".into(), None));

        let mut app = two();
        let other = app.other.unwrap();
        let _ = app.update(Message::CloseTab(other));
        assert_eq!(shown(&app), ("/b".into(), None));
        let _ = app.command(Command::NewTab);
        let _ = app.command(Command::NextTab);
        assert_eq!(app.current, 0, "all are in one pane again");
    }

    #[tokio::test]
    async fn a_press_in_the_other_pane_goes_on_there() {
        let mut app = two();
        let other = app.other.unwrap();
        let over = Event::Over(None);
        let _ = app.update(Message::Files(other, over));
        assert_eq!(app.other, Some(other));
        let pressed = Event::Pressed(Some(0), Modifiers::empty());
        let _ = app.update(Message::Files(other, pressed));
        assert_eq!(app.tab().id, other);
        assert_eq!(app.tab().folder.selected_count(), 1);
        let right = app.other.unwrap();
        let sort = Message::InPane(right, Box::new(Message::SortBy(SortBy::Size)));
        let _ = app.update(sort);
        assert_eq!(app.tab().id, right);
        assert_eq!(app.tab().folder.view.sort.by, SortBy::Size);
    }

    #[tokio::test]
    async fn files_go_to_the_folder_in_the_other_pane() {
        let mut app = two();
        assert_eq!(app.across(), Some(at("/srv/documents")));
        let _ = app.command(Command::CopyAcross);
        assert!(app.jobs.is_empty(), "nothing is selected");
        app.tab_mut().folder.pick(0, Pick::Only);
        let _ = app.open_menu(Point::ORIGIN, false);
        let menu = format!("{:?}", app.menu.as_ref().unwrap().items());
        assert!(menu.contains("Copy to Other Pane") && menu.contains("Move to Other Pane"));
        app.menu = None;
        let _ = app.go(at("/srv/documents"), Way::To);
        assert_eq!(app.across(), None, "they are there");
        let _ = app.go(at("/b"), Way::To);
        assert!(app.across().is_some());
        let _ = app.command(Command::SwitchPane);
        let _ = app.command(Command::Search);
        let _ = app.search_typed("x".to_owned());
        let _ = app.tab_mut().search_now();
        let _ = app.command(Command::SwitchPane);
        assert_eq!(app.across(), None, "the folder is not in view");
        let _ = app.command(Command::SwitchPane);
        let _ = app.end_search();
        let _ = app.command(Command::SwitchPane);
        let _ = app.go(at("/b"), Way::To);
        let _ = app.command(Command::SwitchPane);
        let _ = app.go(Location::from_uri("trash:///").unwrap(), Way::To);
        let _ = app.command(Command::SwitchPane);
        assert_eq!(app.across(), None);
    }

    #[tokio::test]
    async fn a_folder_opens_in_the_other_pane() {
        let mut app = demo(Palette::DARK);
        let _ = app.update(Message::OpenAcross(at("/b")));
        assert_eq!(shown(&app), ("/srv/documents".into(), Some("/b".into())));
        assert!(!app.tab().right && app.other_tab().unwrap().right);
        let _ = app.update(Message::OpenAcross(at("/c")));
        assert_eq!(shown(&app), ("/srv/documents".into(), Some("/c".into())));
        assert_eq!(app.tabs.len(), 2);
        app.tab_mut().folder.pick(0, Pick::Only);
        let _ = app.open_menu(Point::ORIGIN, false);
        let menu = format!("{:?}", app.menu.as_ref().unwrap().items());
        assert!(menu.contains("Open in Other Pane"));
    }

    #[tokio::test]
    async fn a_drop_goes_into_the_pane_it_is_over() {
        let mut app = two();
        let (here, other) = (app.tab().id, app.other.unwrap());
        let place = app.drop_place(other, Spot::Folder);
        assert_eq!(place, Some(at("/srv/documents")));
        assert_eq!(app.drop_place(here, Spot::Folder), Some(at("/b")));
    }

    #[test]
    fn neither_pane_gets_too_narrow() {
        assert!((share(0.0, 1000.0) - 0.2).abs() < 0.001);
        assert!((share(0.9, 1000.0) - 0.8).abs() < 0.001);
        assert!((share(0.4, 1000.0) - 0.4).abs() < 0.001);
        assert!((share(0.9, 300.0) - 0.5).abs() < 0.001);
    }
}
