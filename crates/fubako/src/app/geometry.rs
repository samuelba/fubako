//! Where the files of a folder are drawn: a grid of icons, or a list of rows. All places are in
//! the folder's own space, which starts at its first file and does not move with scrolling.

use std::ops::Range;

use iced::{Point, Rectangle, Size};

use crate::storage::views::{Mode, View};

/// The space around the files.
const EDGE: f32 = 8.0;
/// The strip at the right the scrollbar is in.
pub const BAR: f32 = 12.0;
/// The space on either side of it there.
pub const BESIDE_BAR: f32 = 3.0;
/// The text size of names, and the height of their lines.
pub const TEXT: f32 = 13.0;
pub const LINE: f32 = 17.0;
/// The lines a name has in the grid before it is shortened.
pub const NAME_LINES: usize = 2;
/// The space at least between neighbours in the grid.
const GAP: f32 = 16.0;
/// How far the ground of a file in the grid reaches beyond its icon and its name.
const AROUND: f32 = 6.0;
/// The space above the icon in the grid.
const ABOVE: f32 = 8.0;
/// The space between the icon and the name.
const BETWEEN: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    mode: Mode,
    pub icon: f32,
    pub columns: usize,
    cell: Size,
    count: usize,
    pub viewport: Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

/// A file under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub position: usize,
    /// On what can be dragged, rather than in the rest of a row.
    pub solid: bool,
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)] // positions and pixels stay far below 2^24 rows, and are never negative
impl Geometry {
    pub fn new(view: &View, viewport: Size, count: usize) -> Self {
        let icon = view.icon();
        let width = (viewport.width - EDGE - BAR).max(1.0);
        let (columns, cell) = match view.mode {
            Mode::List => (1, Size::new(width, icon + 10.0)),
            Mode::Grid => {
                let least = (icon + 28.0 + GAP).max(120.0);
                let columns = (width / least).floor().max(1.0);
                let name = LINE * NAME_LINES as f32;
                let height = ABOVE + icon + BETWEEN + name + 14.0;
                (
                    columns as usize,
                    Size::new((width / columns).floor(), height),
                )
            }
        };
        Self {
            mode: view.mode,
            icon,
            columns,
            cell,
            count,
            viewport,
        }
    }

    fn rows(&self) -> usize {
        self.count.div_ceil(self.columns)
    }

    pub fn height(&self) -> f32 {
        self.rows() as f32 * self.cell.height + 2.0 * EDGE
    }

    pub fn furthest(&self) -> f32 {
        (self.height() - self.viewport.height).max(0.0)
    }

    /// The whole place of a file.
    pub fn cell(&self, position: usize) -> Rectangle {
        let (row, column) = (position / self.columns, position % self.columns);
        let corner = Point::new(
            EDGE + column as f32 * self.cell.width,
            EDGE + row as f32 * self.cell.height,
        );
        let cell = Rectangle::new(corner, self.cell);
        match self.mode {
            Mode::Grid => cell.shrink([2.0, GAP / 2.0]),
            Mode::List => cell,
        }
    }

    /// What of its place a file in the grid takes with a name of this size: the free space around
    /// it is the folder's, to click on or to start a rubber band in.
    pub fn tile(&self, position: usize, name: Size) -> Rectangle {
        let (cell, icon) = (self.cell(position), self.icon_place(position));
        let width = (icon.width + 2.0 * AROUND).max(name.width + 2.0 * AROUND);
        let width = width.min(cell.width);
        let top = icon.y - AROUND;
        Rectangle {
            x: cell.center_x() - width / 2.0,
            y: top,
            width,
            height: icon.y + icon.height + BETWEEN + name.height + 4.0 - top,
        }
    }

    pub fn icon_place(&self, position: usize) -> Rectangle {
        let cell = self.cell(position);
        let corner = match self.mode {
            Mode::Grid => Point::new(cell.center_x() - self.icon / 2.0, cell.y + ABOVE),
            Mode::List => Point::new(cell.x + 8.0, cell.center_y() - self.icon / 2.0),
        };
        Rectangle::new(corner, Size::new(self.icon, self.icon))
    }

