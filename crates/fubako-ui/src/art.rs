//! Fubako's own pictures of files and folders: folders of kraft paper, and sheets of paper with
//! a mark for what is on them.

use std::collections::HashMap;
use std::sync::LazyLock;

use iced::widget::svg;

use crate::icon::Icon;

/// Up to this size a sheet of paper is a blur, so only the mark is drawn.
const SMALL: f32 = 24.0;

macro_rules! art {
    ($($name:ident,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Art {
            $($name,)*
        }

        impl Art {
            pub const ALL: &[Art] = &[$(Art::$name,)*];
        }
    };
}

art! {
    Folder,
    HomeFolder,
    DesktopFolder,
    DocumentsFolder,
    DownloadsFolder,
    MusicFolder,
    PicturesFolder,
    VideosFolder,
    ServerFolder,
    LockedFolder,
    Unknown,
    Text,
    Code,
    Config,
    Document,
    Pdf,
    Table,
    Slides,
    Book,
    Image,
    Audio,
    Video,
    Archive,
    Package,
    DiscImage,
    Font,
    Program,
    Script,
    Key,
    Database,
    Contact,
    Calendar,
    Mail,
    Model,
    Link,
}

const BLUE: &str = "#3f7fc4";
const TEAL: &str = "#23918b";
const GREEN: &str = "#3f9a5c";
const VIOLET: &str = "#8461c9";
const PINK: &str = "#c4508a";
const RED: &str = "#d34a3a";
const OCHRE: &str = "#b9782a";
const GRAY: &str = "#7a7f8b";

/// What a picture is made of.
enum Drawing {
    Folder(Option<Icon>),
    Paper(Icon, &'static str),
}

impl Art {
    fn drawing(self) -> Drawing {
        use Drawing::{Folder, Paper};
        match self {
            Self::Folder => Folder(None),
            Self::HomeFolder => Folder(Some(Icon::Home)),
            Self::DesktopFolder => Folder(Some(Icon::Desktop)),
            Self::DocumentsFolder => Folder(Some(Icon::Text)),
            Self::DownloadsFolder => Folder(Some(Icon::Downloads)),
            Self::MusicFolder => Folder(Some(Icon::Notes)),
            Self::PicturesFolder => Folder(Some(Icon::Pictures)),
            Self::VideosFolder => Folder(Some(Icon::Videos)),
            Self::ServerFolder => Folder(Some(Icon::Server)),
            Self::LockedFolder => Folder(Some(Icon::Lock)),
            Self::Unknown => Paper(Icon::Binary, GRAY),
            Self::Text => Paper(Icon::Text, GRAY),
            Self::Code => Paper(Icon::Code, TEAL),
            Self::Config => Paper(Icon::Cog, GRAY),
            Self::Document => Paper(Icon::Text, BLUE),
            Self::Pdf => Paper(Icon::Text, RED),
            Self::Table => Paper(Icon::Table, GREEN),
            Self::Slides => Paper(Icon::Slides, OCHRE),
            Self::Book => Paper(Icon::Book, VIOLET),
            Self::Image => Paper(Icon::Pictures, VIOLET),
            Self::Audio => Paper(Icon::Notes, PINK),
            Self::Video => Paper(Icon::Videos, BLUE),
            Self::Archive => Paper(Icon::Archive, OCHRE),
            Self::Package => Paper(Icon::Package, OCHRE),
            Self::DiscImage => Paper(Icon::Disc, GRAY),
            Self::Font => Paper(Icon::Type, RED),
            Self::Program => Paper(Icon::Play, GREEN),
            Self::Script => Paper(Icon::Terminal, GREEN),
            Self::Key => Paper(Icon::Key, OCHRE),
            Self::Database => Paper(Icon::Database, TEAL),
            Self::Contact => Paper(Icon::Contact, BLUE),
            Self::Calendar => Paper(Icon::Calendar, RED),
            Self::Mail => Paper(Icon::Mail, BLUE),
            Self::Model => Paper(Icon::Model, TEAL),
            Self::Link => Paper(Icon::Link, GRAY),
        }
    }

    /// The picture for drawing at `side` logical pixels.
    pub fn handle(self, side: f32) -> svg::Handle {
        static HANDLES: LazyLock<HashMap<(Art, bool), svg::Handle>> = LazyLock::new(|| {
            let sizes = [true, false];
            let all = Art::ALL
                .iter()
                .flat_map(|art| sizes.map(|small| (*art, small)));
            all.map(|(art, small)| {
                let picture = art.svg(small).into_bytes();
                ((art, small), svg::Handle::from_memory(picture))
            })
            .collect()
        });
        HANDLES[&(self, side <= SMALL)].clone()
    }

    /// The picture for a file with this MIME type.
    pub fn of(content_type: &str, name: &str) -> Self {
        let (group, kind) = content_type.split_once('/').unwrap_or_default();
        match group {
            "inode" if kind == "directory" => return Self::Folder,
            "inode" if kind == "symlink" => return Self::Link,
            "inode" if kind == "x-empty" => return Self::Text,
            "image" => return Self::Image,
            "audio" => return Self::Audio,
            "video" => return Self::Video,
            "font" => return Self::Font,
            "model" => return Self::Model,
            "message" => return Self::Mail,
            _ => {}
        }
        by_kind(kind)
            .or_else(|| by_word(kind))
            .or_else(|| by_name(name))
            .unwrap_or(match (group, kind) {
                ("text", "plain") => Self::Text,
                ("text", _) => Self::Code,
                _ => Self::Unknown,
            })
    }

    fn svg(self, small: bool) -> String {
        let body = match (self.drawing(), small) {
            (Drawing::Folder(mark), _) => folder(mark, small),
            (Drawing::Paper(mark, tone), false) => paper(mark, tone),
            (Drawing::Paper(mark, tone), true) => format!(
                r#"<g transform="translate(5 5) scale(2.25)" fill="none" stroke="{tone}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">{}</g>"#,
                mark.drawing()
            ),
        };
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">{body}</svg>"#
        )
    }
}

/// The mark of files that are copied.
const COPIES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
<circle cx="10" cy="10" r="9" fill="#2f9e5b" stroke="#fff" stroke-width="1.5"/>
<path d="M10 5.5v9M5.5 10h9" stroke="#fff" stroke-width="2" stroke-linecap="round"/></svg>"##;

/// Up to a few pictures behind one another, the first in front, for dragging files, with a plus if
/// that `copies` them. Gives the side of the whole in pixels, and the pixels as premultiplied BGRA.
pub fn stack(arts: &[Art], side: f32, scale: u32, copies: bool) -> Option<(u32, Vec<u8>)> {
    use resvg::{render, tiny_skia, usvg};
    const STEP: f32 = 7.0;
    const MARK: f32 = 20.0;
    #[allow(clippy::cast_precision_loss)] // a handful of small pictures
    let (steps, scaled) = (arts.len().saturating_sub(1) as f32 * STEP, scale as f32);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // The compositor takes only whole multiples of the scale.
    let whole = (side + steps).ceil().max(0.0) as u32 * scale;
    let mut picture = tiny_skia::Pixmap::new(whole, whole)?;
    let mut offset = steps;
    for art in arts.iter().rev() {
        let options = usvg::Options::default();
        let tree = usvg::Tree::from_str(&art.svg(side <= SMALL), &options).ok()?;
        let size = side / tree.size().width() * scaled;
        let place = tiny_skia::Transform::from_scale(size, size)
            .post_translate(offset * scaled, offset * scaled);
        render(&tree, place, &mut picture.as_mut());
        offset -= STEP;
    }
    if copies {
        let tree = usvg::Tree::from_str(COPIES, &usvg::Options::default()).ok()?;
        let size = MARK / tree.size().width() * scaled;
        let corner = (side - MARK) * scaled;
        let place = tiny_skia::Transform::from_scale(size, size).post_translate(corner, corner);
        render(&tree, place, &mut picture.as_mut());
    }
    let mut pixels = picture.take();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some((whole, pixels))
}

fn by_kind(kind: &str) -> Option<Art> {
    Some(match kind {
        "pdf" | "postscript" => Art::Pdf,
        "markdown" | "x-markdown" | "x-log" | "x-readme" | "x-changelog" => Art::Text,
        "csv" | "tab-separated-values" | "vnd.ms-excel" => Art::Table,
        "epub+zip" | "x-mobipocket-ebook" | "x-fictionbook+xml" => Art::Book,
        "rtf" | "msword" | "x-tex" | "vnd.oasis.opendocument.text" => Art::Document,
        "vnd.ms-powerpoint" => Art::Slides,
        "json" | "x-yaml" | "yaml" | "toml" | "xml" | "x-desktop" => Art::Config,
        "vcard" => Art::Contact,
        "calendar" => Art::Calendar,
        "x-shellscript" | "x-fishscript" => Art::Script,
        "x-executable"
        | "x-pie-executable"
        | "vnd.appimage"
        | "x-iso9660-appimage"
        | "x-ms-dos-executable"
        | "vnd.microsoft.portable-executable" => Art::Program,
        "x-sharedlib" | "x-object" => Art::Unknown,
        "x-rpm"
        | "vnd.debian.binary-package"
        | "x-deb"
        | "vnd.flatpak"
        | "vnd.flatpak.ref"
        | "vnd.android.package-archive"
        | "java-archive"
        | "x-java-archive" => Art::Package,
        "vnd.efi.iso" | "x-cd-image" | "x-raw-disk-image" | "vnd.efi.img" | "x-qemu-disk" => {
            Art::DiscImage
        }
        "vnd.sqlite3" | "x-sqlite3" | "sql" => Art::Database,
        "pgp-encrypted" | "pgp-keys" | "x-pem-key" | "x-x509-ca-cert" | "pkcs8" | "x-pkcs12"
        | "pkix-cert" | "x-keepass2" => Art::Key,
        "javascript" | "x-javascript" | "ecmascript" | "typescript" | "x-php" | "x-ruby"
        | "x-perl" | "x-python" => Art::Code,
        _ => return None,
    })
}

/// Families of types with many members, told by a word in their name.
fn by_word(kind: &str) -> Option<Art> {
    const WORDS: [(&[&str], Art); 6] = [
        (&["wordprocessingml", "opendocument.text"], Art::Document),
        (&["spreadsheet"], Art::Table),
        (&["presentation"], Art::Slides),
        (&["font"], Art::Font),
        (
            &[
                "zip", "tar", "compress", "rar", "xz", "7z", "gzip", "archive", "zstd", "cpio",
            ],
            Art::Archive,
        ),
        (&["x-python", "x-lua"], Art::Code),
    ];
    WORDS
        .iter()
        .find(|(words, _)| words.iter().any(|word| kind.contains(word)))
        .map(|(_, art)| *art)
}

/// Names of files that programs only know as text.
fn by_name(name: &str) -> Option<Art> {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    Some(match extension?.to_ascii_lowercase().as_str() {
        "conf" | "cfg" | "ini" | "toml" | "yaml" | "yml" | "ron" | "lock" | "service" => {
            Art::Config
        }
        "rs" | "ts" | "tsx" | "jsx" | "go" | "zig" | "nix" | "vue" | "svelte" => Art::Code,
        "log" | "txt" => Art::Text,
        "pem" | "key" | "pub" | "crt" | "gpg" => Art::Key,
        "stl" | "step" | "stp" | "obj" | "3mf" | "gltf" | "glb" | "urdf" => Art::Model,
        "db" | "sqlite" | "sqlite3" => Art::Database,
        _ => return None,
    })
}

fn folder(mark: Option<Icon>, small: bool) -> String {
    let mark = mark.map_or_else(String::new, |mark| {
        // Small folders hold a mark as large as fits.
        let (x, y, scale) = if small { (17.0, 24.0, 1.25) } else { (20.6, 27.6, 0.95) };
        format!(
            r##"<g transform="translate({x} {y}) scale({scale})" fill="none" stroke="#7d4a14" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" opacity="0.85">{}</g>"##,
            mark.drawing()
        )
    });
    format!(
        r##"<defs><linearGradient id="f" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#f0bb6b"/><stop offset="1" stop-color="#db943f"/></linearGradient></defs>
<path d="M5 17a6 6 0 0 1 6-6h11.6a6 6 0 0 1 4.5 2l3 3.4a2 2 0 0 0 1.5.6H53a6 6 0 0 1 6 6v20H5z" fill="#b3712b"/>
<rect x="9.500" y="19.500" width="45" height="16" rx="3" fill="#fbf6ea"/>
<rect x="5" y="23.500" width="54" height="31" rx="6" fill="url(#f)"/>
<rect x="9" y="24.700" width="46" height="1.200" rx=".6" fill="#fff" opacity=".45"/>{mark}"##
    )
}

fn paper(mark: Icon, tone: &str) -> String {
    format!(
        r##"<defs><linearGradient id="p" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fdfbf6"/><stop offset="1" stop-color="#ebe5d9"/></linearGradient></defs>
<path d="M12 9.500A5.500 5.500 0 0 1 17.500 4H37l15 15v35.500a5.500 5.500 0 0 1-5.500 5.500h-29a5.500 5.500 0 0 1-5.500-5.500z" fill="url(#p)" stroke="#5a5040" stroke-opacity=".28"/>
<path d="M37 4l15 15H41.500A4.500 4.500 0 0 1 37 14.500z" fill="#cfc6b4"/>
<g transform="translate(18.800 26) scale(1.100)" fill="none" stroke="{tone}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</g>"##,
        mark.drawing()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_get_the_picture_of_their_kind() {
        for (content_type, name, art) in [
            ("inode/directory", "src", Art::Folder),
            ("image/png", "a.png", Art::Image),
            ("application/pdf", "a.pdf", Art::Pdf),
            ("application/x-compressed-tar", "a.tar.gz", Art::Archive),
            ("application/zip", "a.zip", Art::Archive),
            (
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                "a.xlsx",
                Art::Table,
            ),
            (
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                "a.docx",
                Art::Document,
            ),
            ("text/plain", "notes", Art::Text),
            ("text/plain", "a.conf", Art::Config),
            ("text/rust", "a.rs", Art::Code),
            ("text/x-shellscript", "run", Art::Script),
            ("application/octet-stream", "blob", Art::Unknown),
            ("application/octet-stream", "part.stl", Art::Model),
            ("", "odd", Art::Unknown),
        ] {
            assert_eq!(Art::of(content_type, name), art, "{content_type} {name}");
        }
    }

    #[test]
    fn dragged_files_lie_behind_one_another() {
        let (one, _) = stack(&[Art::Folder], 48.0, 1, false).unwrap();
        let (side, pixels) = stack(&[Art::Folder, Art::Pdf, Art::Text], 48.0, 2, false).unwrap();
        assert_eq!((one, side), (48, 124));
        assert_eq!(pixels.len(), 124 * 124 * 4);
        assert!(pixels.iter().any(|byte| *byte != 0));
        assert_eq!(stack(&[], 0.0, 1, false), None);
    }

    #[test]
    fn copies_have_a_mark_on_the_first_file() {
        let drawn = |copies| stack(&[Art::Folder, Art::Pdf], 48.0, 1, copies).unwrap();
        let ((side, usual), (marked_side, marked)) = (drawn(false), drawn(true));
        assert_eq!(side, marked_side);
        let pixel = |pixels: &[u8], x: usize, y: usize| {
            let start = (y * side as usize + x) * 4;
            pixels[start..start + 4].to_vec()
        };
        assert_eq!(pixel(&marked, 31, 38), [0x5b, 0x9e, 0x2f, 0xff]);
        assert_ne!(pixel(&usual, 31, 38), pixel(&marked, 31, 38));
        assert_eq!(pixel(&usual, 10, 20), pixel(&marked, 10, 20));
    }

    #[test]
    fn every_picture_is_an_svg_at_both_sizes() {
        for art in Art::ALL {
            for small in [true, false] {
                let svg = art.svg(small);
                assert!(
                    svg.starts_with("<svg") && svg.ends_with("</svg>"),
                    "{art:?}"
                );
            }
            assert_ne!(art.handle(16.0).id(), 0);
        }
    }
}
