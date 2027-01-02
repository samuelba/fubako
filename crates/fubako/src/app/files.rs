//! The view of a folder's files. It draws only what is in sight, so a folder of any size scrolls
//! alike, and tells what the pointer does; [`Folder`] decides what that means.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use fubako_core::{Entry, Guard, Location};
use fubako_ui::icon::Icon;
use fubako_ui::widget::mix;
use fubako_ui::{Palette, radius, space};
use iced::advanced::image::{Image, Renderer as _};
use iced::advanced::svg::{Renderer as _, Svg};
use iced::advanced::text::Alignment;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, renderer};
use iced::keyboard::{self, Modifiers};
use iced::mouse::{self, Button};
use iced::{
    Background, Border, Color, Element, Event as Input, Length, Point, Rectangle, Renderer, Size,
    Theme, Vector, window,
};

use super::columns::{self, Column};
use super::folder::Folder;
use super::geometry::{BAR, BESIDE_BAR, Geometry, Hit, LINE, NAME_LINES, TEXT};
use super::icons::Picture;
use super::label::{Labels, Setting};
use super::thumbs::Thumb;
use crate::storage::views::Mode;

/// How far the pointer moves before a press is a drag.
const DRAG_START: f32 = 6.0;
/// How long after a press another one makes a double click, and how far from it.
const DOUBLE: Duration = Duration::from_millis(400);
const DOUBLE_REACH: f32 = 6.0;
/// How long after a click on a name it is taken not to become a double click.
const NAMING: Duration = Duration::from_millis(500);
/// A click this soon after the window came to the front was for that.
const TO_FRONT: Duration = Duration::from_millis(200);
/// The pixels a line of the wheel scrolls.
const WHEEL: f32 = 60.0;

/// How names are set in the grid.
const IN_GRID: Setting = Setting {
    size: TEXT,
    align: Alignment::Center,
    lines: NAME_LINES,
};

/// And in the list.
const IN_LIST: Setting = Setting {
    size: TEXT,
    align: Alignment::Left,
    lines: 1,
};

/// What files can be dropped on here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    File(usize),
    /// The space beside the files.
    Folder,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The view has this much room.
    Resized(Size),
    Scrolled(f32),
    Pressed(Option<usize>, Modifiers),
    /// Pressed and let go again without dragging.
    Clicked(Option<usize>, Modifiers),
    /// A selected file was clicked with Ctrl, to select it no longer.
    Unpicked(usize),
    /// The name of the only selected file was clicked, and no double click came of it.
    NameClicked(usize),
    Opened(usize),
    MiddleClicked(usize),
    /// The context menu is wanted for a file or the folder, at a point of the window.
    Menu(Option<usize>, Point),
    /// It is wanted by key, for what is selected.
    MenuByKey(Point),
    /// A file is being dragged.
    Dragged(usize),
    BandStarted(Modifiers),
    BandStretched(Rectangle),
    BandEnded,
    /// Files are dragged over a file or the space beside them, or no longer over the view.
    Over(Option<Spot>),
    /// Larger or smaller icons.
    Zoomed(isize),
}

impl<Message> std::fmt::Debug for Files<'_, Message> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Files")
            .field("location", &self.folder.location)
            .finish_non_exhaustive()
    }
}

type Icons<'a> = Box<dyn Fn(&Entry, f32) -> Picture + 'a>;
type Pictures<'a> = Box<dyn Fn(&Entry) -> Option<&'a Thumb> + 'a>;
type Badges<'a> = Box<dyn Fn(&Entry) -> Option<(Icon, Color)> + 'a>;

#[allow(clippy::struct_excessive_bools)] // each is set on its own
pub struct Files<'a, Message> {
    folder: &'a Folder,
    palette: Palette,
    /// The keyboard goes here, so its place is marked.
    focused: bool,
    /// A click on the name of the selected file is told.
    nameable: bool,
    /// The pane is not the one in use.
    dimmed: bool,
    /// Files are being dragged over the window.
    drag: bool,
    /// What a drop would go into: one of the folders, or the one shown.
    target: Option<Spot>,
    /// The files cut, which show faded.
    cut: &'a HashSet<Location>,
    /// The icon of a file for this size.
    icon: Icons<'a>,
    /// The picture of a file, in place of its icon.
    thumb: Pictures<'a>,
    /// How a file is synced, for a corner of its icon.
    badge: Badges<'a>,
    favorite: Box<dyn Fn(&Entry) -> bool + 'a>,
    /// The pixels to a unit of the window.
    scale: f32,
    on_event: Box<dyn Fn(Event) -> Message + 'a>,
}

impl<'a, Message> Files<'a, Message> {
    pub fn new(
        folder: &'a Folder,
        palette: Palette,
        cut: &'a HashSet<Location>,
        icon: impl Fn(&Entry, f32) -> Picture + 'a,
        on_event: impl Fn(Event) -> Message + 'a,
    ) -> Self {
        Self {
            folder,
            palette,
            focused: true,
            nameable: false,
            dimmed: false,
            drag: false,
            target: None,
            cut,
            icon: Box::new(icon),
            thumb: Box::new(|_| None),
            badge: Box::new(|_| None),
            favorite: Box::new(|_| false),
            scale: 1.0,
            on_event: Box::new(on_event),
        }
    }

    pub fn dimmed(self, dimmed: bool) -> Self {
        Self { dimmed, ..self }
    }

    pub fn focused(self, focused: bool) -> Self {
        Self { focused, ..self }
    }

