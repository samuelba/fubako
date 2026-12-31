//! The sidebar: the user's folders, bookmarks, and where else to go.

use fubako_core::Location;
use fubako_core::bookmarks::Bookmark;
use fubako_core::devices::{Device, Kind};
use fubako_core::places::Place;
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Column, button, container, mouse_area, row, scrollable, text};
use iced::{Alignment, Element, Font, Length, font};

use super::reorder::{Axis, reorder};
use super::{drops, style};

pub const WIDTH: f32 = 204.0;
const BOOKMARKS: &str = "Bookmarks";

/// A row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub icon: Icon,
    pub label: String,
    pub leads: Leads,
    /// The device that can be removed here, and how that is called.
    pub eject: Option<(String, &'static str)>,
}

/// What a click on a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leads {
    To(Location),
    /// Connects the device with this id and goes there.
    Device(String),
    /// Asks for a server.
    Connect,
}

impl Item {
    fn new(icon: Icon, label: impl Into<String>, leads: Leads) -> Self {
        Self {
            icon,
            label: label.into(),
            leads,
            eject: None,
        }
    }

    fn location(&self) -> Option<&Location> {
        match &self.leads {
            Leads::To(location) => Some(location),
            Leads::Device(_) | Leads::Connect => None,
        }
    }

    /// Whether this is a row for `current`. Several can be.
    fn stands_for(&self, current: &Location) -> bool {
        self.location() == Some(current)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub items: Vec<Item>,
}

pub fn icon(place: Place) -> Icon {
    match place {
        Place::Home => Icon::Home,
        Place::Desktop => Icon::Desktop,
        Place::Documents => Icon::Documents,
        Place::Downloads => Icon::Downloads,
        Place::Music => Icon::Music,
        Place::Pictures => Icon::Pictures,
        Place::Videos => Icon::Videos,
        Place::Favorites => Icon::Star,
        Place::Recent => Icon::Recent,
        Place::Trash => Icon::Trash,
        Place::Computer => Icon::Computer,
    }
}

/// What it is called to let go of a device.
pub fn removal(kind: Kind) -> &'static str {
    match kind {
        Kind::Server | Kind::Disk => "Disconnect",
        Kind::Usb | Kind::Disc | Kind::Phone | Kind::Camera => "Eject",
    }
}

fn device(device: &Device) -> Item {
    let icon = match device.kind {
        Kind::Disk => Icon::Drive,
        Kind::Usb => Icon::Usb,
        Kind::Disc => Icon::Disc,
        Kind::Phone => Icon::Phone,
        Kind::Camera => Icon::Camera,
        Kind::Server => Icon::Server,
    };
    let leads = match &device.folder {
        Some(folder) => Leads::To(folder.clone()),
        None => Leads::Device(device.id.clone()),
    };
    let removable = device.removable.then(|| device.id.clone());
    Item {
        eject: removable.map(|id| (id, removal(device.kind))),
        ..Item::new(icon, device.name.clone(), leads)
    }
}

/// The bookmarks that are not among the places anyway. Nemo keeps the user's folders among the
/// bookmarks, and shows the first of them as places of its own, so they have to stay in the file.
pub fn own(bookmarks: &[Bookmark]) -> impl Iterator<Item = &Bookmark> {
    let bookmarks = bookmarks.iter();
    bookmarks.filter(|bookmark| Place::of(&bookmark.location).is_none())
}

pub fn trash_icon(empty: bool) -> Icon {
    if empty { Icon::TrashEmpty } else { Icon::Trash }
}

/// What the sidebar lists.
pub fn sections(bookmarks: &[Bookmark], devices: &[Device], trash_empty: bool) -> Vec<Section> {
    let place = |place: Place| {
        let leads = Leads::To(place.location()?);
        let icon = match place {
            Place::Trash => trash_icon(trash_empty),
            _ => icon(place),
        };
        Some(Item::new(icon, place.name(), leads))
    };
    let mut sections = vec![Section {
        title: "Places",
        items: Place::FOLDERS
            .into_iter()
            .chain([Place::Favorites, Place::Recent, Place::Trash])
            .filter_map(place)
            .collect(),
    }];
    let mut bookmarks = own(bookmarks).peekable();
    if bookmarks.peek().is_some() {
        let items = bookmarks.map(|bookmark| {
            let icon = if bookmark.location.is_local() {
                Icon::Bookmark
            } else {
                Icon::Server
            };
            Item::new(icon, bookmark.label(), Leads::To(bookmark.location.clone()))
        });
        sections.push(Section {
            title: BOOKMARKS,
            items: items.collect(),
        });
    }
    let network = Location::from_uri("network:///")
        .map(|location| Item::new(Icon::Network, "Network", Leads::To(location)));
    let connect = Item::new(Icon::Plus, "Connect to Server…", Leads::Connect);
    sections.push(Section {
        title: "Devices",
        items: place(Place::Computer)
            .into_iter()
            .chain(devices.iter().map(device))
            .chain(network)
            .chain([connect])
            .collect(),
    });
    sections
}

/// Files being dragged over the window.
pub struct Drop<Message> {
    pub dragging: bool,
    /// The row they would go to, by section and place in it.
    pub target: Option<(usize, usize)>,
    pub on_over: fn((usize, usize), Option<Location>) -> Message,
}

/// What the rows do.
pub struct Does<Message> {
    pub go: fn(Leads) -> Message,
    pub eject: fn(String) -> Message,
    pub open_tab: fn(Location) -> Message,
    pub menu: fn(Location) -> Message,
    /// Where in the window the menu asked for before this is to be.
    pub menu_at: fn(iced::Point) -> Message,
    /// A bookmark is dragged before another, or to the end.
    pub reorder: fn(Location, Option<Location>) -> Message,
}

