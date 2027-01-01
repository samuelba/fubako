//! The entries of context menus that can be left out.

use std::collections::BTreeSet;

use fubako_ui::icon::Icon;

use super::{Entry, Item};
use crate::app::keys::Command;
use crate::storage::settings::MenuPart;

impl MenuPart {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Run => "Run",
            Self::RunInTerminal => "Run in Terminal",
            Self::OpenInEditor => "Open in Editor",
            Self::NewTab => "Open in New Tab",
            Self::OtherPane => "Open in Other Pane",
            Self::NewWindow => "Open in New Window",
            Self::OpenWith => "Open With",
            Self::Terminal => "Open in Terminal",
            Self::Root => "Open as Root",
            Self::CopyPath => "Copy Path",
            Self::Across => "Copy and Move to Other Pane",
            Self::SendTo => "Copy to… and Move to…",
            Self::Duplicate => "Duplicate",
            Self::MakeLink => "Make Link",
            Self::Compress => "Compress…",
            Self::Syncthing => "Syncthing",
            Self::Pin => "Pin to Top",
            Self::Favorite => "Add to Favorites",
            Self::Bookmark => "Add Bookmark",
            Self::View => "View",
            Self::SortBy => "Sort by",
        }
    }

    pub const fn icon(self) -> Icon {
        match self {
            Self::Run => Icon::Play,
            Self::OpenInEditor => Icon::Documents,
            Self::NewTab => Icon::Plus,
            Self::OtherPane => Icon::DualPane,
            Self::NewWindow => Icon::External,
            Self::OpenWith => Icon::Package,
            Self::RunInTerminal | Self::Terminal => Icon::Terminal,
            Self::Root => Icon::Shield,
            Self::CopyPath => Icon::Text,
            Self::Across | Self::Duplicate => Icon::Copy,
            Self::SendTo => Icon::Right,
            Self::MakeLink => Icon::Link,
            Self::Compress => Icon::Archive,
            Self::Syncthing => Icon::Sync,
            Self::Pin => Icon::Pin,
            Self::Favorite => Icon::Star,
            Self::Bookmark => Icon::BookmarkAdd,
            Self::View => Icon::Grid,
            Self::SortBy => Icon::Sort,
        }
    }

    /// The part that entries for `command` belong to, if they can be left out.
    pub(super) const fn of(command: Command) -> Option<Self> {
        Some(match command {
            Command::Run => Self::Run,
            Command::RunInTerminal => Self::RunInTerminal,
            Command::OpenInEditor => Self::OpenInEditor,
            Command::OpenInTab => Self::NewTab,
            Command::Terminal => Self::Terminal,
            Command::AsRoot => Self::Root,
            Command::CopyPath => Self::CopyPath,
            Command::CopyAcross | Command::MoveAcross => Self::Across,
            Command::CopyTo | Command::MoveTo => Self::SendTo,
            Command::Duplicate => Self::Duplicate,
            Command::MakeLink => Self::MakeLink,
            Command::Compress => Self::Compress,
            Command::Pin => Self::Pin,
            Command::Favorite => Self::Favorite,
            _ => return None,
        })
    }
}

/// The menu without the entries that are `hidden`, and without lines that part nothing then.
pub fn without(items: Vec<Item>, hidden: &BTreeSet<MenuPart>) -> Vec<Item> {
    let is_hidden = |entry: &Entry| entry.part.is_some_and(|part| hidden.contains(&part));
    let mut kept = Vec::with_capacity(items.len());
    let mut line = false;
    for item in items {
        match item {
            Item::Line => line = !kept.is_empty(),
            Item::Entry(entry) if is_hidden(&entry) => {}
            Item::Entry(_) => {
                if std::mem::take(&mut line) {
                    kept.push(Item::Line);
                }
                kept.push(item);
            }
        }
    }
    kept
}
