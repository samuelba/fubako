//! The cache of thumbnails that all programs of the desktop share.

use std::fs::{DirBuilder, File};
use std::io::{BufReader, BufWriter};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use super::{Picture, Size};

const URI: &str = "Thumb::URI";
const MODIFIED: &str = "Thumb::MTime";
/// What failed here may work in a later version.
const FAILED: &str = concat!("fail/fubako-", env!("CARGO_PKG_VERSION"));
/// No thumbnail is larger, whatever its file says.
const MOST_SIDE: u32 = 1024;

#[derive(Debug)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// True for files in the cache, which get no thumbnails themselves.
    pub fn holds(&self, path: &Path) -> bool {
        path.starts_with(&self.folder)
    }

    fn place(&self, folder: &str, uri: &str) -> PathBuf {
        let name = glib::compute_checksum_for_string(glib::ChecksumType::Md5, uri);
        let name = name.unwrap_or_default();
        self.folder.join(folder).join(format!("{name}.png"))
    }

    /// The thumbnail of this size, or a larger one there is, if it is of the file as it is now.
    pub fn find(&self, uri: &str, modified: i64, size: Size) -> Option<Picture> {
        [Size::Normal, Size::Large, Size::ExtraLarge]
            .into_iter()
            .filter(|other| *other >= size)
            .find_map(|size| read(&self.place(size.folder(), uri), uri, modified))
    }

    pub fn has_failed(&self, uri: &str, modified: i64) -> bool {
        let Ok(file) = File::open(self.place(FAILED, uri)) else {
            return false;
        };
        let reader = png::Decoder::new(BufReader::new(file)).read_info();
        reader.is_ok_and(|reader| is_of(reader.info(), uri, modified))
    }

    pub fn save(
        &self,
        uri: &str,
        modified: i64,
        size: Size,
        picture: &Picture,
    ) -> std::io::Result<()> {
        write(&self.place(size.folder(), uri), uri, modified, picture)
    }

    /// Notes that there is no picture of this file, so that nobody tries again and again.
    pub fn save_failure(&self, uri: &str, modified: i64) -> std::io::Result<()> {
        let nothing = Picture {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
        };
        write(&self.place(FAILED, uri), uri, modified, &nothing)
    }
}

fn is_of(info: &png::Info<'_>, uri: &str, modified: i64) -> bool {
    let text = |key: &str| {
        let latin = info.uncompressed_latin1_text.iter();
        let mut latin = latin.filter(|text| text.keyword == key);
        let mut utf8 = info.utf8_text.iter().filter(|text| text.keyword == key);
        let latin = latin.next().map(|text| text.text.clone());
        latin.or_else(|| utf8.next()?.get_text().ok())
    };
    // Some programs keep a fraction of the second.
    let seconds = text(MODIFIED).and_then(|text| text.split('.').next()?.parse().ok());
    seconds == Some(modified) && text(URI).as_deref() == Some(uri)
}

fn read(path: &Path, uri: &str, modified: i64) -> Option<Picture> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path).ok()?));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if !is_of(info, uri, modified) || info.width.max(info.height) > MOST_SIDE {
        return None;
    }
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    let bytes = &buffer[..frame.buffer_size()];
    let pixels = match frame.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => spread(bytes, 3, |it| [it[0], it[1], it[2], 255]),
        png::ColorType::GrayscaleAlpha => spread(bytes, 2, |it| [it[0], it[0], it[0], it[1]]),
        png::ColorType::Grayscale => spread(bytes, 1, |it| [it[0], it[0], it[0], 255]),
        png::ColorType::Indexed => return None,
    };
    Some(Picture {
        width: frame.width,
        height: frame.height,
        pixels,
    })
}

fn spread(bytes: &[u8], step: usize, color: impl Fn(&[u8]) -> [u8; 4]) -> Vec<u8> {
    bytes.chunks_exact(step).flat_map(color).collect()
}

/// Writes a thumbnail whole or not at all, since others may read it any time. Only the user may
/// read it, as the file it is of may be private.
fn write(path: &Path, uri: &str, modified: i64, picture: &Picture) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(path);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let file = tempfile::Builder::new()
        .prefix(".fubako-")
        .tempfile_in(folder)?;
    let mut encoder = png::Encoder::new(BufWriter::new(&file), picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    for (key, value) in [
        (URI, uri.to_owned()),
        (MODIFIED, modified.to_string()),
        ("Software", "Fubako".to_owned()),
    ] {
        encoder.add_text_chunk(key.to_owned(), value)?;
    }
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&picture.pixels)?;
    writer.finish()?;
    file.persist(path)?;
    Ok(())
}
