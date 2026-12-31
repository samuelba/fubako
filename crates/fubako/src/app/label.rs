//! Text shaped once and kept, shortened in the middle where it does not fit.

use std::cell::{RefCell, RefMut};
use std::collections::HashMap;

use fubako_core::entry::plain;
use fubako_ui::widget::distinct;
use iced::advanced::text::{
    Alignment, LineHeight, Paragraph as _, Renderer as _, Shaping, Text, Wrapping,
};
use iced::alignment::Vertical;
use iced::{Color, Font, Pixels, Rectangle, Renderer, Size};
use unicode_segmentation::UnicodeSegmentation as _;

use super::geometry::LINE;

type Paragraph = <Renderer as iced::advanced::text::Renderer>::Paragraph;

/// How a label is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    pub size: f32,
    pub align: Alignment,
    /// The most lines it may take.
    pub lines: usize,
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    width: u32,
    size: u32,
    lines: usize,
}

struct Kept {
    paragraph: Paragraph,
    /// The text had to be shortened.
    shortened: bool,
    /// The last frame it was drawn in.
    frame: u64,
}

/// The shaped texts of a view. The renderer only borrows them, so they stay for a frame at least.
#[derive(Default)]
pub struct Labels {
    kept: RefCell<(u64, HashMap<Key, Kept>)>,
}

impl Labels {
    /// Begins a frame, forgetting texts not drawn lately.
    pub fn next_frame(&self) {
        const MOST: usize = 2000;
        let (frame, kept) = &mut *self.kept.borrow_mut();
        if kept.len() > MOST {
            kept.retain(|_, label| label.frame + 1 >= *frame);
        }
        *frame += 1;
    }

    /// The room `text` takes when it is set `width` wide.
    pub fn size(&self, renderer: &Renderer, text: &str, setting: Setting, width: f32) -> Size {
        self.shaped(renderer.default_font(), &plain(text), setting, width)
            .paragraph
            .min_bounds()
    }

    fn shaped(&self, font: Font, text: &str, setting: Setting, width: f32) -> RefMut<'_, Kept> {
        let key = Key {
            text: text.to_owned(),
            width: width.to_bits(),
            size: setting.size.to_bits(),
            lines: setting.lines,
        };
        RefMut::map(self.kept.borrow_mut(), |(frame, kept)| {
            let label = kept.entry(key).or_insert_with(|| {
                let (paragraph, shortened) = fit(text, setting, width, font);
                Kept {
                    paragraph,
                    shortened,
                    frame: 0,
                }
            });
            label.frame = *frame;
            label
        })
    }

    /// Draws `text` into `place`, in the middle of its height if it is a single line. Gives the
    /// height it takes and whether it was shortened.
    pub fn draw(
        &self,
        renderer: &mut Renderer,
        text: &str,
        setting: Setting,
        place: Rectangle,
        color: Color,
        clip: Rectangle,
    ) -> (f32, bool) {
        let text = &*plain(text);
        let label = self.shaped(renderer.default_font(), text, setting, place.width);
        let bounds = label.paragraph.min_bounds();
        let top = if setting.lines == 1 {
            place.y + (place.height - bounds.height) / 2.0
        } else {
            place.y
        };
        let place = Rectangle {
            y: top,
            height: bounds.height,
            ..place
        };
        let anchor = place.anchor(bounds, setting.align, Vertical::Top);
        renderer.fill_paragraph(&label.paragraph, anchor, distinct(color, text), clip);
        (bounds.height, label.shortened)
    }
}

fn shape(text: &str, setting: Setting, width: f32, font: Font) -> Paragraph {
    Paragraph::with_text(Text {
        content: text,
        bounds: Size::new(width, f32::INFINITY),
        size: Pixels(setting.size),
        line_height: LineHeight::Absolute(Pixels(LINE)),
        font,
        align_x: setting.align,
        align_y: Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: if setting.lines == 1 {
            Wrapping::None
        } else {
            Wrapping::WordOrGlyph
        },
    })
}

/// `text` shaped to `width`, as much of it as there are lines for.
fn fit(text: &str, setting: Setting, width: f32, font: Font) -> (Paragraph, bool) {
    #[allow(clippy::cast_precision_loss)] // a handful of lines
    let height = LINE * setting.lines as f32 + 0.5;
    let fits = |paragraph: &Paragraph| {
        let bounds = paragraph.min_bounds();
        bounds.height <= height && bounds.width <= width + 0.5
    };
    let whole = shape(text, setting, width, font);
    if fits(&whole) {
        return (whole, false);
    }
    let letters: Vec<&str> = text.graphemes(true).collect();
    let (mut least, mut most) = (0, letters.len());
    let mut best = shape("…", setting, width, font);
    while least + 1 < most {
        let middle = usize::midpoint(least, most);
        let shorter = shape(&shorten(&letters, middle), setting, width, font);
        if fits(&shorter) {
            best = shorter;
            least = middle;
        } else {
            most = middle;
        }
    }
    (best, true)
}

/// The first and last of `letters`, `keep` in all, with an ellipsis between them: names often
/// differ at their ends, and the extension stays.
fn shorten(letters: &[&str], keep: usize) -> String {
    let tail = (keep / 3).min(10);
    let head = letters[..keep - tail].concat();
    let tail = letters[letters.len() - tail..].concat();
    format!("{}…{tail}", head.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_shortened_in_the_middle() {
        let letters: Vec<&str> = "holiday in the mountains.jpeg".graphemes(true).collect();
        assert_eq!(shorten(&letters, 18), "holiday in t…s.jpeg");
        assert_eq!(shorten(&letters, 1), "h…");
        assert_eq!(shorten(&letters, 0), "…");
    }

    #[test]
    fn a_long_name_fits_after_shortening() {
        let setting = Setting {
            size: 13.0,
            align: Alignment::Center,
            lines: 2,
        };
        let name = "a_very_long_name_without_any_spaces_that_goes_on_and_on.tar.gz";
        let (paragraph, shortened) = fit(name, setting, 100.0, Font::DEFAULT);
        assert!(shortened);
        assert!(paragraph.min_bounds().height <= 2.0 * LINE + 0.5);
        assert!(paragraph.min_bounds().width <= 100.5);
        assert!(!fit("short", setting, 100.0, Font::DEFAULT).1);
    }
}
