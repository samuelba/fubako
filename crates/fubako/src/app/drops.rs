//! Wrappers for parts of the window that pass on what the compositor tells Fubako but not iced.
//!
//! Dragging files over the window. The compositor keeps the pointer to itself during a drag and
//! only tells where it is, so [`pointed`] hands that on as if it were the pointer, and every
//! [`zone`] says when it is over it.

use crate::desktop::transfer::Device;
use iced::advanced::clipboard;
use iced::advanced::mouse::{Click, click};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};

/// What a wrapper does beyond passing everything on.
enum Role<'a, Message> {
    /// Says that the pointer is here, if anywhere.
    Pointer(Option<Point>),
    /// Tells when the pointer comes and goes during a drag.
    Zone(bool, Box<dyn Fn(bool) -> Message + 'a>),
    /// Tells where in the window the right button is pressed.
    Menu(Box<dyn Fn(Point) -> Message + 'a>),
    /// Lets text fields copy and paste through this device.
    Pasting(Option<&'a Device>),
    /// Takes double clicks from the content, if there is something to tell.
    DoubleClick(Option<Box<dyn Fn() -> Message + 'a>>),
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

/// `content` that has context menus, which are to know where they were asked for. What was asked
/// about is told by the content itself, before this.
pub fn menus<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    on_menu: impl Fn(Point) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Wrapper {
        content: content.into(),
        role: Role::Menu(Box::new(on_menu)),
    })
}

/// `content` whose text fields use the clipboard through `device`. GNOME tells only the newest
/// device of a program what is on the clipboard, and that is not the one iced has. What iced copies
/// is gone once the window closes.
pub fn pasting<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    device: Option<&'a Device>,
) -> Element<'a, Message> {
    Element::new(Wrapper {
        content: content.into(),
        role: Role::Pasting(device),
    })
}

/// `content` that a double click does something to as a whole. The content may become another
/// between the clicks.
pub fn double_click<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    on_double_click: Option<impl Fn() -> Message + 'a>,
) -> Element<'a, Message> {
    Element::new(Wrapper {
        content: content.into(),
        role: Role::DoubleClick(on_double_click.map(|told| Box::new(told) as Box<_>)),
    })
}

struct Pasting<'a> {
    device: Option<&'a Device>,
    usual: &'a mut dyn Clipboard,
}

impl Clipboard for Pasting<'_> {
    fn read(&self, kind: clipboard::Kind) -> Option<String> {
        let device = self.device.filter(|_| kind == clipboard::Kind::Standard);
        let text = device.and_then(Device::paste_text);
        text.or_else(|| self.usual.read(kind))
    }

    fn write(&mut self, kind: clipboard::Kind, contents: String) {
        let device = self.device.filter(|_| kind == clipboard::Kind::Standard);
        let copied = device.is_some_and(|device| device.copy_text(contents.clone()).is_ok());
        if !copied {
            self.usual.write(kind, contents);
        }
    }
}

#[derive(Default)]
struct State {
    /// The pointer is over the zone.
    over: bool,
    last_click: Option<Click>,
}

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
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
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
        if let Role::DoubleClick(on_double_click) = &self.role
            && let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && let Some(at) = cursor.position_over(layout.bounds())
        {
            let state = tree.state.downcast_mut::<State>();
            let click = Click::new(at, mouse::Button::Left, state.last_click);
            state.last_click = Some(click);
            if click.kind() != click::Kind::Single
                && let Some(message) = on_double_click
            {
                shell.publish(message());
                shell.capture_event();
                return;
            }
        }
        let mut clipboard = Pasting {
            device: match self.role {
                Role::Pasting(device) => device,
                _ => None,
            },
            usual: clipboard,
        };
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            &mut clipboard,
            shell,
            viewport,
        );
        if let Role::Menu(on_menu) = &self.role
            && let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(at) = cursor.position_over(layout.bounds())
        {
            shell.publish(on_menu(at));
        }
        if let Role::Zone(drag, on_over) = &self.role {
            let state = tree.state.downcast_mut::<State>();
            let over = *drag && cursor.is_over(layout.bounds());
            // With the drag gone there is nobody to tell.
            if state.over != over && *drag {
                shell.publish(on_over(over));
            }
            state.over = over;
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
