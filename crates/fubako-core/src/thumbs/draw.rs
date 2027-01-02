//! Pictures of pictures, drawn here: photos, drawings and icons.

use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
use std::path::Path;
use std::sync::Arc;

use image::error::{LimitError, LimitErrorKind};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder as _, ImageError, ImageFormat, ImageReader, Limits};
use resvg::{tiny_skia, usvg};

use super::{Picture, apart};

/// Fonts that most systems have one of.
const STAND_INS: [&str; 6] = [
    "Liberation Sans",
    "Noto Sans",
    "DejaVu Sans",
    "Open Sans",
    "Adwaita Sans",
    "Cantarell",
];
const SVG: &str = "image/svg+xml";
/// The most memory a picture may take while it is read: about a photo of 120 megapixels.
const MOST_MEMORY: u64 = 512 << 20;
/// The largest drawing that is read, in bytes.
const MOST_SVG: u64 = 16 << 20;

fn format(content_type: &str) -> Option<ImageFormat> {
    let format = ImageFormat::from_mime_type(content_type)?;
    format.reading_enabled().then_some(format)
}

pub fn can_draw(content_type: &str) -> bool {
    content_type == SVG || format(content_type).is_some()
}

pub fn open(path: &Path) -> Result<File, String> {
    if !path.metadata().is_ok_and(|status| status.is_file()) {
        return Err("it is no regular file".to_owned());
    }
    File::open(path).map_err(|error| error.to_string())
}

/// The picture in the file at `path`, no larger than `side`.
pub fn draw(
    path: &Path,
    content_type: &str,
    side: u32,
    cancellable: &gio::Cancellable,
) -> Result<Picture, String> {
    let file = open(path)?;
    if content_type == SVG {
        return apart::drawing(file, side, cancellable);
    }
    let format = format(content_type).ok_or("it is no picture that can be read")?;
    let reader = ImageReader::with_format(BufReader::new(file), format);
    photo(reader, side).map_err(|error| error.to_string())
}

/// The picture these bytes stand for, no larger than `side`.
pub fn decode(bytes: &[u8], side: u32) -> Result<Picture, String> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let reader = reader.map_err(|error| error.to_string())?;
    photo(reader, side).map_err(|error| error.to_string())
}

fn photo(mut reader: ImageReader<impl BufRead + Seek>, side: u32) -> image::ImageResult<Picture> {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    // The decoder keeps the limit for itself only, and not for the picture that comes out.
    if decoder.total_bytes() > MOST_MEMORY {
        let kind = LimitErrorKind::InsufficientMemory;
        return Err(ImageError::Limits(LimitError::from_kind(kind)));
    }
    let turned = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    // Small ones stay as they are.
    if picture.width().max(picture.height()) > side {
        picture = picture.thumbnail(side, side);
    }
    picture.apply_orientation(turned);
    let picture = picture.into_rgba8();
    Ok(Picture {
        width: picture.width(),
        height: picture.height(),
        pixels: picture.into_raw(),
    })
}

pub fn dimensions(path: &Path, content_type: &str) -> Option<(u32, u32)> {
    let format = format(content_type)?;
    let file = path.metadata().ok()?.is_file().then(|| File::open(path))?;
    let reader = ImageReader::with_format(BufReader::new(file.ok()?), format);
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    let lying = matches!(
        decoder.orientation().ok()?,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Some(if lying {
        (height, width)
    } else {
        (width, height)
    })
}

/// Draws an SVG. One that is made for it can take any amount of memory, time or stack, so this is
/// only for [`apart`].
pub fn drawing(svg: impl Read, side: u32) -> Result<Picture, String> {
    let mut bytes = Vec::new();
    svg.take(MOST_SVG + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MOST_SVG {
        return Err("the drawing is too large".to_owned());
    }
    let options = usvg::Options {
        fontdb: fonts(&bytes),
        // It must not have other files read, only what is in itself.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            ..usvg::ImageHrefResolver::default()
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(&bytes, &options).map_err(|error| error.to_string())?;
    let size = tree.size();
    #[allow(clippy::cast_precision_loss)] // at most some thousands
    let scale = side as f32 / size.width().max(size.height());
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // no more than `side`
    let pixels = |length: f32| ((length * scale).round() as u32).clamp(1, side);
    let (width, height) = (pixels(size.width()), pixels(size.height()));
    let mut canvas = tiny_skia::Pixmap::new(width, height).ok_or("the drawing has no size")?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut canvas.as_mut());
    let pixels = canvas.pixels().iter().flat_map(|pixel| {
        let color = pixel.demultiply();
        [color.red(), color.green(), color.blue(), color.alpha()]
    });
    Ok(Picture {
        width,
        height,
        pixels: pixels.collect(),
    })
}

/// The fonts of the system, which take a while to find, if there may be any text in `svg`.
fn fonts(svg: &[u8]) -> Arc<usvg::fontdb::Database> {
    let mut fonts = usvg::fontdb::Database::new();
    let packed = svg.starts_with(&[0x1f, 0x8b]);
    if packed || svg.windows(4).any(|part| part == b"text") {
        fonts.load_system_fonts();
        // It stands in for those that are not installed, whose text would be left out.
        let stand_in = STAND_INS
            .into_iter()
            .find(|name| has(&fonts, name))
            .map(str::to_owned)
            .or_else(|| {
                fonts
                    .faces()
                    .next()?
                    .families
                    .first()
                    .map(|it| it.0.clone())
            });
        if let Some(name) = stand_in {
            if !has(&fonts, "Times New Roman") {
                fonts.set_serif_family(name.clone());
            }
            if !has(&fonts, "Arial") {
                fonts.set_sans_serif_family(name);
            }
        }
    }
    Arc::new(fonts)
}

fn has(fonts: &usvg::fontdb::Database, family: &str) -> bool {
    let mut names = fonts.faces().flat_map(|face| &face.families);
    names.any(|(name, _)| name == family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_drawn_without_its_font() {
        if fonts(b"text").is_empty() {
            return;
        }
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">
            <text x="1" y="8" font-size="8" font-family="No Such Font">Hi</text></svg>"#;
        let made = drawing(svg.as_bytes(), 64).unwrap();
        assert!(made.pixels.iter().any(|value| *value > 0));
    }

    #[test]
    fn a_small_file_does_not_become_a_huge_photo() {
        let mut photo = Vec::new();
        let mut encoder = png::Encoder::new(&mut photo, 200_000, 200_000);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_chunk(png::chunk::IDAT, &[0; 8]).unwrap();
        drop(writer);
        let error = decode(&photo, 64).unwrap_err();
        assert_eq!(error, "Memory limit exceeded");
    }
}
