//! Dragging files over the window. The compositor keeps the pointer to itself during a drag and
//! only tells where it is, so [`pointed`] hands that on as if it were the pointer, and every
//! [`zone`] says when it is over it.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};

/// What a wrapper does beyond passing everything on.
enum Role<'a, Message> {
    /// Says that the pointer is here, if anywhere.
    Pointer(Option<Point>),
    /// Tells when the pointer comes and goes during a drag.
    Zone(bool, Box<dyn Fn(bool) -> Message + 'a>),
}

struct Wrapper<'a, Message> {
    content: Element<'a, Message>,
    role: Role<'a, Message>,
}

/// `content` with files dragged over it `at` a point of the window.
pub fn pointed<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    at: Option<Point>,
) -> Element<'a, Message> {
    Element::new(Wrapper {
        content: content.into(),
        role: Role::Pointer(at),
    })
}

/// `content` that files can be dropped on while there is a `drag`.
pub fn zone<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    drag: bool,
    on_over: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Wrapper {
        content: content.into(),
        role: Role::Zone(drag, Box::new(on_over)),
    })
}

/// The pointer is over the zone.
#[derive(Default)]
struct Over(bool);

impl<Message> Wrapper<'_, Message> {
    fn cursor(&self, cursor: mouse::Cursor) -> mouse::Cursor {
        match self.role {
            Role::Pointer(Some(at)) => mouse::Cursor::Available(at),
            _ => cursor,
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Wrapper<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Over>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Over::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = self.content.as_widget_mut();
        content.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let content = self.content.as_widget_mut();
        content.operate(&mut tree.children[0], layout, renderer, operation);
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
        let cursor = self.cursor(cursor);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if let Role::Zone(drag, on_over) = &self.role {
            let was = tree.state.downcast_mut::<Over>();
            let over = *drag && cursor.is_over(layout.bounds());
            // With the drag gone there is nobody to tell.
            if was.0 != over && *drag {
                shell.publish(on_over(over));
            }
            was.0 = over;
        }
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
        let (content, cursor) = (self.content.as_widget(), self.cursor(cursor));
        let tree = &tree.children[0];
        content.draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let (content, cursor) = (self.content.as_widget(), self.cursor(cursor));
        content.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let content = self.content.as_widget_mut();
        content.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