    /// Tells of a click on the name of the selected file.
    pub fn nameable(self, nameable: bool) -> Self {
        Self { nameable, ..self }
    }

    /// With a picture for the files that `thumb` has one for, in a window with this scale.
    pub fn pictured(self, thumb: impl Fn(&Entry) -> Option<&'a Thumb> + 'a, scale: f32) -> Self {
        Self {
            thumb: Box::new(thumb),
            scale,
            ..self
        }
    }

    /// With a badge on the files that `badge` has one for.
    pub fn marked(self, badge: impl Fn(&Entry) -> Option<(Icon, Color)> + 'a) -> Self {
        Self {
            badge: Box::new(badge),
            ..self
        }
    }

    /// With a star on the files that are a `favorite`.
    pub fn starred(self, favorite: impl Fn(&Entry) -> bool + 'a) -> Self {
        Self {
            favorite: Box::new(favorite),
            ..self
        }
    }

    /// With files dragged over the window, which would go into `target`.
    pub fn dragged(self, target: Option<Spot>) -> Self {
        Self {
            drag: true,
            target,
            ..self
        }
    }
}

/// A press of the left button.
#[derive(Debug, Clone, Copy)]
struct Click {
    at: Point,
    time: Instant,
    /// How many there were in a row; the third begins no double click.
    count: u8,
}

impl Click {
    fn after(previous: Option<Self>, at: Point, time: Instant) -> Self {
        let in_a_row = |click: &Self| {
            click.at.distance(at) < DOUBLE_REACH && time.duration_since(click.time) <= DOUBLE
        };
        let count = match previous.filter(in_a_row).map(|click| click.count) {
            None => 1,
            Some(2) => 3,
            Some(_) => 2,
        };
        Self { at, time, count }
    }
}

/// What the pressed left button is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    /// Nothing yet: it went down on this, at this point of the window.
    Down(Option<Hit>, Point),
    /// Stretching a rubber band from this point of the folder.
    Band(Point),
    /// Moving the scrollbar, held this far below its top.
    Bar(f32),
}

#[derive(Default)]
struct State {
    labels: Labels,
    modifiers: Modifiers,
    press: Option<Press>,
    last_click: Option<Click>,
    /// The press is with Ctrl on a file that was selected before.
    unpicks: bool,
    /// The press is on the name of the file that was the only one selected before.
    on_name: bool,
    /// The file whose name was clicked, and when that is told.
    naming: Option<(usize, Instant)>,
    /// When the window came to the front.
    in_front: Option<Instant>,
    /// The band as last told.
    band: Option<Rectangle>,
    /// What files are dragged over, as last told.
    over: Option<Spot>,
}

/// What drawing the files takes besides the files.
struct Scene<'a> {
    labels: &'a Labels,
    geometry: Geometry,
    columns: Vec<(Column, f32)>,
    /// The place of the view in the window.
    view: Rectangle,
    /// From places in the folder to those in the window.
    shift: Vector,
}

pub fn name_end(columns: &[(Column, f32)]) -> f32 {
    columns.first().map_or(0.0, |(_, width)| *width)
}

/// The scrollbar's handle within the view, if there is anything to scroll.
fn handle(geometry: &Geometry, bounds: Rectangle, scroll: f32) -> Option<Rectangle> {
    let furthest = geometry.furthest();
    if furthest <= 0.0 {
        return None;
    }
    let height = (bounds.height * bounds.height / geometry.height()).max(32.0);
    let height = height.min(bounds.height);
    Some(Rectangle {
        x: bounds.x + bounds.width - BAR + BESIDE_BAR,
        y: bounds.y + (bounds.height - height) * scroll / furthest,
        width: BAR - 2.0 * BESIDE_BAR,
        height,
    })
}

fn band(from: Point, to: Point) -> Rectangle {
    Rectangle {
        x: from.x.min(to.x),
        y: from.y.min(to.y),
        width: (from.x - to.x).abs(),
        height: (from.y - to.y).abs(),
    }
}

