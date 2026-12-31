//! The folders every account has.

use gio::prelude::*;
use glib::UserDirectory;

use crate::Location;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Home,
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    Favorites,
    Recent,
    Trash,
    Computer,
}

impl Place {
    /// The user's own folders, as the sidebar lists them.
    pub const FOLDERS: [Self; 7] = [
        Self::Home,
        Self::Desktop,
        Self::Documents,
        Self::Downloads,
        Self::Music,
        Self::Pictures,
        Self::Videos,
    ];

    /// Where it is; `None` when the account has no such folder.
    pub fn location(self) -> Option<Location> {
        let special = |directory| {
            // An account without the folder has it set to its home.
            glib::user_special_dir(directory)
                .filter(|path| *path != glib::home_dir())
                .map(Location::local)
        };
        match self {
            Self::Home => Some(Location::local(glib::home_dir())),
            Self::Desktop => special(UserDirectory::Desktop),
            Self::Documents => special(UserDirectory::Documents),
            Self::Downloads => special(UserDirectory::Downloads),
            Self::Music => special(UserDirectory::Music),
            Self::Pictures => special(UserDirectory::Pictures),
            Self::Videos => special(UserDirectory::Videos),
            Self::Favorites => Location::from_uri("favorites:///"),
            Self::Recent => Location::from_uri("recent:///"),
            Self::Trash => Location::from_uri("trash:///"),
            Self::Computer => Some(Location::local("/")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Desktop => "Desktop",
            Self::Documents => "Documents",
            Self::Downloads => "Downloads",
            Self::Music => "Music",
            Self::Pictures => "Pictures",
            Self::Videos => "Videos",
            Self::Favorites => "Favorites",
            Self::Recent => "Recent",
            Self::Trash => "Trash",
            Self::Computer => "File System",
        }
    }

    /// The place `location` is.
    pub fn of(location: &Location) -> Option<Self> {
        Self::FOLDERS
            .into_iter()
            .chain([Self::Favorites, Self::Recent, Self::Trash, Self::Computer])
            .find(|place| place.location().as_ref() == Some(location))
    }
}

const IN_TRASH: &str = "trash::item-count";

/// Whether nothing is in the trash; `None` where nobody can tell. Blocks.
pub fn is_trash_empty() -> Option<bool> {
    let trash = Place::Trash.location()?.file();
    let none = gio::FileQueryInfoFlags::NONE;
    let info = trash
        .query_info(IN_TRASH, none, gio::Cancellable::NONE)
        .ok()?;
    info.has_attribute(IN_TRASH)
        .then(|| info.attribute_uint32(IN_TRASH) == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_found_by_where_they_are() {
        for place in [Place::Home, Place::Favorites, Place::Trash, Place::Computer] {
            assert_eq!(Place::of(&place.location().unwrap()), Some(place));
            assert!(!place.name().is_empty());
        }
        assert_eq!(Place::of(&Location::local("/nonexistent")), None);
    }
}