    /// Where the name goes: under the icon in the grid, up to `name_end` in the list.
    pub fn name_place(&self, position: usize, name_end: f32) -> Rectangle {
        let (cell, icon) = (self.cell(position), self.icon_place(position));
        match self.mode {
            Mode::Grid => Rectangle {
                x: cell.x + AROUND,
                y: icon.y + icon.height + BETWEEN,
                width: cell.width - 2.0 * AROUND,
                height: LINE * NAME_LINES as f32,
            },
            Mode::List => {
                let x = icon.x + icon.width + 10.0;
                Rectangle {
                    x,
                    y: cell.y,
                    width: (cell.x + name_end - x).max(1.0),
                    height: cell.height,
                }
            }
        }
    }

    /// The files at least partly in view when scrolled down by `scroll`.
    pub fn visible(&self, scroll: f32) -> Range<usize> {
        self.rows_between(scroll, scroll + self.viewport.height)
    }

    fn rows_between(&self, top: f32, bottom: f32) -> Range<usize> {
        let row = |y: f32| ((y - EDGE) / self.cell.height).max(0.0);
        let first = row(top).floor() as usize * self.columns;
        let last = row(bottom).ceil() as usize * self.columns;
        first.min(self.count)..last.min(self.count)
    }

    /// The file whose place `point` is in.
    pub fn at(&self, point: Point, name_end: f32) -> Option<Hit> {
        if point.x < EDGE || point.y < EDGE {
            return None;
        }
        let column = ((point.x - EDGE) / self.cell.width) as usize;
        let row = ((point.y - EDGE) / self.cell.height) as usize;
        let position = row * self.columns + column;
        if column >= self.columns || position >= self.count {
            return None;
        }
        if !self.cell(position).contains(point) {
            return None;
        }
        let solid = match self.mode {
            Mode::Grid => true,
            Mode::List => point.x < EDGE + name_end,
        };
        Some(Hit { position, solid })
    }

    /// The files `area` touches.
    pub fn within(&self, area: Rectangle) -> Vec<usize> {
        let place = |position| match self.mode {
            Mode::Grid => self.tile(position, Size::new(0.0, LINE)),
            Mode::List => self.cell(position),
        };
        self.rows_between(area.y, area.y + area.height)
            .filter(|position| place(*position).intersects(&area))
            .collect()
    }

    /// The scroll closest to `scroll` that shows the whole file.
    pub fn reveal(&self, position: usize, scroll: f32) -> f32 {
        let cell = self.cell(position);
        let lowest = cell.y + cell.height + EDGE - self.viewport.height;
        let highest = cell.y - EDGE;
        scroll.max(lowest).min(highest).clamp(0.0, self.furthest())
    }

