//! A column or a row whose items can be dragged into another order.
//!
//! The pointer stays with iced for that, unlike when files are dragged, which other windows are
//! to know about. The items are told apart by the keys they stand for.

use fubako_ui::{Palette, radius};
use iced::advanced::renderer::Quad;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key::Named};
use iced::{
    Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
};

/// How far the pointer moves before this is no click any more.
const SLACK: f32 = 5.0;
/// The line where the item would go.
const LINE: f32 = 2.0;

/// The way the items follow each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Down,
    Across,
}

impl Axis {
    fn of(self, point: Point) -> f32 {
        match self {
            Self::Down => point.y,
            Self::Across => point.x,
        }
    }

    /// Where `item` starts and ends.
    fn span(self, item: &Rectangle) -> (f32, f32) {
        let start = self.of(item.position());
        match self {
            Self::Down => (start, start + item.height),
            Self::Across => (start, start + item.width),
        }
    }

    fn vector(self, length: f32) -> Vector {
        match self {
            Self::Down => Vector::new(0.0, length),
            Self::Across => Vector::new(length, 0.0),
        }
    }

    /// A line across the way at this place, as long as `item` is wide.
    fn line(self, at: f32, item: &Rectangle) -> Rectangle {
        let start = at - LINE / 2.0;
        match self {
            Self::Down => Rectangle {
                y: start,
                height: LINE,
                ..*item
            },
            Self::Across => Rectangle {
                x: start,
                width: LINE,
                ..*item
            },
        }
    }
}

struct Reorder<'a, Key, Message> {
    items: Element<'a, Message>,
    axis: Axis,
    keys: Vec<Key>,
    /// The color they lie on.
    ground: Color,
    palette: Palette,
    /// Hears which item goes before which other one, or to the end.
    on_move: fn(Key, Option<Key>) -> Message,
}

/// `items`, a column or a row with one for each of `keys`. What comes after those stays there.
pub fn reorder<'a, Key: Clone + PartialEq + 'static, Message: 'a>(
    items: impl Into<Element<'a, Message>>,
    axis: Axis,
    keys: Vec<Key>,
    (ground, palette): (Color, Palette),
    on_move: fn(Key, Option<Key>) -> Message,
) -> Element<'a, Message> {
    Element::new(Reorder {
        items: items.into(),
        axis,
        keys,
        ground,
        palette,
        on_move,
    })
}

#[derive(Debug, Default)]
enum Drag<Key> {
    #[default]
    None,
    /// The button is down on an item since the pointer was here.
    Held(Key, Point),
    /// An item follows the pointer, which is this far from its start.
    Moving(Key, f32),
    /// It was called off, and the button is still down.
    Over,
}

impl<Key> Drag<Key> {
    fn is_on(&self) -> bool {
        matches!(self, Self::Moving(..) | Self::Over)
    }
}