impl<Message> Files<'_, Message> {
    fn columns(&self, width: f32) -> Vec<(Column, f32)> {
        columns::of(self.folder, width)
    }

    /// The file under `pointer`, a point of the window.
    fn hit(
        &self,
        renderer: &Renderer,
        labels: &Labels,
        bounds: Rectangle,
        pointer: Point,
    ) -> Option<Hit> {
        let geometry = self.folder.geometry();
        let point = self.inside(bounds, pointer);
        let hit = geometry.at(point, name_end(&self.columns(bounds.width)))?;
        let grid = self.folder.view.mode == Mode::Grid;
        let on_it = || {
            self.tile(renderer, labels, &geometry, hit.position)
                .contains(point)
        };
        (!grid || on_it()).then_some(hit)
    }

    /// The ground of a file in the grid.
    fn tile(
        &self,
        renderer: &Renderer,
        labels: &Labels,
        geometry: &Geometry,
        position: usize,
    ) -> Rectangle {
        let name = self.folder.entry(position).title();
        let width = geometry.name_place(position, 0.0).width;
        geometry.tile(position, labels.size(renderer, name, IN_GRID, width))
    }

    /// Whether a click there is on the name of the only selected file.
    fn is_on_name(
        &self,
        renderer: &Renderer,
        labels: &Labels,
        bounds: Rectangle,
        pointer: Point,
        position: usize,
    ) -> bool {
        const AROUND: f32 = 3.0;
        if !self.folder.is_selected(position) || self.folder.selected_count() != 1 {
            return false;
        }
        let columns = self.columns(bounds.width);
        let place = self.folder.geometry();
        let place = place.name_place(position, name_end(&columns));
        let list = self.folder.view.mode == Mode::List;
        let setting = if list { IN_LIST } else { IN_GRID };
        let name = self.folder.entry(position).title();
        let size = labels.size(renderer, name, setting, place.width);
        let name = Rectangle {
            x: if list {
                place.x
            } else {
                place.center_x() - size.width / 2.0
            },
            width: size.width.min(place.width),
            height: if list { place.height } else { size.height },
            ..place
        };
        name.expand(AROUND).contains(self.inside(bounds, pointer))
    }

    /// A point of the window as one of the folder.
    fn inside(&self, bounds: Rectangle, pointer: Point) -> Point {
        Point::new(
            pointer.x - bounds.x,
            pointer.y - bounds.y + self.folder.scroll,
        )
    }

    /// Where a menu opens by key: at the selected file, or in the corner.
    fn menu_place(&self, bounds: Rectangle) -> Point {
        let corner = Point::new(bounds.x + space::L, bounds.y + space::L);
        let selected = |position: &usize| self.folder.is_selected(*position);
        let Some(position) = self.folder.cursor().filter(selected) else {
            return corner;
        };
        let icon = self.folder.geometry().icon_place(position);
        let below = icon.center_y() - self.folder.scroll;
        Point::new(
            bounds.x + icon.center_x(),
            bounds.y + below.clamp(0.0, bounds.height),
        )
    }

    fn tell(&self, shell: &mut Shell<'_, Message>, event: Event) {
        shell.publish((self.on_event)(event));
    }

    fn press(
        &self,
        renderer: &Renderer,
        state: &mut State,
        shell: &mut Shell<'_, Message>,
        bounds: Rectangle,
        pointer: Point,
    ) {
        let geometry = self.folder.geometry();
        if pointer.x > bounds.x + bounds.width - BAR
            && let Some(handle) = handle(&geometry, bounds, self.folder.scroll)
        {
            let below = pointer.y - handle.y;
            let held = if (0.0..=handle.height).contains(&below) {
                below
            } else {
                handle.height / 2.0
            };
            state.press = Some(Press::Bar(held));
            self.move_bar(shell, &geometry, bounds, pointer, held);
            return;
        }
        let hit = self.hit(renderer, &state.labels, bounds, pointer);
        let click = Click::after(state.last_click, pointer, Instant::now());
        state.last_click = Some(click);
        state.press = Some(Press::Down(hit, pointer));
        let plain = !state.modifiers.command() && !state.modifiers.shift();
        state.unpicks = state.modifiers.control()
            && !state.modifiers.shift()
            && hit.is_some_and(|hit| self.folder.is_selected(hit.position));
        let to_front = state.in_front.is_some_and(|at| at.elapsed() < TO_FRONT);
        state.on_name = self.nameable
            && self.focused
            && !to_front
            && state.modifiers.is_empty()
            && click.count == 1
            && hit.is_some_and(|hit| {
                self.is_on_name(renderer, &state.labels, bounds, pointer, hit.position)
            });
        match hit {
            Some(hit) if click.count == 2 && plain => {
                state.press = None;
                self.tell(shell, Event::Opened(hit.position));
            }
            _ => {
                let position = hit.map(|hit| hit.position);
                self.tell(shell, Event::Pressed(position, state.modifiers));
            }
        }
    }

    /// Tells of a click on a name once its time has come, unless something else comes first.
    fn follow_naming(&self, state: &mut State, event: &Input, shell: &mut Shell<'_, Message>) {
        match event {
            Input::Window(window::Event::Focused) => {
                state.in_front = Some(Instant::now());
                state.on_name = false;
            }
            Input::Window(window::Event::Unfocused)
            | Input::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. })
            | Input::Keyboard(keyboard::Event::KeyPressed { .. }) => state.naming = None,
            _ => {}
        }
        let Some((position, at)) = state.naming else {
            return;
        };
        match event {
            Input::Window(window::Event::RedrawRequested(now)) if *now >= at => {
                state.naming = None;
                self.tell(shell, Event::NameClicked(position));
            }
            _ => shell.request_redraw_at(at),
        }
    }

    fn drag(
        &self,
        state: &mut State,
        shell: &mut Shell<'_, Message>,
        bounds: Rectangle,
        pointer: Point,
    ) {
        match state.press {
            Some(Press::Down(hit, from)) if from.distance(pointer) >= DRAG_START => match hit {
                Some(hit) if hit.solid => {
                    // The compositor has the pointer from here on, and tells of no release.
                    state.press = None;
                    state.last_click = None;
                    self.tell(shell, Event::Dragged(hit.position));
                }
                _ => {
                    state.press = Some(Press::Band(self.inside(bounds, from)));
                    state.last_click = None;
                    self.tell(shell, Event::BandStarted(state.modifiers));
                    self.stretch(state, shell, bounds, pointer);
                }
            },
            Some(Press::Band(_)) => self.stretch(state, shell, bounds, pointer),
            Some(Press::Bar(held)) => {
                self.move_bar(shell, &self.folder.geometry(), bounds, pointer, held);
            }
            _ => {}
        }
    }

    /// Tells what files are dragged over, and scrolls at the edges.
    fn follow_drag(
        &self,
        renderer: &Renderer,
        state: &mut State,
        shell: &mut Shell<'_, Message>,
        bounds: Rectangle,
        pointer: Option<Point>,
    ) {
        const EDGE: f32 = 36.0;
        let geometry = self.folder.geometry();
        let over = pointer.map(|at| {
            let hit = self.hit(renderer, &state.labels, bounds, at);
            hit.map_or(Spot::Folder, |hit| Spot::File(hit.position))
        });
        if state.over != over {
            state.over = over;
            self.tell(shell, Event::Over(over));
        }
        let Some(at) = pointer else {
            return;
        };
        let above = (bounds.y + EDGE - at.y).max(0.0);
        let below = (at.y - bounds.y - bounds.height + EDGE).max(0.0);
        let speed = (below - above) / 5.0;
        let scroll = (self.folder.scroll + speed).clamp(0.0, geometry.furthest());
        if (scroll - self.folder.scroll).abs() > f32::EPSILON {
            self.tell(shell, Event::Scrolled(scroll));
            shell.request_redraw();
        }
    }

    fn stretch(
        &self,
        state: &mut State,
        shell: &mut Shell<'_, Message>,
        bounds: Rectangle,
        pointer: Point,
    ) {
        let Some(Press::Band(from)) = state.press else {
            return;
        };
        let area = band(from, self.inside(bounds, pointer));
        if state.band != Some(area) {
            state.band = Some(area);
            self.tell(shell, Event::BandStretched(area));
        }
        let above = (bounds.y - pointer.y).max(0.0);
        let below = (pointer.y - bounds.y - bounds.height).max(0.0);
        let speed = (below - above) / 4.0;
        let scroll = (self.folder.scroll + speed).clamp(0.0, self.folder.geometry().furthest());
        if speed != 0.0 && (scroll - self.folder.scroll).abs() > f32::EPSILON {
            self.tell(shell, Event::Scrolled(scroll));
            shell.request_redraw();
        }
    }

    fn move_bar(
        &self,
        shell: &mut Shell<'_, Message>,
        geometry: &Geometry,
        bounds: Rectangle,
        pointer: Point,
        held: f32,
    ) {
        let Some(handle) = handle(geometry, bounds, 0.0) else {
            return;
        };
        let room = (bounds.height - handle.height).max(1.0);
        let share = ((pointer.y - held - bounds.y) / room).clamp(0.0, 1.0);
        self.tell(shell, Event::Scrolled(share * geometry.furthest()));
    }

    fn draw_file(
        &self,
        renderer: &mut Renderer,
        scene: &Scene<'_>,
        position: usize,
        hovered: bool,
    ) {
        let geometry = &scene.geometry;
        let palette = self.palette;
        let entry = self.folder.entry(position);
        let list = self.folder.view.mode == Mode::List;
        let cell = geometry.cell(position) + scene.shift;
        let ground = if list {
            cell
        } else {
            self.tile(renderer, scene.labels, geometry, position) + scene.shift
        };
        self.draw_ground(renderer, ground, position, hovered);

        self.draw_icon(renderer, scene, entry, position);
        let color = if self.is_faded(entry) {
            mix(palette.background, palette.text, 0.7)
        } else {
            palette.text
        };
        let mut name = geometry.name_place(position, name_end(&scene.columns)) + scene.shift;
        if list {
            name.width -= self.draw_marks(renderer, entry, name, scene.view);
        }
        let setting = if list { IN_LIST } else { IN_GRID };
        let (labels, view) = (scene.labels, scene.view);
        labels.draw(renderer, entry.title(), setting, name, color, view);
        if list {
            self.draw_details(
                renderer,
                scene,
                entry,
                cell,
                self.folder.is_selected(position),
            );
        }
    }

    fn is_faded(&self, entry: &Entry) -> bool {
        entry.hidden || self.cut.contains(&entry.location)
    }

    /// The color and outline a file stands on.
    fn draw_ground(
        &self,
        renderer: &mut Renderer,
        ground: Rectangle,
        position: usize,
        hovered: bool,
    ) {
        let palette = self.palette;
        let selected = self.folder.is_selected(position);
        let target = self.target == Some(Spot::File(position));
        let list = self.folder.view.mode == Mode::List;
        let fill = match (target, selected, hovered) {
            (true, _, _) => palette.accent.scale_alpha(0.30),
            (_, true, _) if self.dimmed => palette.text.scale_alpha(0.12),
            (_, true, true) => palette.accent.scale_alpha(0.26),
            (_, true, false) => palette.accent.scale_alpha(0.20),
            (_, _, true) => palette.text.scale_alpha(0.06),
            _ if list && position % 2 == 1 => palette.text.scale_alpha(0.022),
            _ => Color::TRANSPARENT,
        };
        let line = if target {
            palette.accent
        } else if self.focused && self.folder.is_cursor(position) {
            palette.accent.scale_alpha(0.55)
        } else {
            Color::TRANSPARENT
        };
        if fill == Color::TRANSPARENT && line == Color::TRANSPARENT {
            return;
        }
        let border = Border {
            color: line,
            width: if line == Color::TRANSPARENT { 0.0 } else { 1.0 },
            radius: radius::CONTROL.into(),
        };
        fill_quad(renderer, ground, border, fill);
    }

    /// The mark of a link on its icon.
    fn draw_mark(&self, renderer: &mut Renderer, entry: &Entry, icon: Rectangle, view: Rectangle) {
        let Some(link) = &entry.link else {
            return;
        };
        let palette = self.palette;
        let side = (icon.width.max(icon.height) * 0.34).clamp(9.0, 28.0);
        let corner = Point::new(icon.x + icon.width - side, icon.y + icon.height - side);
        let place = Rectangle::new(corner, Size::new(side, side));
        let (mark, color) = if link.broken {
            (Icon::Close, palette.danger)
        } else {
            (Icon::Link, palette.text)
        };
        let mark = Svg::new(mark.handle()).color(color);
        // A layer of its own, as pictures are drawn over all colored grounds of theirs.
        renderer.with_layer(view, |renderer| {
            fill_quad(renderer, place, round(), palette.surface[0]);
            renderer.draw_svg(mark, place.shrink(side * 0.2), view);
        });
    }

    /// What the user made of a file.
    fn marks(&self, entry: &Entry) -> impl Iterator<Item = (Icon, Color)> {
        let pin = entry.pinned.then_some((Icon::Pin, self.palette.accent));
        let star = (self.favorite)(entry).then_some((Icon::Star, self.palette.warning));
        pin.into_iter().chain(star)
    }

    /// Those marks at the end of a `name` in the list, where an icon has no room for them. Tells
    /// how much they take of it.
    fn draw_marks(
        &self,
        renderer: &mut Renderer,
        entry: &Entry,
        name: Rectangle,
        view: Rectangle,
    ) -> f32 {
        const SIDE: f32 = 14.0;
        const BETWEEN: f32 = 6.0;
        let mut taken = 0.0;
        for (mark, color) in self.marks(entry) {
            let corner = Point::new(
                name.x + name.width - taken - SIDE,
                name.center_y() - SIDE / 2.0,
            );
            let mark = Svg::new(mark.handle()).color(color);
            let place = Rectangle::new(corner, Size::new(SIDE, SIDE));
            renderer.draw_svg(mark, place, view);
            taken += SIDE + BETWEEN;
        }
        taken
    }

    /// The badges of an icon: how the file is synced in the lower left corner, what the user may
    /// not do with it in the upper right, and what they made of it in the upper left.
    fn draw_badges(&self, renderer: &mut Renderer, scene: &Scene<'_>, position: usize) {
        let entry = self.folder.entry(position);
        let synced = (self.badge)(entry);
        let grid = self.folder.view.mode == Mode::Grid;
        let mut marks = self.marks(entry).filter(|_| grid).peekable();
        if synced.is_none() && entry.guard.is_none() && marks.peek().is_none() {
            return;
        }
        let icon = scene.geometry.icon_place(position) + scene.shift;
        let icon = (self.thumb)(entry).map_or(icon, |thumb| thumb.place(icon, self.scale));
        let side = (icon.width.max(icon.height) * 0.3).clamp(11.0, 26.0);
        // On a small icon it would hide too much.
        let out = (side - icon.width * 0.3).max(0.0) / 2.0;
        let ground = self.palette.background;
        let mut draw = |corner, radius: f32, badge: Icon, color| {
            let place = Rectangle::new(corner, Size::new(side, side));
            let border = |radius: f32| Border {
                radius: radius.into(),
                ..Border::default()
            };
            fill_quad(renderer, place.expand(1.0), border(radius + 1.0), ground);
            fill_quad(renderer, place, border(radius), color);
            let badge = Svg::new(badge.handle()).color(ground);
            renderer.draw_svg(badge, place.shrink(side * 0.14), scene.view);
        };
        if let Some((badge, color)) = synced {
            let corner = Point::new(icon.x - out, icon.y + icon.height - side + out);
            draw(corner, side / 2.0, badge, color);
        }
        if let Some(guard) = entry.guard {
            let badge = match guard {
                Guard::ReadOnly => Icon::Lock,
                Guard::Closed => Icon::Close,
            };
            let corner = Point::new(icon.x + icon.width - side + out, icon.y - out);
            draw(corner, side * 0.22, badge, self.palette.muted);
        }
        let mut corner = Point::new(icon.x - out, icon.y - out);
        for (mark, color) in marks {
            draw(corner, side / 2.0, mark, color);
            corner.x += side * 0.9;
        }
    }

    fn draw_details(
        &self,
        renderer: &mut Renderer,
        scene: &Scene<'_>,
        entry: &Entry,
        cell: Rectangle,
        selected: bool,
    ) {
        let setting = Setting {
            size: 12.0,
            align: Alignment::Left,
            lines: 1,
        };
        // Muted text cannot be read well on the tint of selected files.
        let color = if selected {
            self.palette.text
        } else {
            self.palette.muted
        };
        let mut x = cell.x;
        for (column, width) in &scene.columns {
            if *column != Column::Name {
                let place = Rectangle {
                    x: x + 8.0,
                    width: width - 16.0,
                    ..cell
                };
                let value = column.value(entry, self.folder.common());
                let (labels, view) = (scene.labels, scene.view);
                labels.draw(renderer, &value, setting, place, color, view);
            }
            x += width;
        }
    }

    /// A file of the grid again with its whole name, over its neighbours, if the name was
    /// shortened.
    fn draw_whole(&self, renderer: &mut Renderer, scene: &Scene<'_>, position: usize) {
        const MOST_LINES: usize = 8;
        let entry = self.folder.entry(position);
        let place = scene.geometry.name_place(position, 0.0) + scene.shift;
        let palette = self.palette;
        let draw = |renderer: &mut Renderer, lines, color| {
            let setting = Setting { lines, ..IN_GRID };
            let (labels, view) = (scene.labels, scene.view);
            labels.draw(renderer, entry.title(), setting, place, color, view)
        };
        let (_, shortened) = draw(renderer, NAME_LINES, Color::TRANSPARENT);
        if !shortened {
            return;
        }
        renderer.with_layer(scene.view, |renderer| {
            let (height, _) = draw(renderer, MOST_LINES, Color::TRANSPARENT);
            let tile = self.tile(renderer, scene.labels, &scene.geometry, position) + scene.shift;
            let bounds = Rectangle {
                height: place.y + height + 6.0 - tile.y,
                ..tile
            };
            let ground = if self.folder.is_selected(position) {
                let tint = if self.dimmed {
                    palette.text
                } else {
                    palette.accent
                };
                mix(
                    palette.background,
                    tint,
                    if self.dimmed { 0.12 } else { 0.22 },
                )
            } else {
                palette.surface[1]
            };
            let border = Border {
                radius: radius::CONTROL.into(),
                color: if self.focused && self.folder.is_cursor(position) {
                    palette.accent.scale_alpha(0.55)
                } else {
                    palette.border
                },
                width: 1.0,
            };
            fill_quad(renderer, bounds, border, ground);
            self.draw_icon(renderer, scene, entry, position);
            draw(renderer, MOST_LINES, palette.text);
        });
        renderer.with_layer(scene.view, |renderer| {
            self.draw_badges(renderer, scene, position);
        });
    }

    fn draw_icon(
        &self,
        renderer: &mut Renderer,
        scene: &Scene<'_>,
        entry: &Entry,
        position: usize,
    ) {
        let icon = scene.geometry.icon_place(position) + scene.shift;
        let faded = if self.is_faded(entry) { 0.55 } else { 1.0_f32 };
        let icon = if let Some(thumb) = (self.thumb)(entry) {
            self.draw_thumb(renderer, thumb, icon, faded)
        } else {
            match (self.icon)(entry, scene.geometry.icon) {
                Picture::Drawn(art) => {
                    renderer.draw_svg(Svg::new(art).opacity(faded), icon, scene.view);
                }
                Picture::Pixels(picture) => {
                    let place = picture.place(icon, self.scale);
                    let picture = Image::new(picture.handle).opacity(faded);
                    renderer.draw_image(picture, place, place);
                }
            }
            icon
        };
        self.draw_mark(renderer, entry, icon, scene.view);
    }

    /// Draws a picture in place of an icon, and tells where it is.
    fn draw_thumb(
        &self,
        renderer: &mut Renderer,
        thumb: &Thumb,
        icon: Rectangle,
        faded: f32,
    ) -> Rectangle {
        let place = thumb.place(icon, self.scale);
        if thumb.solid && icon.width >= 32.0 {
            let border = Border {
                color: self.palette.border.scale_alpha(faded),
                width: 1.0,
                radius: 1.0.into(),
            };
            fill_quad(renderer, place.expand(1.0), border, Color::TRANSPARENT);
        }
        let picture = Image::new(thumb.handle.clone()).opacity(faded);
        renderer.draw_image(picture, place, place);
        place
    }

    /// The rubber band and the scrollbar.
    fn draw_over(
        &self,
        renderer: &mut Renderer,
        scene: &Scene<'_>,
        state: &State,
        cursor: mouse::Cursor,
    ) {
        let (palette, view) = (self.palette, scene.view);
        renderer.with_layer(view, |renderer| {
            if self.target == Some(Spot::Folder) {
                let border = Border {
                    color: palette.accent,
                    width: 2.0,
                    radius: radius::CONTROL.into(),
                };
                fill_quad(renderer, view.shrink(2.0), border, Color::TRANSPARENT);
            }
            if let (Some(Press::Band(_)), Some(area)) = (state.press, state.band) {
                let border = Border {
                    color: palette.accent.scale_alpha(0.8),
                    width: 1.0,
                    radius: 3.0.into(),
                };
                let fill = palette.accent.scale_alpha(0.14);
                fill_quad(renderer, area + scene.shift, border, fill);
            }
            if let Some(handle) = handle(&scene.geometry, view, self.folder.scroll) {
                let held = matches!(state.press, Some(Press::Bar(_)));
                let near = cursor.position_over(view);
                let near = near.is_some_and(|at| at.x > view.x + view.width - BAR);
                let strength = if held || near { 0.55 } else { 0.28 };
                fill_quad(
                    renderer,
                    handle,
                    round(),
                    palette.muted.scale_alpha(strength),
                );
            }
        });
    }
}

