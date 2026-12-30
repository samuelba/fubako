//! Lists of files as programs hand them to each other, dropped or on the clipboard.

use fubako_core::Location;

pub const URI_LIST: &str = "text/uri-list";
/// What GNOME, Cinnamon and COSMIC file managers put on the clipboard: `copy` or `cut` on the
/// first line, then a URI a line.
pub const GNOME_COPIED: &str = "x-special/gnome-copied-files";
/// `1` beside a URI list that KDE's file managers cut.
pub const KDE_CUT: &str = "application/x-kde-cutselection";

/// The files in a `text/uri-list` (RFC 2483), in order; comments, blank lines and what is no
/// file are skipped.
pub fn read(list: &str) -> Vec<Location> {
    list.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(Location::from_uri)
        .filter(|location| !matches!(location.scheme(), "http" | "https" | "data" | "blob"))
        .collect()
}

pub fn write(files: &[Location]) -> String {
    files
        .iter()
        .map(|file| file.uri() + "\r\n")
        .collect::<String>()
}

/// Files on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub files: Vec<Location>,
    /// They move when pasted.
    pub cut: bool,
}

impl Copied {
    pub fn read_gnome(text: &str) -> Option<Self> {
        let (verb, list) = text.split_once('\n')?;
        let cut = match verb.trim() {
            "cut" => true,
            "copy" => false,
            _ => return None,
        };
        let files = read(list);
        (!files.is_empty()).then_some(Self { files, cut })
    }

    pub fn write_gnome(&self) -> String {
        let verb = if self.cut { "cut" } else { "copy" };
        std::iter::once(verb.to_owned())
            .chain(self.files.iter().map(Location::uri))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The files as text, for editors and terminals.
    pub fn as_text(&self) -> String {
        self.files
            .iter()
            .map(Location::display)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_give_files_in_order_and_skip_the_rest() {
        let list =
            "# from nemo\r\nfile:///tmp/a%20b\r\n\r\nhttps://example.com/x\r\nsmb://nas/p\r\n";
        assert_eq!(
            read(list),
            [
                Location::local("/tmp/a b"),
                Location::from_uri("smb://nas/p").unwrap()
            ]
        );
    }

    #[test]
    fn lists_are_read_back_as_written() {
        let files = vec![Location::local("/tmp/a b"), Location::local("/tmp/ü#%")];
        assert_eq!(read(&write(&files)), files);
    }

    #[test]
    fn cut_and_copied_files_are_told_apart() {
        let copied = Copied {
            files: vec![Location::local("/tmp/a b"), Location::local("/x")],
            cut: true,
        };
        assert_eq!(copied.write_gnome(), "cut\nfile:///tmp/a%20b\nfile:///x");
        assert_eq!(Copied::read_gnome(&copied.write_gnome()), Some(copied));
        assert!(!Copied::read_gnome("copy\nfile:///x").unwrap().cut);
        assert_eq!(Copied::read_gnome("copy\n"), None);
        assert_eq!(Copied::read_gnome("hello\nfile:///x"), None);
    }
}
