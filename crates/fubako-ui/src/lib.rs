//! Fubako's design language: a calm, flat dark or light surface with one vermilion accent and a
//! warm firefly glow, on a 4 px grid with soft radii.

pub mod art;
pub mod icon;
pub mod widget;

use iced::Color;

/// Spacing steps on the 4 px grid.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
}

/// Corner radii.
pub mod radius {
    pub const CONTROL: f32 = 8.0;
    pub const CARD: f32 = 12.0;
    pub const FLOATING: f32 = 16.0;
    pub const PILL: f32 = 999.0;
}

/// Shu, the vermilion of a hanko seal.
pub const SHU: Color = rgb(0xe4, 0x57, 0x2e);
/// The same with more pigment, which light text can be read on.
const SHU_DEEP: Color = rgb(0xc8, 0x45, 0x1f);
/// The amber glow of a firefly: something new or waiting.
pub const GLOW: Color = rgb(0xff, 0xc8, 0x61);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scheme {
    #[default]
    Dark,
    Light,
}

/// The colors of one scheme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub scheme: Scheme,
    pub background: Color,
    /// Raised surfaces, from the lowest (cards) to the highest (pressed controls).
    pub surface: [Color; 3],
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    /// The accent for small text.
    pub accent_text: Color,
    /// The accent as the ground of a label.
    pub accent_fill: Color,
    /// Text and icons on the accent.
    pub on_accent: Color,
    pub success: Color,
    pub danger: Color,
    pub warning: Color,
    /// Dims what lies behind a dialog.
    pub scrim: Color,
}

impl Palette {
    pub const DARK: Palette = Palette {
        scheme: Scheme::Dark,
        background: rgb(0x16, 0x18, 0x1d),
        surface: [
            rgb(0x1d, 0x20, 0x27),
            rgb(0x24, 0x28, 0x32),
            rgb(0x2c, 0x31, 0x3c),
        ],
        border: rgba(0xff, 0xff, 0xff, 0.08),
        text: rgb(0xe6, 0xe8, 0xee),
        muted: rgb(0x9a, 0xa1, 0xae),
        accent: SHU,
        accent_text: rgb(0xf4, 0x7a, 0x55),
        accent_fill: SHU_DEEP,
        on_accent: rgb(0xff, 0xf8, 0xf2),
        success: rgb(0x4c, 0xc3, 0x8a),
        danger: rgb(0xf4, 0x78, 0x78),
        warning: GLOW,
        scrim: rgba(0x0b, 0x0c, 0x10, 0.55),
    };

    pub const LIGHT: Palette = Palette {
        scheme: Scheme::Light,
        background: rgb(0xf4, 0xef, 0xe6),
        surface: [
            rgb(0xfb, 0xf8, 0xf2),
            rgb(0xef, 0xe8, 0xdc),
            rgb(0xe6, 0xdd, 0xce),
        ],
        border: rgba(0x1f, 0x1d, 0x1a, 0.12),
        text: rgb(0x1f, 0x1d, 0x1a),
        muted: rgb(0x5d, 0x57, 0x4e),
        accent: SHU,
        accent_text: rgb(0xa9, 0x3a, 0x17),
        accent_fill: SHU_DEEP,
        on_accent: rgb(0xff, 0xf8, 0xf2),
        success: rgb(0x1c, 0x70, 0x49),
        danger: rgb(0xb3, 0x2f, 0x2f),
        warning: rgb(0x85, 0x56, 0x04),
        scrim: rgba(0x0b, 0x0c, 0x10, 0.45),
    };

    pub const fn of(scheme: Scheme) -> Palette {
        match scheme {
            Scheme::Dark => Self::DARK,
            Scheme::Light => Self::LIGHT,
        }
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    rgba(r, g, b, 1.0)
}

#[allow(clippy::cast_lossless)]
const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

/// Dark or light text, whichever reads better on `background`.
pub fn readable_on(background: Color) -> Color {
    let (dark, light) = (Palette::LIGHT.text, Palette::DARK.text);
    if dark.relative_contrast(background) > light.relative_contrast(background) {
        dark
    } else {
        light
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_share_the_accent() {
        assert_eq!(
            Palette::of(Scheme::Dark).accent,
            Palette::of(Scheme::Light).accent
        );
        assert_eq!(Palette::of(Scheme::Light).scheme, Scheme::Light);
    }

    #[test]
    fn text_contrasts_with_its_background() {
        assert_eq!(readable_on(Color::WHITE), Palette::LIGHT.text);
        assert_eq!(readable_on(Color::BLACK), Palette::DARK.text);
        assert_eq!(readable_on(Palette::DARK.background), Palette::DARK.text);
        assert_eq!(readable_on(Palette::LIGHT.background), Palette::LIGHT.text);
    }

    #[test]
    fn small_text_can_be_read_everywhere() {
        const ENOUGH: f32 = 4.5;
        for palette in [Palette::DARK, Palette::LIGHT] {
            let colors = [
                palette.text,
                palette.muted,
                palette.accent_text,
                palette.success,
                palette.danger,
                palette.warning,
            ];
            for ground in palette.surface.into_iter().chain([palette.background]) {
                for color in colors {
                    let contrast = color.relative_contrast(ground);
                    let scheme = palette.scheme;
                    assert!(contrast >= ENOUGH, "{scheme:?} {color:?}: {contrast}");
                }
            }
            for (label, fill) in [
                (palette.on_accent, palette.accent_fill),
                (readable_on(palette.danger), palette.danger),
            ] {
                assert!(label.relative_contrast(fill) >= ENOUGH);
            }
        }
    }

    #[test]
    fn hex_conversion() {
        assert!((SHU.r - 228.0 / 255.0).abs() < f32::EPSILON);
        assert!((Palette::DARK.scrim.a - 0.55).abs() < f32::EPSILON);
    }
}
