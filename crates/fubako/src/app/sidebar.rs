//! The sidebar: the user's folders, bookmarks, and where else to go.

use fubako_core::Location;
use fubako_core::bookmarks::Bookmark;
use fubako_core::places::Place;
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Column, button, container, mouse_area, row, scrollable, text};
use iced::{Alignment, Element, Font, Length, font};

use super::{drops, style};

pub const WIDTH: f32 = 204.0;

/// A row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub icon: Icon,
    pub label: String,
    pub location: Location,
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
        Place::Recent => Icon::Recent,
        Place::Trash => Icon::Trash,
        Place::Computer => Icon::Computer,
    }
}

/// What the sidebar lists.
pub fn sections(bookmarks: &[Bookmark]) -> Vec<Section> {
    let place = |place: Place| {
        Some(Item {
            icon: icon(place),
            label: place.name().to_owned(),
            location: place.location()?,
        })
    };
    let mut sections = vec![Section {
        title: "Places",
        items: Place::FOLDERS
            .into_iter()
            .chain([Place::Recent, Place::Trash])
            .filter_map(place)
            .collect(),
    }];
    if !bookmarks.is_empty() {
        let items = bookmarks.iter().map(|bookmark| Item {
            icon: if bookmark.location.is_local() {
                Icon::Bookmark
            } else {
                Icon::Server
            },
            label: bookmark.label(),
            location: bookmark.location.clone(),
        });
        sections.push(Section {
            title: "Bookmarks",
            items: items.collect(),
        });
    }
    let network = Location::from_uri("network:///").map(|location| Item {
        icon: Icon::Network,
        label: "Network".to_owned(),
        location,
    });
    sections.push(Section {
        title: "Devices",
        items: place(Place::Computer).into_iter().chain(network).collect(),
    });
    sections
}

/// The row that stands for `current`: the first with exactly this folder.
fn active(sections: &[Section], current: &Location) -> Option<(usize, usize)> {
    sections.iter().enumerate().find_map(|(section, content)| {
        let found = content
            .items
            .iter()
            .position(|item| item.location == *current);
        found.map(|item| (section, item))
    })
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
    pub go: fn(Location) -> Message,
    pub open_tab: fn(Location) -> Message,
    pub menu: fn(Location) -> Message,
    /// Where in the window the menu asked for before this is to be.
    pub menu_at: fn(iced::Point) -> Message,
}

pub fn view<'a, Message: Clone + 'a>(
    sections: &[Section],
    current: &Location,
    palette: Palette,
    drop: &Drop<Message>,
    does: &Does<Message>,
) -> Element<'a, Message> {
    let active = active(sections, current);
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
        for (index, item) in section.items.iter().enumerate() {
            let on = active == Some((number, index));
            let fill = if drop.target == Some((number, index)) {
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
                .on_press((does.go)(item.location.clone()));
            let entry = mouse_area(entry)
                .on_middle_press((does.open_tab)(item.location.clone()))
                .on_right_press((does.menu)(item.location.clone()));
            let (on_over, location) = (drop.on_over, item.location.clone());
            list = list.push(drops::zone(entry, drop.dragging, move |over| {
                on_over((number, index), over.then(|| location.clone()))
            }));
        }
    }
    let list = container(
        scrollable(list)
            .style(style::scroller(palette))
            .height(Length::Fill),
    )
    .width(WIDTH)
    .height(Length::Fill)
    .style(style::side(palette));
    drops::menus(list, does.menu_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_have_a_section_once_there_are_any() {
        let titles = |sections: Vec<Section>| -> Vec<_> {
            sections.iter().map(|section| section.title).collect()
        };
        assert_eq!(titles(sections(&[])), ["Places", "Devices"]);
        let one = [Bookmark::new(Location::local("/srv/work"))];
        assert_eq!(titles(sections(&one)), ["Places", "Bookmarks", "Devices"]);
    }

    #[test]
    fn a_folder_listed_twice_is_marked_once() {
        let home = Place::Home.location().unwrap();
        let sections = sections(&[Bookmark::new(home.clone())]);
        assert_eq!(active(&sections, &home), Some((0, 0)));
        assert_eq!(active(&sections, &Location::local("/nonexistent")), None);
    }
}