fn asks_for_menu(key: &keyboard::Key, modifiers: Modifiers) -> bool {
    use keyboard::key::Named;
    match key {
        keyboard::Key::Named(Named::ContextMenu) => true,
        keyboard::Key::Named(Named::F10) => modifiers == Modifiers::SHIFT,
        _ => false,
    }
}

fn round() -> Border {
    Border {
        radius: radius::PILL.into(),
        ..Border::default()
    }
}

fn fill_quad(renderer: &mut Renderer, bounds: Rectangle, border: Border, color: Color) {
    let quad = renderer::Quad {
        bounds,
        border,
        ..renderer::Quad::default()
    };
    renderer.fill_quad(quad, Background::Color(color));
}

impl<Message> Widget<Message, Theme, Renderer> for Files<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Input,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let over = cursor.position_over(bounds);
        if self.drag {
            self.follow_drag(renderer, state, shell, bounds, over);
        } else {
            state.over = None;
        }
        self.follow_naming(state, event, shell);
        match event {
            Input::Window(window::Event::RedrawRequested(_)) => {
                if self.folder.size != bounds.size() {
                    self.tell(shell, Event::Resized(bounds.size()));
                }
                if let (Some(Press::Band(_)), Some(at)) = (state.press, cursor.position()) {
                    self.stretch(state, shell, bounds, at);
                }
            }
            Input::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
            }
            Input::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if self.focused && asks_for_menu(key, *modifiers) =>
            {
                self.tell(shell, Event::MenuByKey(self.menu_place(bounds)));
                shell.capture_event();
            }
            Input::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(at) = over else {
                    return;
                };
                let hit = self.hit(renderer, &state.labels, bounds, at);
                let position = hit.map(|hit| hit.position);
                match (button, position) {
                    (Button::Left, _) => self.press(renderer, state, shell, bounds, at),
                    (Button::Right, _) => self.tell(shell, Event::Menu(position, at)),
                    (Button::Middle, Some(position)) => {
                        self.tell(shell, Event::MiddleClicked(position));
                    }
                    _ => return,
                }
                shell.capture_event();
            }
            Input::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(at) = cursor.position() {
                    self.drag(state, shell, bounds, at);
                }
                if state.press.is_some() || over.is_some() {
                    shell.request_redraw();
                }
            }
            Input::Mouse(mouse::Event::ButtonReleased(Button::Left)) => {
                match state.press.take() {
                    Some(Press::Down(hit, _)) => {
                        let position = hit.map(|hit| hit.position);
                        self.tell(
                            shell,
                            match position {
                                Some(position) if state.unpicks => Event::Unpicked(position),
                                _ => Event::Clicked(position, state.modifiers),
                            },
                        );
                        if let Some(position) = position.filter(|_| state.on_name) {
                            let at = Instant::now() + NAMING;
                            state.naming = Some((position, at));
                            shell.request_redraw_at(at);
                        }
                    }
                    Some(Press::Band(_)) => self.tell(shell, Event::BandEnded),
                    Some(Press::Bar(_)) => shell.request_redraw(),
                    None => {}
                }
                state.band = None;
            }
            Input::Mouse(mouse::Event::CursorLeft) => shell.request_redraw(),
            Input::Mouse(mouse::Event::WheelScrolled { delta }) if over.is_some() => {
                let y = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * WHEEL,
                    mouse::ScrollDelta::Pixels { y, .. } => *y,
                };
                if state.modifiers.command() {
                    if y != 0.0 {
                        self.tell(shell, Event::Zoomed(if y > 0.0 { 1 } else { -1 }));
                    }
                } else {
                    let furthest = self.folder.geometry().furthest();
                    let scroll = (self.folder.scroll - y).clamp(0.0, furthest);
                    self.tell(shell, Event::Scrolled(scroll));
                }
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let view = layout.bounds();
        let Some(clip) = view.intersection(viewport) else {
            return;
        };
        fubako_ui::widget::drawn_by(renderer);
        state.labels.next_frame();
        let scene = Scene {
            labels: &state.labels,
            geometry: self.folder.geometry(),
            columns: self.columns(view.width),
            view,
            shift: Vector::new(view.x, view.y - self.folder.scroll),
        };
        let hovered = cursor
            .position_over(view)
            .filter(|_| state.press.is_none() && !self.drag)
            .and_then(|at| self.hit(renderer, &state.labels, view, at))
            .map(|hit| hit.position);
        let visible = scene.geometry.visible(self.folder.scroll);
        renderer.with_layer(clip, |renderer| {
            for position in visible.clone() {
                self.draw_file(renderer, &scene, position, hovered == Some(position));
            }
        });
        // Pictures are drawn over all colored grounds of their layer.
        renderer.with_layer(clip, |renderer| {
            for position in visible.clone() {
                self.draw_badges(renderer, &scene, position);
            }
        });
        if self.folder.view.mode == Mode::Grid {
            let only = self.folder.selected_count() == 1;
            let current = self.folder.cursor().filter(|_| only);
            for position in [current, hovered].into_iter().flatten() {
                if visible.contains(&position) {
                    self.draw_whole(renderer, &scene, position);
                }
            }
        }
        self.draw_over(renderer, &scene, state, cursor);
    }
}