impl<Key: Clone + PartialEq, Message> Reorder<'_, Key, Message> {
    /// The bounds of the items that can be moved.
    fn bounds(&self, layout: Layout<'_>) -> Vec<Rectangle> {
        let items = layout.children().take(self.keys.len());
        items.map(|item| item.bounds()).collect()
    }

    /// Where the item goes that is let go here, if that is elsewhere.
    fn target(&self, key: &Key, bounds: &[Rectangle], at: Point) -> Option<usize> {
        let from = self.keys.iter().position(|it| it == key)?;
        let passed = |item: &&Rectangle| self.axis.of(item.center()) < self.axis.of(at);
        let to = bounds.iter().filter(passed).count();
        (to != from && to != from + 1).then_some(to)
    }

    /// The place between two items where one would go.
    fn gap(&self, bounds: &[Rectangle], to: usize) -> Option<f32> {
        let before = to.checked_sub(1).and_then(|it| bounds.get(it));
        let end = before.map(|item| self.axis.span(item).1);
        let start = bounds.get(to).map(|item| self.axis.span(item).0);
        match (end, start) {
            (Some(end), Some(start)) => Some(f32::midpoint(end, start)),
            (end, start) => end.or(start),
        }
    }

    /// Follows the button and the pointer. True if the items are not to know.
    fn follow(
        &self,
        drag: &mut Drag<Key>,
        event: &Event,
        bounds: &[Rectangle],
        pointer: Option<Point>,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        match (event, &*drag) {
            (Event::Mouse(mouse::Event::CursorMoved { .. }), Drag::Held(key, from)) => {
                if pointer.is_none_or(|at| at.distance(*from) <= SLACK) {
                    return false;
                }
                let own = self.keys.iter().position(|it| it == key);
                *drag = match own.and_then(|own| bounds.get(own)) {
                    Some(item) => {
                        let grip = self.axis.of(*from) - self.axis.span(item).0;
                        Drag::Moving(key.clone(), grip)
                    }
                    None => Drag::Over,
                };
                shell.request_redraw();
            }
            (Event::Mouse(mouse::Event::CursorMoved { .. }), Drag::Moving(..)) => {
                shell.request_redraw();
            }
            (
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(Named::Escape),
                    ..
                }),
                Drag::Moving(..),
            ) => {
                *drag = Drag::Over;
                shell.request_redraw();
                shell.capture_event();
            }
            (Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)), _) => {
                let done = std::mem::take(drag);
                if let Drag::Moving(key, _) = &done
                    && let Some(to) = pointer.and_then(|at| self.target(key, bounds, at))
                {
                    shell.publish((self.on_move)(key.clone(), self.keys.get(to).cloned()));
                }
                if done.is_on() {
                    shell.request_redraw();
                    shell.capture_event();
                }
                return done.is_on();
            }
            _ => {}
        }
        drag.is_on()
    }

    /// The moving item at the pointer, and a line where it would go.
    fn draw_moving(
        &self,
        renderer: &mut Renderer,
        bounds: &[Rectangle],
        (key, grip): (&Key, f32),
        pointer: Point,
        visible: Rectangle,
        draw_items: impl FnOnce(&mut Renderer, &Rectangle),
    ) {
        let own = self.keys.iter().position(|it| it == key);
        let (Some(own), Some(first), Some(last)) = (
            own.and_then(|own| bounds.get(own)),
            bounds.first(),
            bounds.last(),
        ) else {
            return;
        };
        let palette = self.palette;
        let start = |item| self.axis.span(item).0;
        let place =
            (self.axis.of(pointer) - grip).clamp(start(first), start(last).max(start(first)));
        let shift = self.axis.vector(place - start(own));
        let gap = self.target(key, bounds, pointer);
        let gap = gap.and_then(|to| self.gap(bounds, to));
        let line = gap.map(|at| self.axis.line(at, own));
        let plain = |bounds| Quad {
            bounds,
            ..Quad::default()
        };
        renderer.with_layer(visible, |renderer| {
            renderer.fill_quad(plain(*own), self.ground.scale_alpha(0.6));
            let card = Quad {
                bounds: *own + shift,
                border: Border {
                    color: palette.border,
                    width: 1.0,
                    radius: radius::CONTROL.into(),
                },
                ..Quad::default()
            };
            renderer.fill_quad(card, palette.surface[2]);
        });
        let Some(shown) = (*own + shift).intersection(&visible) else {
            return;
        };
        renderer.with_layer(shown, |renderer| {
            renderer.with_translation(shift, |renderer| draw_items(renderer, own));
        });
        if let Some(line) = line {
            renderer.with_layer(visible, |renderer| {
                renderer.fill_quad(plain(line), palette.accent);
            });
        }
    }
}

