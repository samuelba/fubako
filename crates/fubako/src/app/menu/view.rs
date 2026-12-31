//! Draws a menu over the window.

use fubako_ui::icon::Icon;
use fubako_ui::{Palette, radius, space, widget};
use iced::widget::{Column, Row, button, container, mouse_area, opaque, scrollable, stack, text};
use iced::widget::{pin, row, space as gap};
use iced::{Alignment, Background, Border, Element, Length, Padding, Size, Task};

use super::super::{Message, style};
use super::{Does, Entry, Event, Item, Level, Menu, place};

fn scroller() -> iced::widget::Id {
    iced::widget::Id::new("menu")
}

fn inner_scroller() -> iced::widget::Id {
    iced::widget::Id::new("submenu")
}

impl Menu {
    /// Scrolls to what the keys marked, in a window of this size.
    pub fn reveal(&self, window: Size) -> Task<Message> {
        let submenu = self.inner.zip(self.submenu());
        let (id, items, marked) = match (submenu, self.marked) {
            (Some((inner, items)), _) => (inner_scroller(), items, inner),
            (None, Some(marked)) => (scroller(), self.items.as_slice(), marked),
            (None, None) => return Task::none(),
        };
        let scroll = if submenu.is_some() {
            self.inner_scroll
        } else {
            self.scroll
        };
        let (top, height) = (place::top_of(items, marked), place::height(items));
        match place::reveal(top, scroll, height, window) {
            Some(y) => {
                iced::widget::operation::scroll_to(id, scrollable::AbsoluteOffset { x: 0.0, y })
            }
            None => Task::none(),
        }
    }

    /// The menu over everything else, in a window of this size.
    pub fn view(&self, window: Size, palette: Palette) -> Element<'_, Message> {
        let send = |event| Message::Menu(event);
        let around = mouse_area(gap().width(Length::Fill).height(Length::Fill))
            .on_press(send(Event::Dismissed))
            .on_right_press(send(Event::Dismissed))
            .on_middle_press(send(Event::Dismissed));
        let height = place::height(&self.items);
        let corner = place::menu(self.at, height, window);
        let entries = entries(&self.items, Level::Menu, self.marked, self.open, palette);
        let entries = scrollable(entries)
            .id(scroller())
            .on_scroll(move |view| send(Event::Scrolled(Level::Menu, view.absolute_offset().y)));
        let mut layers = stack![
            opaque(around),
            pin(card(entries, place::MENU, height, window, palette)).position(corner),
        ];
        if let Some((open, items)) = self.open.zip(self.submenu()) {
            let height = place::height(items);
            let top = place::top_of(&self.items, open) - self.scroll;
            let corner = place::submenu(corner, top, height, window);
            let entries = self::entries(items, Level::Submenu, self.inner, None, palette);
            let entries = scrollable(entries)
                .id(inner_scroller())
                .on_scroll(move |view| {
                    send(Event::Scrolled(Level::Submenu, view.absolute_offset().y))
                });
            let card = card(entries, place::SUBMENU, height, window, palette);
            layers = layers.push(pin(card).position(corner));
        }
        layers.into()
    }
}

/// The surface of a menu, no taller than the window.
fn card(
    entries: scrollable::Scrollable<'_, Message>,
    width: f32,
    height: f32,
    window: Size,
    palette: Palette,
) -> Element<'_, Message> {
    let bar = scrollable::Scrollbar::new().width(4).scroller_width(4);
    let entries = entries
        .direction(scrollable::Direction::Vertical(bar))
        .style(style::scroller(palette));
    let card = container(entries)
        .padding([place::PADDING, 0.0])
        .width(width)
        .height(height.min(place::room(window)))
        .style(move |theme| {
            let mut card = widget::floating(palette)(theme);
            card.border.radius = radius::CARD.into();
            card
        });
    opaque(card)
}

fn entries(
    items: &[Item],
    level: Level,
    marked: Option<usize>,
    open: Option<usize>,
    palette: Palette,
) -> Column<'_, Message> {
    let items = items.iter().enumerate().map(|(index, item)| match item {
        Item::Line => line(palette),
        Item::Entry(it) => {
            let marked = marked == Some(index) || open == Some(index);
            entry(it, marked, palette, level, index)
        }
    });
    Column::with_children(items).padding([0.0, place::PADDING])
}

fn line<'a>(palette: Palette) -> Element<'a, Message> {
    let line = container(gap().height(1))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(palette.border)),
            ..container::Style::default()
        });
    container(line)
        .height(place::LINE)
        .padding([(place::LINE - 1.0) / 2.0, space::S])
        .into()
}

fn entry(
    entry: &Entry,
    marked: bool,
    palette: Palette,
    level: Level,
    index: usize,
) -> Element<'_, Message> {
    const ICON: f32 = 15.0;
    let possible = !matches!(entry.does, Does::Nothing);
    let (color, tone) = if possible {
        (palette.text, palette.muted)
    } else {
        (
            palette.muted.scale_alpha(0.6),
            palette.muted.scale_alpha(0.4),
        )
    };
    let program = entry.program.as_ref();
    let icon: Element<'_, Message> = match entry.icon {
        _ if let Some(program) = program => program.picture(ICON + 1.0, palette),
        Some(Icon::Done) => style::icon(Icon::Done, ICON, palette.accent),
        Some(icon) => style::icon(icon, ICON, tone),
        None => gap().width(ICON).into(),
    };
    let words = |words: String, color| {
        let color = widget::distinct(color, &words);
        text(words)
            .size(13)
            .color(color)
            .wrapping(text::Wrapping::None)
    };
    let label = container(words(entry.label.clone(), color))
        .width(Length::Fill)
        .clip(true);
    let mut content: Row<'_, Message> = row![icon, label]
        .spacing(space::S + 2.0)
        .align_y(Alignment::Center);
    if let Does::Open(_) = entry.does {
        content = content.push(style::icon(Icon::Right, 13.0, tone));
    } else if !entry.keys.is_empty() {
        content = content.push(words(entry.keys.to_owned(), tone).size(12));
    }
    let fill = (marked && possible).then_some(palette.surface[2]);
    let content = button(container(content).center_y(Length::Fill))
        .width(Length::Fill)
        .height(place::ITEM)
        .padding(Padding::from([0.0, space::S]))
        .style(move |_, _| button::Style {
            background: fill.map(Background::Color),
            text_color: color,
            border: Border {
                radius: radius::CONTROL.into(),
                ..Border::default()
            },
            ..button::Style::default()
        })
        .on_press_maybe(possible.then_some(Message::Menu(Event::Pressed(level, index))));
    mouse_area(content)
        .on_enter(Message::Menu(Event::Over(level, index)))
        .into()
}