impl<'a, Message: 'a> From<Files<'a, Message>> for Element<'a, Message> {
    fn from(files: Files<'a, Message>) -> Self {
        Element::new(files)
    }
}

/// The height of the list's header.
pub const HEADER: f32 = LINE + 13.0;

#[cfg(test)]
mod tests {
    use iced::keyboard::key::{Code, Named, Physical};
    use iced_test::Simulator;

    use super::*;
    use crate::app::folder::Pick;
    use crate::app::preview::{alone, demo};
    use crate::app::{App, Message};

    const AT: usize = 4;
    const PRESS: Input = Input::Mouse(mouse::Event::ButtonPressed(Button::Left));
    const RELEASE: Input = Input::Mouse(mouse::Event::ButtonReleased(Button::Left));

    fn app(mode: Mode) -> App {
        let mut app = demo(Palette::DARK);
        app.settings.click_renames = true;
        let folder = &mut app.tab_mut().folder;
        folder.view.mode = mode;
        folder.pick(AT, Pick::Only);
        app
    }

    /// The middle of the icon and the start of the name.
    fn places(app: &App) -> (Point, Point) {
        let folder = &app.tab().folder;
        let geometry = folder.geometry();
        let name = geometry.name_place(AT, 300.0);
        let name = match folder.view.mode {
            Mode::Grid => Point::new(name.center_x(), name.y + LINE / 2.0),
            Mode::List => Point::new(name.x + 4.0, name.center_y()),
        };
        (geometry.icon_place(AT).center(), name)
    }

