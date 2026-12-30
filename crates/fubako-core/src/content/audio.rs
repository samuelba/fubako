//! What music says of itself.

use std::borrow::Cow;
use std::path::Path;

use lofty::file::{AudioFile as _, TaggedFileExt as _};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::Accessor as _;

use crate::entry::plain;
use crate::thumbs::{self, Picture};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Audio {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<u16>,
    pub genre: Option<String>,
    /// In seconds.
    pub length: Option<u64>,
    /// In thousands of bits a second.
    pub bitrate: Option<u32>,
    pub cover: Option<Picture>,
}

/// Reads the tags of the file at `path`, and its cover no larger than `side`.
pub fn read(path: &Path, side: u32) -> Result<Audio, String> {
    if !path.metadata().is_ok_and(|status| status.is_file()) {
        return Err("it is no regular file".to_owned());
    }
    let probe = Probe::open(path).map_err(|error| error.to_string())?;
    let probe = probe.guess_file_type().map_err(|error| error.to_string())?;
    let file = probe.read().map_err(|error| error.to_string())?;
    let properties = file.properties();
    let audio = Audio {
        length: Some(properties.duration().as_secs()).filter(|seconds| *seconds > 0),
        bitrate: properties.audio_bitrate().filter(|rate| *rate > 0),
        ..Audio::default()
    };
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
        return Ok(audio);
    };
    let text = |value: Option<Cow<'_, str>>| {
        let value = value?;
        let value = value.trim();
        (!value.is_empty()).then(|| plain(value).into_owned())
    };
    let pictures = tag.pictures();
    let front = |picture: &&lofty::picture::Picture| picture.pic_type() == PictureType::CoverFront;
    let cover = pictures.iter().find(front).or_else(|| pictures.first());
    Ok(Audio {
        title: text(tag.title()),
        artist: text(tag.artist()),
        album: text(tag.album()),
        genre: text(tag.genre()),
        year: tag.date().map(|date| date.year).filter(|year| *year > 0),
        cover: cover.and_then(|cover| thumbs::decode(cover.data(), side).ok()),
        ..audio
    })
}

#[cfg(test)]
mod tests {
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture as Cover};
    use lofty::tag::{Tag, TagExt as _, TagType};

    use super::*;

    /// A second of silence, as a WAV file.
    fn silence() -> Vec<u8> {
        let mut wav = b"RIFF".to_vec();
        wav.extend(8036_u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend([1_u16, 1].map(u16::to_le_bytes).concat());
        wav.extend([8000_u32, 8000].map(u32::to_le_bytes).concat());
        wav.extend([1_u16, 8].map(u16::to_le_bytes).concat());
        wav.extend(b"data");
        wav.extend(8000_u32.to_le_bytes());
        wav.extend([0; 8000]);
        wav
    }

    fn square() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(8, 8)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn music_tells_its_title_length_and_cover() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.wav");
        std::fs::write(&path, silence()).unwrap();
        let bare = read(&path, 64).unwrap();
        assert_eq!((bare.length, bare.title), (Some(1), None));
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("Rain\u{202e}".to_owned());
        tag.set_artist("  ".to_owned());
        tag.push_picture(
            Cover::unchecked(square())
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Png)
                .build(),
        );
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        let audio = read(&path, 4).unwrap();
        assert_eq!(audio.title.as_deref(), Some("Rain\u{fffd}"));
        assert_eq!(audio.artist, None);
        let cover = audio.cover.unwrap();
        assert_eq!((cover.width, cover.height), (4, 4));
    }

    #[test]
    fn what_is_no_music_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.mp3");
        std::fs::write(&path, "words").unwrap();
        assert!(read(&path, 64).is_err());
        assert!(read(folder.path(), 64).is_err());
    }
}
