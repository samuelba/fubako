//! Line icons from Lucide (ISC), drawn in the current text or accent color.

use iced::widget::svg;

macro_rules! icons {
    ($($name:ident => $file:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($name,)*
        }

        impl Icon {
            pub const ALL: &[Icon] = &[$(Icon::$name,)*];

            const fn bytes(self) -> &'static [u8] {
                match self {
                    $(Icon::$name => include_bytes!(concat!("../../../assets/icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    Warning => "triangle-exclamation-point",
    Shield => "shield-exclamation-point",
    Music => "headphones",
    Trash => "trash",
    TrashEmpty => "trash-empty",
    Back => "arrow-left",
    Forward => "arrow-right",
    Up => "arrow-up",
    Down => "arrow-down",
    Left => "chevron-left",
    Right => "chevron-right",
    Expand => "chevron-down",
    Collapse => "chevron-up",
    Refresh => "refresh-cw",
    Search => "search",
    Close => "x",
    Done => "check",
    Plus => "plus",
    Minus => "minus",
    Edit => "pencil",
    Grid => "layout-grid",
    List => "list",
    Menu => "menu",
    Sidebar => "panel-left",
    Preview => "panel-right",
    Toolbar => "panel-top",
    DualPane => "columns-2",
    Hidden => "eye-off",
    Shown => "eye",
    Settings => "settings",
    More => "ellipsis-vertical",
    Info => "info",
    Error => "circle-x",
    Ok => "circle-check",
    Lock => "lock",
    Home => "house",
    Desktop => "monitor",
    Documents => "file-text",
    Downloads => "download",
    Pictures => "image",
    Videos => "film",
    Recent => "clock",
    Computer => "hard-drive",
    Folder => "folder",
    FolderOpen => "folder-open",
    NewFolder => "folder-plus",
    File => "file",
    NewFile => "file-plus",
    Star => "star",
    Unstar => "star-off",
    Pin => "pin",
    Unpin => "pin-off",
    Bookmark => "bookmark",
    BookmarkAdd => "bookmark-plus",
    Network => "network",
    Server => "server",
    Usb => "usb",
    Drive => "hard-drive",
    Disc => "disc",
    Phone => "smartphone",
    Camera => "camera",
    Eject => "eject",
    Globe => "globe",
    Terminal => "terminal",
    Copy => "copy",
    Cut => "scissors",
    Paste => "clipboard-paste",
    Archive => "archive",
    Extract => "package-open",
    External => "external-link",
    Link => "link",
    Undo => "undo-2",
    Redo => "redo-2",
    Pause => "pause",
    Play => "play",
    Stop => "square",
    Sync => "refresh-ccw",
    Waiting => "cloud-download",
    Paused => "circle-pause",
    Ignored => "circle-slash",
    Light => "sun",
    Dark => "moon",
    New => "sparkles",
    Zoom => "zoom-in",
    Tag => "tag",
    Keyboard => "keyboard",
    Sort => "arrow-up-down",
    Code => "code",
    Notes => "eighth-notes",
    Table => "table",
    Slides => "presentation",
    Type => "type",
    Book => "book-open",
    Key => "key-round",
    Database => "database",
    Binary => "binary",
    Contact => "contact-round",
    Calendar => "calendar",
    Mail => "mail",
    Cog => "cog",
    Package => "package",
    Text => "text-align-start",
    Model => "box",
}

impl Icon {
    pub fn handle(self) -> svg::Handle {
        svg::Handle::from_memory(self.bytes())
    }

    /// The drawing without its `<svg>` tag, on a 24 × 24 grid, to be part of another picture.
    pub(crate) fn drawing(self) -> &'static str {
        let text = std::str::from_utf8(self.bytes()).unwrap_or_default();
        let start = text.find("<svg").and_then(|tag| {
            let end = text[tag..].find('>')?;
            Some(tag + end + 1)
        });
        let drawing = start.and_then(|start| text.get(start..text.rfind("</svg>")?));
        drawing.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_an_svg() {
        for icon in Icon::ALL {
            let text = std::str::from_utf8(icon.bytes()).unwrap();
            assert!(text.contains("<svg"), "{icon:?}");
            assert!(icon.drawing().starts_with('<'), "{icon:?}");
            let _ = icon.handle();
        }
    }
}