    /// Whether the name counts as clicked some time after these events at a point.
    fn names(app: &App, at: Point, events: Vec<Input>) -> bool {
        let _alone = alone();
        let (size, view) = (app.tab().folder.size, app.files(app.tab(), true));
        let mut window = Simulator::with_size(iced::Settings::default(), size, view);
        window.point_at(at);
        let _ = window.simulate(events);
        let soon = window::Event::RedrawRequested(Instant::now());
        let later = window::Event::RedrawRequested(Instant::now() + NAMING);
        let _ = window.simulate([Input::Window(soon), Input::Window(later)]);
        let told: Vec<_> = window
            .into_messages()
            .filter_map(|message| match message {
                Message::Files(_, Event::NameClicked(position)) => Some(position),
                _ => None,
            })
            .collect();
        assert!(told.is_empty() || told == [AT]);
        !told.is_empty()
    }

    #[tokio::test]
    async fn a_click_on_the_name_of_the_selected_file_is_told() {
        for mode in [Mode::Grid, Mode::List] {
            let mut app = app(mode);
            let (icon, name) = places(&app);
            assert!(names(&app, name, vec![PRESS, RELEASE]), "{mode:?}");
            assert!(!names(&app, name, vec![PRESS]), "it may be a drag");
            assert!(!names(&app, icon, vec![PRESS, RELEASE]), "{mode:?}");

            app.tab_mut().folder.pick(AT + 1, Pick::Toggle);
            assert!(!names(&app, name, vec![PRESS, RELEASE]), "one of two");
            app.tab_mut().folder.clear_selection();
            assert!(!names(&app, name, vec![PRESS, RELEASE]), "the first click");

            app.tab_mut().folder.pick(AT, Pick::Only);
            app.settings.click_renames = false;
            assert!(!names(&app, name, vec![PRESS, RELEASE]), "it is not wanted");
        }
    }