pub fn view<'a, Message: Clone + 'a>(
    sections: &[Section],
    current: &Location,
    palette: Palette,
    drop: &Drop<Message>,
    does: &Does<Message>,
) -> Element<'a, Message> {
    let mut list = Column::new().spacing(1).padding([space::S, space::S]);
    for (number, section) in sections.iter().enumerate() {
        let title = text(section.title)
            .size(11)
            .color(palette.muted)
            .font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            });
        let above = if number == 0 { 4.0 } else { 14.0 };
        list = list.push(container(title).padding(iced::Padding {
            top: above,
            bottom: 4.0,
            left: space::S,
            right: 0.0,
        }));
        let rows = section.items.iter().enumerate().map(|(index, item)| {
            let on = item.stands_for(current);
            row_of(item, (number, index), on, palette, drop, does)
        });
        let rows = Column::with_children(rows).spacing(1);
        list = list.push(if section.title == BOOKMARKS {
            let keys = section.items.iter().filter_map(Item::location);
            reorder(
                rows,
                Axis::Down,
                keys.cloned().collect(),
                (palette.surface[0], palette),
                does.reorder,
            )
        } else {
            rows.into()
        });
    }
    let list = container(
        scrollable(list)
            .direction(style::down())
            .style(style::scroller(palette))
            .height(Length::Fill),
    )
    .width(WIDTH)
    .height(Length::Fill)
    .style(style::side(palette));
    drops::menus(list, does.menu_at)
}

/// The row of `item`, which is `on` when it stands for the open folder.
fn row_of<'a, Message: Clone + 'a>(
    item: &Item,
    at: (usize, usize),
    on: bool,
    palette: Palette,
    drop: &Drop<Message>,
    does: &Does<Message>,
) -> Element<'a, Message> {
    let fill = if drop.target == Some(at) {
        Some(palette.accent.scale_alpha(0.30))
    } else {
        on.then_some(palette.surface[2])
    };
    let tone = if on { palette.accent } else { palette.muted };
    let label = text(item.label.clone())
        .size(13)
        .color(palette.text)
        .wrapping(text::Wrapping::None);
    let content = row![
        style::icon(item.icon, 16.0, tone),
        container(label).clip(true).width(Length::Fill),
    ]
    .spacing(space::S + 2.0)
    .align_y(Alignment::Center);
    let entry = button(content)
        .width(Length::Fill)
        .padding([6.0, space::S])
        .style(widget::ghost(palette, fill))
        .on_press((does.go)(item.leads.clone()));
    let mut entry: Element<'a, Message> = entry.into();
    if let Some(location) = item.location() {
        let area = mouse_area(entry)
            .on_middle_press((does.open_tab)(location.clone()))
            .on_right_press((does.menu)(location.clone()));
        let (on_over, location) = (drop.on_over, location.clone());
        entry = drops::zone(area, drop.dragging, move |over| {
            on_over(at, over.then(|| location.clone()))
        });
    }
    if let Some((id, label)) = &item.eject {
        let eject = Some((does.eject)(id.clone()));
        let eject = widget::small_icon_button(Icon::Eject, *label, palette, eject);
        entry = row![entry, eject].align_y(Alignment::Center).into();
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_have_a_section_once_there_are_any() {
        let titles = |sections: Vec<Section>| -> Vec<_> {
            sections.iter().map(|section| section.title).collect()
        };
        assert_eq!(titles(sections(&[], &[], false)), ["Places", "Devices"]);
        let one = [Bookmark::new(Location::local("/srv/work"))];
        assert_eq!(
            titles(sections(&one, &[], false)),
            ["Places", "Bookmarks", "Devices"]
        );
        let home = Bookmark::new(Place::Home.location().unwrap());
        let only_places = titles(sections(std::slice::from_ref(&home), &[], false));
        assert_eq!(only_places, ["Places", "Devices"]);
        let [work] = one;
        assert_eq!(sections(&[home, work], &[], false)[1].items.len(), 1);
    }

    #[test]
    fn devices_lead_to_their_files_once_they_are_connected() {
        let mut stick = Device {
            id: "stick".to_owned(),
            name: "Stick".to_owned(),
            kind: Kind::Usb,
            folder: None,
            root: None,
            removable: false,
        };
        let row = |stick: &Device| {
            let sections = sections(&[], std::slice::from_ref(stick), false);
            sections[1].items[1].clone()
        };
        assert_eq!(row(&stick).leads, Leads::Device("stick".to_owned()));
        assert_eq!(row(&stick).eject, None);
        let folder = Location::local("/run/media/me/Stick");
        (stick.folder, stick.removable) = (Some(folder.clone()), true);
        assert_eq!(row(&stick).leads, Leads::To(folder));
        assert_eq!(row(&stick).eject, Some(("stick".to_owned(), "Eject")));
    }

    #[test]
    fn every_row_for_the_folder_is_marked() {
        let folder = Location::local("/run/media/me/Stick");
        let stick = Device {
            id: "stick".to_owned(),
            name: "Stick".to_owned(),
            kind: Kind::Usb,
            folder: Some(folder.clone()),
            root: None,
            removable: false,
        };
        let sections = sections(&[Bookmark::new(folder.clone())], &[stick], false);
        let marked = sections.iter().map(|section| {
            let items = section.items.iter();
            items.filter(|item| item.stands_for(&folder)).count()
        });
        assert_eq!(marked.collect::<Vec<_>>(), [0, 1, 1]);
    }
}
