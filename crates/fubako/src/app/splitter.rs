//! The border between two parts of the window, which can be dragged.

use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, renderer};
use iced::mouse::{self, Button};
use iced::{Background, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme};

/// How wide it is to the pointer. The line in it is much thinner.
pub const WIDTH: f32 = 7.0;

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub line: Color,
    /// The line while it is dragged.
    pub held: Color,
    /// What is right of the line, as the part of the window there has it.
    pub ground: Color,
}

struct Splitter<'a, Message> {
    colors: Colors,
    on_drag: Box<dyn Fn(f32) -> Message + 'a>,
    on_drop: Message,
}

/// Tells to which x of the window it is dragged, and when it is let go.
pub fn splitter<'a, Message: Clone + 'a>(
    colors: Colors,
    on_drag: impl Fn(f32) -> Message + 'a,
    on_drop: Message,
) -> Element<'a, Message> {
    Element::new(Splitter {
        colors,
        on_drag: Box::new(on_drag),
        on_drop,
    })
}

/// How far from its left side it is held.
#[derive(Default)]
struct Held(Option<f32>);

impl<Message: Clone> Widget<Message, Theme, Renderer> for Splitter<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Held>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Held::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(WIDTH), Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, WIDTH, Length::Fill)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let held = tree.state.downcast_mut::<Held>();
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(Button::Left)) => {
                if let Some(at) = cursor.position_over(bounds) {
                    held.0 = Some(at.x - bounds.x);
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let (Some(offset), Some(at)) = (held.0, cursor.position()) {
                    shell.publish((self.on_drag)(at.x - offset));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(Button::Left)) if held.0.take().is_some() => {
                shell.publish(self.on_drop.clone());
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let held = tree.state.downcast_ref::<Held>().0.is_some();
        if held || cursor.is_over(layout.bounds()) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let held = tree.state.downcast_ref::<Held>().0.is_some();
        let (width, color) = if held {
            (2.0, self.colors.held)
        } else {
            (1.0, self.colors.line)
        };
        let line = Rectangle { width, ..bounds };
        for (bounds, color) in [(bounds, self.colors.ground), (line, color)] {
            let quad = renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, Background::Color(color));
        }
    }
}