    #[test]
    fn two_clicks_within_a_moment_are_a_double_click() {
        let (here, start) = (Point::new(50.0, 50.0), Instant::now());
        let counts = |pause: u64, step: f32| {
            let mut last = None;
            [0, 1, 2, 3].map(|number| {
                let time = start + Duration::from_millis(pause) * number;
                let click = Click::after(last, here, time);
                last = Some(Click {
                    at: here + Vector::new(step, 0.0),
                    ..click
                });
                click.count
            })
        };
        assert_eq!(counts(400, 0.0), [1, 2, 3, 2]);
        assert_eq!(counts(401, 0.0), [1; 4], "too slow");
        assert_eq!(counts(100, 7.0), [1; 4], "elsewhere");
    }

    #[tokio::test]
    async fn a_selected_file_stays_so_until_a_click_with_control_is_over() {
        let app = app(Mode::Grid);
        let (icon, _) = places(&app);
        let control = Input::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL));
        let position = icon + Vector::new(2.0 * DRAG_START, 0.0);
        let moved = Input::Mouse(mouse::Event::CursorMoved { position });
        let told = |at: Point, then: &[Input]| {
            let _alone = alone();
            let (size, view) = (app.tab().folder.size, app.files(app.tab(), true));
            let mut window = Simulator::with_size(iced::Settings::default(), size, view);
            window.point_at(at);
            let _ = window.simulate([control.clone(), PRESS]);
            window.point_at(position);
            let _ = window.simulate(then.to_vec());
            let told = window.into_messages().filter_map(|message| match message {
                Message::Files(_, event) => Some(event),
                _ => None,
            });
            told.collect::<Vec<_>>()
        };
        let pressed = Event::Pressed(Some(AT), Modifiers::CTRL);
        assert_eq!(told(icon, &[RELEASE]), [pressed, Event::Unpicked(AT)]);
        assert_eq!(told(icon, &[moved, RELEASE]), [pressed, Event::Dragged(AT)]);

        let other = app.tab().folder.geometry().icon_place(AT + 1).center();
        let events = [
            Event::Pressed(Some(AT + 1), Modifiers::CTRL),
            Event::Clicked(Some(AT + 1), Modifiers::CTRL),
        ];
        assert_eq!(told(other, &[RELEASE]), events, "it was not selected");
    }

    #[tokio::test]
    async fn what_comes_after_a_click_on_a_name_calls_it_off() {
        let app = app(Mode::Grid);
        let (_, name) = places(&app);
        let escape = keyboard::Key::Named(Named::Escape);
        let key = keyboard::Event::KeyPressed {
            key: escape.clone(),
            modified_key: escape,
            physical_key: Physical::Code(Code::Escape),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        };
        let delta = mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 };
        let scrolled = Input::Mouse(mouse::Event::WheelScrolled { delta });
        for (after, why) in [
            (vec![scrolled], "scrolling"),
            (vec![PRESS, RELEASE], "a double click"),
            (vec![Input::Keyboard(key)], "a key"),
            (vec![Input::Window(window::Event::Unfocused)], "leaving"),
        ] {
            let events = [vec![PRESS, RELEASE], after].concat();
            assert!(!names(&app, name, events), "{why}");
        }
        let focused = Input::Window(window::Event::Focused);
        for events in [
            [focused.clone(), PRESS, RELEASE],
            [PRESS, focused.clone(), RELEASE],
        ] {
            assert!(!names(&app, name, events.into()), "it was for the window");
        }
        let control = keyboard::Event::ModifiersChanged(Modifiers::CTRL);
        let events = vec![Input::Keyboard(control), PRESS, RELEASE];
        assert!(!names(&app, name, events), "it changes the selection");
    }
}