    /// Where the keyboard goes from `position`.
    pub fn step(&self, position: usize, step: Step) -> usize {
        let last = self.count.saturating_sub(1);
        let page = (self.viewport.height / self.cell.height).floor().max(1.0) as usize;
        let page = page * self.columns;
        let up = |by: usize| position.checked_sub(by).unwrap_or(position % self.columns);
        // From the row before last, down goes to the end of a shorter last row.
        let down = |by: usize| {
            let last_row = last / self.columns;
            if position / self.columns == last_row {
                position
            } else {
                (position + by).min(last)
            }
        };
        match step {
            Step::Left => position.saturating_sub(1),
            Step::Right => (position + 1).min(last),
            Step::Up if position < self.columns => position,
            Step::Up => up(self.columns),
            Step::Down => down(self.columns),
            Step::PageUp => up(page),
            Step::PageDown => down(page),
            Step::First => 0,
            Step::Last => last,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: Size = Size::new(560.0, 400.0);

    fn grid(count: usize) -> Geometry {
        Geometry::new(&View::default(), VIEWPORT, count)
    }

    fn list(count: usize) -> Geometry {
        let view = View {
            mode: Mode::List,
            ..View::default()
        };
        Geometry::new(&view, VIEWPORT, count)
    }

    #[test]
    fn a_file_is_found_where_it_is_drawn() {
        for geometry in [grid(1000), list(1000)] {
            for position in [0, 1, 4, 5, 77, 999] {
                let center = geometry.cell(position).center();
                assert_eq!(geometry.at(center, 9999.0).unwrap().position, position);
                assert_eq!(geometry.within(geometry.icon_place(position)), [position]);
            }
            let below = Point::new(20.0, geometry.height() + 1.0);
            assert_eq!(geometry.at(below, 9999.0), None);
            assert_eq!(geometry.at(Point::new(1.0, 1.0), 9999.0), None);
        }
    }

    #[test]
    fn only_what_is_in_view_is_drawn() {
        for geometry in [grid(50_000), list(50_000)] {
            let scroll = geometry.furthest() / 2.0;
            let visible = geometry.visible(scroll);
            assert!(visible.len() < 60, "{}", visible.len());
            let top = geometry.cell(visible.start);
            assert!(top.y <= scroll && top.y + top.height >= scroll - 8.0);
            assert_eq!(geometry.visible(geometry.furthest()).end, 50_000);
        }
        assert!(grid(0).visible(0.0).is_empty());
    }

    #[test]
    fn in_a_row_only_the_name_is_solid() {
        let list = list(3);
        let y = list.cell(1).center_y();
        assert!(list.at(Point::new(50.0, y), 200.0).unwrap().solid);
        assert!(!list.at(Point::new(300.0, y), 200.0).unwrap().solid);
    }

    #[test]
    fn a_full_grid_has_room_between_its_files() {
        let grid = grid(1000);
        let short = Size::new(30.0, LINE);
        let (tile, next) = (grid.tile(5, short), grid.tile(6, short));
        assert!(tile.width < grid.icon + 20.0);
        assert!(next.x - tile.x - tile.width >= 24.0);
        let long = Size::new(500.0, 2.0 * LINE);
        let (tile, next) = (grid.tile(5, long), grid.tile(6, long));
        assert!(next.x - tile.x - tile.width >= GAP - 1.0);
        let below = grid.tile(5 + grid.columns, long);
        assert!(below.y - tile.y - tile.height >= 6.0);
        for position in [5, 6] {
            let tile = grid.tile(position, long);
            assert!(tile.contains(grid.icon_place(position).center()));
            assert!(tile.contains(grid.name_place(position, 0.0).center()));
        }
    }

    #[test]
    fn a_rubber_band_in_the_free_space_touches_nothing() {
        let grid = grid(1000);
        let tile = grid.tile(7, Size::new(0.0, LINE));
        let beside = Rectangle::new(
            Point::new(tile.x + tile.width + 2.0, tile.y),
            Size::new(10.0, tile.height),
        );
        assert!(grid.within(beside).is_empty());
        assert_eq!(grid.within(tile), [7]);
    }

    #[test]
    fn a_file_is_scrolled_to_no_further_than_needed() {
        let geometry = list(100);
        assert_eq!(geometry.reveal(1, 0.0), 0.0);
        let down = geometry.reveal(50, 0.0);
        let cell = geometry.cell(50);
        assert!(cell.y + cell.height <= down + VIEWPORT.height);
        assert_eq!(geometry.reveal(50, down), down);
        assert!(geometry.reveal(20, down) <= geometry.cell(20).y);
        assert_eq!(geometry.reveal(99, 0.0), geometry.furthest());
    }

    #[test]
    fn the_keyboard_moves_as_seen() {
        let grid = grid(11);
        assert_eq!(grid.columns, 4);
        assert_eq!(grid.step(1, Step::Down), 5);
        assert_eq!(grid.step(7, Step::Down), 10, "into the shorter last row");
        assert_eq!(grid.step(9, Step::Down), 9);
        assert_eq!(grid.step(3, Step::Up), 3);
        assert_eq!(grid.step(4, Step::Right), 5);
        assert_eq!(grid.step(10, Step::Right), 10);
        assert_eq!(grid.step(10, Step::PageUp), 2);
        assert_eq!(grid.step(3, Step::Last), 10);
        assert_eq!(list(0).step(0, Step::Last), 0);
    }

    #[test]
    fn a_tiny_window_still_has_a_column() {
        let geometry = Geometry::new(&View::default(), Size::ZERO, 3);
        assert_eq!(geometry.columns, 1);
        assert!(geometry.reveal(2, 0.0) >= 0.0);
    }
}
