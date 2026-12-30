//! The window's look, drawn from the design tokens in `fubako-ui`.

use fubako_ui::icon::Icon;
use fubako_ui::{Palette, Scheme, radius};
use iced::widget::{container, scrollable, svg, text, text_input};
use iced::{Background, Border, Color, Element, Theme};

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
pub fn scroller(palette: Palette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let strength = match status {
            scrollable::Status::Active { .. } => 0.0,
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