impl<Key, Message> Widget<Message, Theme, Renderer> for Reorder<'_, Key, Message>
where
    Key: Clone + PartialEq + 'static,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Drag<Key>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Drag::<Key>::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.items)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.items));
    }

    fn size(&self) -> Size<Length> {
        self.items.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let items = self.items.as_widget_mut();
        items.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let items = self.items.as_widget_mut();
        items.operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = self.bounds(layout);
        let drag = tree.state.downcast_mut::<Drag<Key>>();
        // Beside the items the pointer still leads the one that moves.
        let pointer = cursor.land().position();
        let alone = self.follow(drag, event, &bounds, pointer, shell);
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event {
            let item = |at: &Point| bounds.iter().position(|item| item.contains(*at));
            let pressed = cursor.position().and_then(|at| Some((item(&at)?, at)));
            let pressed = pressed.and_then(|(item, at)| Some((self.keys.get(item)?, at)));
            *drag = pressed.map_or(Drag::None, |(key, at)| Drag::Held(key.clone(), at));
        }
        // The button that was pressed is to notice that it is not any more, but not as a click.
        let cursor = if alone {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        self.items.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let items = self.items.as_widget();
        let child = &tree.children[0];
        let drag = tree.state.downcast_ref::<Drag<Key>>();
        if !drag.is_on() {
            items.draw(child, renderer, theme, style, layout, cursor, viewport);
            return;
        }
        let nowhere = mouse::Cursor::Unavailable;
        items.draw(child, renderer, theme, style, layout, nowhere, viewport);
        if let Drag::Moving(key, grip) = drag
            && let Some(pointer) = cursor.land().position()
        {
            let bounds = self.bounds(layout);
            let moving = (key, *grip);
            self.draw_moving(
                renderer,
                &bounds,
                moving,
                pointer,
                *viewport,
                |renderer, own| {
                    items.draw(child, renderer, theme, style, layout, nowhere, own);
                },
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if let Drag::Moving(..) = tree.state.downcast_ref::<Drag<Key>>() {
            return mouse::Interaction::Grabbing;
        }
        let items = self.items.as_widget();
        items.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let items = self.items.as_widget_mut();
        items.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::{Column, Row, button, text};
    use iced_test::Simulator;

    use fubako_core::Location;

    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    enum Told {
        Clicked(usize),
        Moved(String, Option<String>),
    }

    const KEYS: [&str; 3] = ["/a", "/b", "/c"];

    fn rows() -> Element<'static, Told> {
        let row = |index| {
            button(text("row"))
                .height(30)
                .width(100)
                .on_press(Told::Clicked(index))
                .into()
        };
        reorder(
            Column::with_children((0..KEYS.len()).map(row)),
            Axis::Down,
            KEYS.map(Location::local).into(),
            (Color::BLACK, Palette::DARK),
            |key, before| Told::Moved(key.display(), before.map(|it| it.display())),
        )
    }

    /// Presses at the first height, goes to the others, and lets go at the last.
    fn drag(heights: &[f32], escape: bool) -> Vec<Told> {
        let _alone = crate::app::preview::alone();
        let mut window = Simulator::new(rows());
        let button = |window: &mut Simulator<'_, Told>, event| {
            let _ = window.simulate([Event::Mouse(event)]);
        };
        let left = mouse::Button::Left;
        window.point_at(Point::new(20.0, heights[0]));
        button(&mut window, mouse::Event::ButtonPressed(left));
        for height in &heights[1..] {
            // Beside the rows too.
            let position = Point::new(300.0, *height);
            window.point_at(position);
            button(&mut window, mouse::Event::CursorMoved { position });
        }
        if escape {
            let _ = window.tap_key(keyboard::Key::Named(Named::Escape));
        }
        button(&mut window, mouse::Event::ButtonReleased(left));
        window.into_messages().collect()
    }

    fn moved(key: &str, before: Option<&str>) -> Vec<Told> {
        vec![Told::Moved(key.to_owned(), before.map(str::to_owned))]
    }

    #[test]
    fn a_row_goes_where_it_is_let_go() {
        assert_eq!(drag(&[10.0, 40.0, 55.0], false), moved("/a", Some("/c")));
        assert_eq!(drag(&[10.0, 500.0], false), moved("/a", None));
        assert_eq!(drag(&[80.0, -50.0], false), moved("/c", Some("/a")));
    }

    #[test]
    fn a_row_that_stays_is_neither_moved_nor_clicked() {
        assert_eq!(drag(&[40.0, 60.0, 50.0], false), []);
        assert_eq!(drag(&[10.0, 80.0], true), [], "it was called off");
    }

    #[test]
    fn a_click_is_still_one() {
        assert_eq!(drag(&[40.0], false), [Told::Clicked(1)]);
    }

    #[test]
    fn what_follows_the_items_of_a_row_stays_there() {
        let moved = |from: f32, to: f32| {
            let item = |label| button(text(label)).width(100).height(30).into();
            let row = Row::with_children(["1", "2", "more"].map(item)).spacing(4);
            let row = reorder(
                row,
                Axis::Across,
                vec![1, 2],
                (Color::BLACK, Palette::DARK),
                |key, before| (key, before),
            );
            let _alone = crate::app::preview::alone();
            let mut window: Simulator<'_, (i32, Option<i32>)> = Simulator::new(row);
            let left = mouse::Button::Left;
            window.point_at(Point::new(from, 15.0));
            let _ = window.simulate([Event::Mouse(mouse::Event::ButtonPressed(left))]);
            let position = Point::new(to, 300.0);
            window.point_at(position);
            let _ = window.simulate([
                Event::Mouse(mouse::Event::CursorMoved { position }),
                Event::Mouse(mouse::Event::ButtonReleased(left)),
            ]);
            window.into_messages().collect::<Vec<_>>()
        };
        assert_eq!(moved(20.0, 290.0), [(1, None)], "behind the last item");
        assert_eq!(moved(150.0, 10.0), [(2, Some(1))]);
        assert_eq!(moved(250.0, 10.0), [], "it is none of them");
    }
}
