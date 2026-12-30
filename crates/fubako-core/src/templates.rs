//! The user's templates for new files, from the desktop's `Templates` folder.

use crate::{Location, list};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// The name of the new file.
    pub name: String,
    pub location: Location,
}

/// The files in the `Templates` folder, by name.
pub fn all() -> Vec<Template> {
    let folder = glib::user_special_dir(glib::UserDirectory::Templates);
    // Without a folder for them, some desktops name the home folder.
    folder
        .filter(|folder| *folder != glib::home_dir())
        .map(|folder| within(&Location::local(folder)))
        .unwrap_or_default()
}

fn within(folder: &Location) -> Vec<Template> {
    let mut entries = list::list(folder, &gio::Cancellable::new()).unwrap_or_default();
    entries.retain(|entry| !entry.is_folder() && !entry.hidden);
    crate::sort::Sort::default().apply(&mut entries);
    let template = |entry: crate::Entry| Template {
        name: entry.name,
        location: entry.location,
    };
    entries.into_iter().map(template).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_the_files_of_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["Letter.odt", "a.txt", ".hidden"] {
            std::fs::write(folder.path().join(name), "").unwrap();
        }
        std::fs::create_dir(folder.path().join("more")).unwrap();
        let found = within(&Location::local(folder.path()));
        let names: Vec<_> = found.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "Letter.odt"]);
    }
}
