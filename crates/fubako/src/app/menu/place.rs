//! Where a menu goes, so that all of it can be seen.

use iced::{Point, Size};

use super::Item;

pub const ITEM: f32 = 28.0;
pub const LINE: f32 = 9.0;
/// The space between the entries and the edge of the menu.
pub const PADDING: f32 = 5.0;
pub const MENU: f32 = 272.0;
pub const SUBMENU: f32 = 248.0;
/// What stays free between a menu and the edge of the window.
const GAP: f32 = 6.0;

fn item_height(item: &Item) -> f32 {
    match item {
        Item::Entry(_) => ITEM,
        Item::Line => LINE,
    }
}

pub fn height(items: &[Item]) -> f32 {
    2.0 * PADDING + items.iter().map(item_height).sum::<f32>()
}

/// Where the entry with this index begins, from the top of the menu.
pub fn top_of(items: &[Item], index: usize) -> f32 {
    PADDING + items[..index].iter().map(item_height).sum::<f32>()
}

/// The most room for a menu in a window; one that needs more scrolls.
pub fn room(window: Size) -> f32 {
    (window.height - 2.0 * GAP).max(ITEM)
}

fn keep_inside(start: f32, length: f32, window: f32) -> f32 {
    start.clamp(GAP, (window - GAP - length).max(GAP))
}

/// From `start` on, or back from there if there is only room on that side.
fn unfold(start: f32, length: f32, window: f32) -> f32 {
    let fits_after = start + length <= window - GAP;
    let fits_before = start - length >= GAP;
    let start = if !fits_after && fits_before {
        start - length
    } else {
        start
    };
    keep_inside(start, length, window)
}

/// The upper left corner of a menu opened at `at`.
pub fn menu(at: Point, height: f32, window: Size) -> Point {
    Point::new(
        unfold(at.x, MENU, window.width),
        unfold(at.y, height.min(room(window)), window.height),
    )
}

/// The upper left corner of a submenu whose entry is `top` below the corner `menu`.
pub fn submenu(menu: Point, top: f32, height: f32, window: Size) -> Point {
    // They touch by the line around them.
    let (right, left) = (menu.x + MENU - 2.0, menu.x - SUBMENU + 2.0);
    let height = height.min(room(window));
    let beside = menu.y + top - PADDING;
    let (x, y) = if right + SUBMENU <= window.width - GAP {
        (right, beside)
    } else if left >= GAP {
        (left, beside)
    } else {
        // It has to cover the menu, but not the entry it is of, which the pointer is on.
        let (above, below) = (menu.y + top - height, menu.y + top + ITEM);
        let fits_below = below + height <= window.height - GAP;
        (
            right,
            if fits_below || above < GAP {
                below
            } else {
                above
            },
        )
    };
    Point::new(
        keep_inside(x, SUBMENU, window.width),
        keep_inside(y, height, window.height),
    )
}

/// How far to scroll so that the entry from `top` on can be seen, if it cannot be now.
pub fn reveal(top: f32, scroll: f32, height: f32, window: Size) -> Option<f32> {
    let shown = height.min(room(window));
    let (above, below) = (top - PADDING, top + ITEM + PADDING - shown);
    if above < scroll {
        Some(above.max(0.0))
    } else if below > scroll {
        Some(below)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size = Size::new(1000.0, 700.0);
    /// The smallest a window gets.
    const SMALL: Size = Size::new(560.0, 400.0);

    #[test]
    fn a_menu_unfolds_to_where_there_is_room() {
        let height = 300.0;
        let at = |x, y| menu(Point::new(x, y), height, WINDOW);
        assert_eq!(at(100.0, 100.0), Point::new(100.0, 100.0));
        assert_eq!(at(990.0, 100.0), Point::new(990.0 - MENU, 100.0));
        assert_eq!(at(100.0, 690.0), Point::new(100.0, 390.0));
        assert_eq!(at(990.0, 690.0), Point::new(990.0 - MENU, 390.0));
    }

    #[test]
    fn it_is_inside_the_window_wherever_it_opens() {
        for window in [WINDOW, SMALL] {
            for height in [60.0, 390.0, 900.0] {
                for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)] {
                    let at = Point::new(x * window.width, y * window.height);
                    let place = menu(at, height, window);
                    let shown = height.min(room(window));
                    assert!(place.x >= GAP && place.x + MENU <= window.width - GAP);
                    assert!(place.y >= GAP && place.y + shown <= window.height - GAP);
                    let inner = submenu(place, shown - ITEM, height, window);
                    assert!(inner.x >= GAP && inner.x + SUBMENU <= window.width - GAP);
                    assert!(inner.y >= GAP && inner.y + shown <= window.height - GAP);
                }
            }
        }
    }

    #[test]
    fn a_submenu_opens_beside_its_entry() {
        let place = submenu(Point::new(100.0, 100.0), 61.0, 200.0, WINDOW);
        assert_eq!(place, Point::new(100.0 + MENU - 2.0, 156.0));
        let place = submenu(Point::new(700.0, 100.0), 61.0, 200.0, WINDOW);
        assert_eq!(place, Point::new(700.0 - SUBMENU + 2.0, 156.0));
    }

    #[test]
    fn a_submenu_without_room_beside_leaves_its_entry_in_sight() {
        let menu = Point::new(200.0, 40.0);
        let place = submenu(menu, 61.0, 120.0, SMALL);
        assert!(place.x < menu.x + MENU, "there is no room beside");
        assert_eq!(place.y, 40.0 + 61.0 + ITEM);
        let place = submenu(menu, 301.0, 120.0, SMALL);
        assert_eq!(place.y, 40.0 + 301.0 - 120.0);
    }

    #[test]
    fn keys_scroll_a_menu_that_does_not_fit() {
        let height = 600.0;
        assert_eq!(reveal(PADDING, 0.0, height, WINDOW), None);
        assert_eq!(reveal(PADDING, 0.0, height, SMALL), None);
        let last = height - PADDING - ITEM;
        assert_eq!(reveal(last, 0.0, height, SMALL), Some(height - room(SMALL)));
        assert_eq!(reveal(PADDING, 100.0, height, SMALL), Some(0.0));
    }
}
