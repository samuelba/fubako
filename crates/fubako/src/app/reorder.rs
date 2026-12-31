//! A column whose rows can be dragged into another order.
//!
//! The pointer stays with iced for that, unlike when files are dragged, which other windows are
//! to know about. The rows are told apart by the folders they stand for.

use fubako_core::Location;
use fubako_ui::{Palette, radius};
use iced::advanced::renderer::Quad;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key::Named};
use iced::{
    Border, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
};

/// How far the pointer moves before this is no click any more.
const SLACK: f32 = 5.0;
/// The line where the row would go.
const LINE: f32 = 2.0;

struct Reorder<'a, Message> {
    rows: Element<'a, Message>,
    keys: Vec<Location>,
    palette: Palette,
    /// Hears which row goes before which other one, or to the end.
    on_move: fn(Location, Option<Location>) -> Message,
}

/// `rows`, a column with a row for each of `keys`.
pub fn reorder<'a, Message: 'a>(
    rows: impl Into<Element<'a, Message>>,
    keys: Vec<Location>,
    palette: Palette,
    on_move: fn(Location, Option<Location>) -> Message,
) -> Element<'a, Message> {
    Element::new(Reorder {
        rows: rows.into(),
        keys,
        palette,
        on_move,
    })
}

#[derive(Debug, Default)]
enum Drag {
    #[default]
    None,
    /// The button is down on a row since the pointer was here.
    Held(Location, Point),
    /// A row follows the pointer, which is this far below its top.
    Moving(Location, f32),
    /// It was called off, and the button is still down.
    Over,
}

impl Drag {
    fn is_on(&self) -> bool {
        matches!(self, Self::Moving(..) | Self::Over)
    }
}

/// The place among `rows` that something dropped at this height goes to.
fn slot(rows: &[Rectangle], y: f32) -> usize {
    rows.iter().filter(|row| row.center_y() < y).count()
}

impl<Message> Reorder<'_, Message> {
    /// The row that moves, and where it would go, if that is elsewhere.
    fn target(&self, key: &Location, rows: &[Rectangle], y: f32) -> Option<(usize, usize)> {
        let from = self.keys.iter().position(|it| it == key)?;
        let to = slot(rows, y);
        (to != from && to != from + 1).then_some((from, to))
    }

    /// Follows the button and the pointer. True if the rows are not to know.
    fn follow(
        &self,
        drag: &mut Drag,
        event: &Event,
        rows: &[Rectangle],
        pointer: Option<Point>,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        match (event, &*drag) {
            (Event::Mouse(mouse::Event::CursorMoved { .. }), Drag::Held(key, from)) => {
                let Some(at) = pointer.filter(|at| at.distance(*from) > SLACK) else {
                    return false;
                };
                let own = self.keys.iter().position(|it| it == key);
                *drag = match own.and_then(|own| rows.get(own)) {
                    Some(row) => Drag::Moving(key.clone(), at.y.min(from.y).max(row.y) - row.y),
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
                    && let Some((_, to)) = pointer.and_then(|at| self.target(key, rows, at.y))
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

    /// The moving row at the pointer, and a line where it would go.
    fn draw_moving(
        &self,
        renderer: &mut Renderer,
        rows: &[Rectangle],
        (key, grip): (&Location, f32),
        pointer: Point,
        visible: Rectangle,
        draw_rows: impl FnOnce(&mut Renderer, &Rectangle),
    ) {
        let own = self.keys.iter().position(|it| it == key);
        let (Some(own), Some(first), Some(last)) =
            (own.and_then(|own| rows.get(own)), rows.first(), rows.last())
        else {
            return;
        };
        let palette = self.palette;
        let above = Vector::new(
            0.0,
            (pointer.y - grip).clamp(first.y, last.y.max(first.y)) - own.y,
        );
        let line = self.target(key, rows, pointer.y).map(|(_, to)| {
            let y = rows.get(to).map_or(last.y + last.height, |row| row.y);
            Rectangle {
                y: y - LINE / 2.0,
                height: LINE,
                ..*own
            }
        });
        let plain = |bounds| Quad {
            bounds,
            ..Quad::default()
        };
        renderer.with_layer(visible, |renderer| {
            renderer.fill_quad(plain(*own), palette.surface[0].scale_alpha(0.6));
            let card = Quad {
                bounds: *own + above,
                border: Border {
                    color: palette.border,
                    width: 1.0,
                    radius: radius::CONTROL.into(),
                },
                ..Quad::default()
            };
            renderer.fill_quad(card, palette.surface[2]);
        });
        let Some(shown) = (*own + above).intersection(&visible) else {
            return;
        };
        renderer.with_layer(shown, |renderer| {
            renderer.with_translation(above, |renderer| draw_rows(renderer, own));
        });
        if let Some(line) = line {
            renderer.with_layer(visible, |renderer| {
                renderer.fill_quad(plain(line), palette.accent);
            });
        }
    }
}

fn bounds_of(layout: Layout<'_>) -> Vec<Rectangle> {
    layout.children().map(|row| row.bounds()).collect()
}

impl<Message> Widget<Message, Theme, Renderer> for Reorder<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Drag>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Drag::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.rows)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.rows));
    }

    fn size(&self) -> Size<Length> {
        self.rows.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let rows = self.rows.as_widget_mut();
        rows.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let rows = self.rows.as_widget_mut();
        rows.operate(&mut tree.children[0], layout, renderer, operation);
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
        let bounds = bounds_of(layout);
        let drag = tree.state.downcast_mut::<Drag>();
        // Outside of the sidebar the pointer still leads the row.
        let pointer = cursor.land().position();
        let alone = self.follow(drag, event, &bounds, pointer, shell);
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event {
            let row = |at: &Point| bounds.iter().position(|row| row.contains(*at));
            let pressed = cursor.position().and_then(|at| Some((row(&at)?, at)));
            let pressed = pressed.and_then(|(row, at)| Some((self.keys.get(row)?, at)));
            *drag = pressed.map_or(Drag::None, |(key, at)| Drag::Held(key.clone(), at));
        }
        // The button that was pressed is to notice that it is not any more, but not as a click.
        let cursor = if alone {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        self.rows.as_widget_mut().update(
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
        let rows = self.rows.as_widget();
        let child = &tree.children[0];
        let drag = tree.state.downcast_ref::<Drag>();
        if !drag.is_on() {
            rows.draw(child, renderer, theme, style, layout, cursor, viewport);
            return;
        }
        let nowhere = mouse::Cursor::Unavailable;
        rows.draw(child, renderer, theme, style, layout, nowhere, viewport);
        if let Drag::Moving(key, grip) = drag
            && let Some(pointer) = cursor.land().position()
        {
            let bounds = bounds_of(layout);
            let moving = (key, *grip);
            self.draw_moving(
                renderer,
                &bounds,
                moving,
                pointer,
                *viewport,
                |renderer, own| {
                    rows.draw(child, renderer, theme, style, layout, nowhere, own);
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
        if let Drag::Moving(..) = tree.state.downcast_ref::<Drag>() {
            return mouse::Interaction::Grabbing;
        }
        let rows = self.rows.as_widget();
        rows.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let rows = self.rows.as_widget_mut();
        rows.overlay(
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
    use iced::widget::{Column, button, text};
    use iced_test::Simulator;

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
            KEYS.map(Location::local).into(),
            Palette::DARK,
            |key, before| Told::Moved(key.display(), before.map(|it| it.display())),
        )
    }

    /// Presses at the first height, goes to the others, and lets go at the last.
    fn drag(heights: &[f32], escape: bool) -> Vec<Told> {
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
}
