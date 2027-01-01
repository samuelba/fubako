//! The window's look, drawn from the design tokens in `fubako-ui`.

use fubako_ui::icon::Icon;
use fubako_ui::{Palette, Scheme, radius};
use iced::widget::{checkbox, container, scrollable, svg, text, text_input};
use iced::{Background, Border, Color, Element, Theme};

use super::geometry;

/// An iced theme built from `palette`, so stock widgets match the custom ones.
pub fn theme(palette: Palette) -> Theme {
    let name = match palette.scheme {
        Scheme::Dark => "Fubako dark",
        Scheme::Light => "Fubako light",
    };
    Theme::custom(
        name,
        iced::theme::Palette {
            background: palette.background,
            text: palette.text,
            primary: palette.accent,
            success: palette.success,
            warning: palette.warning,
            danger: palette.danger,
        },
    )
}

pub fn background(palette: Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(palette.text),
        background: Some(Background::Color(palette.background)),
        ..container::Style::default()
    }
}

/// Dims the window behind a dialog.
pub fn scrim(palette: Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(palette.scrim)),
        ..container::Style::default()
    }
}

pub fn check(palette: Palette) -> impl Fn(&Theme, checkbox::Status) -> checkbox::Style {
    move |_, status| {
        let (checked, hovered) = match status {
            checkbox::Status::Hovered { is_checked } => (is_checked, true),
            checkbox::Status::Active { is_checked } | checkbox::Status::Disabled { is_checked } => {
                (is_checked, false)
            }
        };
        let (fill, line) = match (checked, hovered) {
            (true, _) => (palette.accent, palette.accent),
            (false, true) => (palette.surface[2], palette.muted),
            (false, false) => (palette.surface[1], palette.border),
        };
        checkbox::Style {
            background: Background::Color(fill),
            icon_color: palette.on_accent,
            border: Border {
                color: line,
                width: 1.0,
                radius: 4.0.into(),
            },
            text_color: Some(palette.text),
        }
    }
}

pub fn input(
    palette: Palette,
    error: bool,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let border = match (error, status) {
            (true, _) => palette.danger,
            (false, text_input::Status::Focused { .. }) => palette.accent,
            (false, text_input::Status::Hovered) => palette.muted.scale_alpha(0.6),
            _ => palette.border,
        };
        text_input::Style {
            background: Background::Color(palette.surface[0]),
            border: Border {
                color: border,
                width: 1.0,
                radius: radius::CONTROL.into(),
            },
            icon: palette.muted,
            placeholder: palette.muted,
            value: palette.text,
            selection: palette.accent.scale_alpha(0.35),
        }
    }
}

pub fn icon<'a, Message: 'a>(icon: Icon, side: f32, color: Color) -> Element<'a, Message> {
    svg(icon.handle())
        .width(side)
        .height(side)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

pub fn muted(palette: Palette) -> impl Fn(&Theme) -> text::Style {
    move |_| text::Style {
        color: Some(palette.muted),
    }
}

/// The sidebar, a shade off the files beside it.
pub fn side(palette: Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(palette.text),
        background: Some(Background::Color(palette.surface[0])),
        ..container::Style::default()
    }
}

/// A scrollbar as thin as the one beside the files.
pub fn bar() -> scrollable::Scrollbar {
    let width = geometry::BAR - 2.0 * geometry::BESIDE_BAR;
    scrollable::Scrollbar::new()
        .width(width)
        .scroller_width(width)
}

/// Lets a list scroll up and down with such a bar.
pub fn down() -> scrollable::Direction {
    scrollable::Direction::Vertical(bar())
}

/// The look of that bar, which shows only while the pointer is there.
pub fn scroller(palette: Palette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    scroller_at_rest(palette, 0.0)
}

/// The same for a list that may not look as if it went on.
pub fn steady_scroller(
    palette: Palette,
) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    scroller_at_rest(palette, 0.2)
}

fn scroller_at_rest(
    palette: Palette,
    rest: f32,
) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let strength = match status {
            scrollable::Status::Active { .. } => rest,
            scrollable::Status::Hovered { .. } => 0.28,
            scrollable::Status::Dragged { .. } => 0.55,
        };
        let rail = scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: Background::Color(palette.muted.scale_alpha(strength)),
                border: Border {
                    radius: radius::PILL.into(),
                    ..Border::default()
                },
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
            ..scrollable::default(theme, status)
        }
    }
}
