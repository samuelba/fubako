//! The names of the users and groups that files belong to.

use std::collections::HashMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use gio::prelude::*;

pub(crate) const USER: &str = "owner::user";
pub(crate) const GROUP: &str = "owner::group";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Who {
    User(u32),
    Group(u32),
}

/// Looking a name up can take a request to a server, so each is asked for once.
static NAMES: LazyLock<Mutex<HashMap<Who, Arc<str>>>> = LazyLock::new(Mutex::default);

/// The user and the group of the file at `path`, which has this `metadata`. One without a name
/// is told by its number.
pub(crate) fn of(path: &Path, metadata: &Metadata) -> (Arc<str>, Arc<str>) {
    (
        name(path, metadata, Who::User(metadata.uid())),
        name(path, metadata, Who::Group(metadata.gid())),
    )
}

fn name(path: &Path, metadata: &Metadata, who: Who) -> Arc<str> {
    let names = || NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names().get(&who) {
        return Arc::clone(known);
    }
    let (number, attribute, number_attribute) = match who {
        Who::User(number) => (number, USER, "unix::uid"),
        Who::Group(number) => (number, GROUP, "unix::gid"),
    };
    let flags = if metadata.is_symlink() {
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS
    } else {
        gio::FileQueryInfoFlags::NONE
    };
    let info = gio::File::for_path(path).query_info(
        &format!("{attribute},{number_attribute}"),
        flags,
        gio::Cancellable::NONE,
    );
    // Another file may have taken its place meanwhile.
    let info = info
        .ok()
        .filter(|info| info.attribute_uint32(number_attribute) == number);
    let Some(info) = info else {
        return number.to_string().into();
    };
    let name: Arc<str> = info.attribute_string(attribute).map_or_else(
        || number.to_string().into(),
        |name| Arc::from(name.as_str()),
    );
    names().insert(who, Arc::clone(&name));
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_belong_to_who_made_them() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        std::fs::write(&path, "x").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let details = crate::details::details(&crate::Location::local(&path)).unwrap();
        let (user, group) = of(&path, &metadata);
        let number = |number: u32| number.to_string();
        assert_eq!(*user, *details.owner.unwrap_or(number(metadata.uid())));
        assert_eq!(*group, *details.group.unwrap_or(number(metadata.gid())));
        let gone = folder.path().join("gone");
        assert_eq!(of(&gone, &metadata), (user, group), "they are known by now");
    }
}
