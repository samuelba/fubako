//! The beginning of a text file.

use gio::prelude::*;

use crate::{Error, Location, Result};

/// Longer lines are cut, as those of files that programs write for programs.
const LONGEST_LINE: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    /// False if there is more in the file.
    pub whole: bool,
}

/// Whether files of this kind are text, by what the system knows of it.
pub fn is_text(content_type: &str) -> bool {
    const ALSO: &[&str] = &[
        "application/json",
        "application/toml",
        "application/yaml",
        "application/xml",
        "application/javascript",
        "application/x-shellscript",
        "application/x-desktop",
        "application/sql",
        "image/svg+xml",
    ];
    gio::content_type_is_a(content_type, "text/plain")
        || content_type.starts_with("text/")
        || ALSO.contains(&content_type)
}

/// Reads up to `most` bytes of the file.
pub fn read(file: &Location, most: usize, cancellable: &gio::Cancellable) -> Result<Text> {
    let stream = file.file().read(Some(cancellable))?;
    // One byte more tells whether there is more.
    let mut buffer = vec![0; most + 1];
    let (read, problem) = stream.read_all(&mut buffer, Some(cancellable))?;
    if let Some(problem) = problem {
        return Err(problem.into());
    }
    let more = read > most;
    let text = decode(&buffer[..read.min(most)], more);
    let text = text.ok_or_else(|| Error::Other("It is not text".to_owned()))?;
    let (text, cut) = tidy(&text);
    Ok(Text {
        text,
        whole: !more && !cut,
    })
}

/// The text the bytes stand for; `None` if they seem to be something else. The last character
/// may be torn if there is `more`.
fn decode(bytes: &[u8], more: bool) -> Option<String> {
    let wide = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.as_chunks().0.iter().copied().map(unit).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => return decode(rest, more),
        [0xFF, 0xFE, rest @ ..] => return Some(wide(rest, u16::from_le_bytes)),
        [0xFE, 0xFF, rest @ ..] => return Some(wide(rest, u16::from_be_bytes)),
        _ if bytes.contains(&0) => return None,
        _ => {}
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(error) if more && error.error_len().is_none() => {
            let whole = &bytes[..error.valid_up_to()];
            Some(String::from_utf8_lossy(whole).into_owned())
        }
        // Older files are mostly in Latin-1, where every byte is a character.
        Err(_) => Some(bytes.iter().copied().map(char::from).collect()),
    }
}

/// Without control characters and what else upsets a layout, and whether a line was cut.
fn tidy(text: &str) -> (String, bool) {
    let mut tidy = String::with_capacity(text.len());
    let mut cut = false;
    let mut length = 0;
    for letter in text.chars() {
        match letter {
            '\n' => {
                tidy.push('\n');
                length = 0;
                continue;
            }
            _ if letter.is_control() && letter != '\t' => continue,
            _ if length > LONGEST_LINE => continue,
            _ if length == LONGEST_LINE => {
                tidy.push('…');
                cut = true;
            }
            '\t' => tidy.push_str("    "),
            _ => tidy.push(letter),
        }
        length += 1;
    }
    (tidy, cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_back(bytes: &[u8], most: usize) -> Result<Text> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        std::fs::write(&path, bytes).unwrap();
        read(&Location::local(&path), most, &gio::Cancellable::new())
    }

    #[test]
    fn text_is_read_in_the_usual_encodings() {
        let text = |bytes: &[u8]| read_back(bytes, 100).unwrap().text;
        assert_eq!(text("文箱\r\n".as_bytes()), "文箱\n");
        assert_eq!(text(b"\xEF\xBB\xBFa"), "a");
        assert_eq!(text(b"\xFF\xFEa\0b\0"), "ab");
        assert_eq!(text(b"\xFE\xFF\0a\0b"), "ab");
        assert_eq!(text(b"Z\xFCrich"), "Zürich");
        assert!(read_back(b"\x7fELF\0\0", 100).is_err());
    }

    #[test]
    fn long_files_and_lines_are_cut_between_characters() {
        let start = read_back("aü".as_bytes(), 2).unwrap();
        assert_eq!((start.text.as_str(), start.whole), ("a", false));
        let long = read_back(&[b'x'; 1000], 2000).unwrap();
        assert_eq!(long.text.chars().count(), LONGEST_LINE + 1);
        assert!(!long.whole);
        assert!(read_back(&[b'x'; LONGEST_LINE], 2000).unwrap().whole);
    }

    #[test]
    fn control_characters_are_left_out() {
        let text = read_back(b"\x1b[31mred\tand\n", 100).unwrap();
        assert_eq!(text.text, "[31mred    and\n");
    }

    #[test]
    fn code_is_text_and_photos_are_not() {
        for kind in ["text/plain", "text/rust", "application/json"] {
            assert!(is_text(kind), "{kind}");
        }
        assert!(!is_text("image/png"));
    }
}
