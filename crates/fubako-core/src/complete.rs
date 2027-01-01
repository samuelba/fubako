//! What is typed into the path bar: where it leads, and what it could go on to be.

use std::path::{Path, PathBuf};

use crate::fold::fold;
use crate::{Entry, Location};

/// Typed text, split after its last `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    /// The folder the last name is in.
    pub folder: Location,
    /// The text before the last name, as typed.
    pub before: String,
    /// The start of a name in `folder`, perhaps empty.
    pub partial: String,
}

impl Typed {
    /// Reads `text`, relative to `current` unless it starts at a root, home or a scheme. `None`
    /// while it leads nowhere yet, as `smb:/` does.
    pub fn read(text: &str, current: &Location) -> Option<Self> {
        let split = text.rfind('/').map_or(0, |slash| slash + 1);
        let (before, partial) = text.split_at(split);
        if before.is_empty() && partial == "~" {
            return None;
        }
        Some(Self {
            folder: resolve(before, current)?,
            before: before.to_owned(),
            partial: partial.to_owned(),
        })
    }

    /// Those of `entries` the text may become, folders first, and files only with `files`. Hidden
    /// ones show only once their dot is typed.
    pub fn candidates<'a>(&self, entries: &'a [Entry], files: bool) -> Vec<&'a Entry> {
        let partial = fold(&self.partial);
        let mut found: Vec<&Entry> = entries
            .iter()
            .filter(|entry| entry.folded_name().starts_with(&partial))
            .filter(|entry| files || entry.is_folder())
            .filter(|entry| !entry.hidden || self.partial.starts_with('.'))
            .collect();
        let sort = crate::sort::Sort::default();
        found.sort_by(|a, b| {
            let exact = |entry: &Entry| !entry.name.starts_with(&self.partial);
            exact(a).cmp(&exact(b)).then(sort.compare(a, b))
        });
        found
    }

    /// The whole text once it names `entry`.
    pub fn completed(&self, entry: &Entry) -> String {
        let slash = if entry.is_folder() { "/" } else { "" };
        format!("{}{}{slash}", self.before, entry.name)
    }
}

/// The location `text` names, with `~` and `$NAME` filled in.
pub fn resolve(text: &str, current: &Location) -> Option<Location> {
    let home = glib::home_dir();
    resolve_with(text, current, &home, |name| std::env::var(name).ok())
}

fn resolve_with(
    text: &str,
    current: &Location,
    home: &Path,
    variable: impl Fn(&str) -> Option<String>,
) -> Option<Location> {
    if let Some((scheme, rest)) = text.split_once("://") {
        // Spaces may be typed as they are; escapes already there stay.
        let escaped = rest.replace(' ', "%20");
        return Location::from_uri(&format!("{scheme}://{escaped}"));
    }
    if text.split_once(':').is_some_and(|(scheme, rest)| {
        matches!(
            scheme,
            "smb" | "sftp" | "ftp" | "dav" | "davs" | "nfs" | "trash" | "admin"
        ) && rest.chars().all(|c| c == '/')
    }) {
        return None;
    }
    let filled = fill_in(text, variable);
    if filled == "~" || filled.starts_with("~/") {
        return Some(Location::local(
            home.join(filled[1..].trim_start_matches('/')),
        ));
    }
    if filled.starts_with('/') {
        return Some(Location::local(PathBuf::from(filled)));
    }
    if filled.is_empty() {
        return Some(current.clone());
    }
    match current {
        Location::Local(folder) => Some(Location::local(folder.join(filled))),
        Location::Remote(_) => filled
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .try_fold(current.clone(), |at, part| match part {
                ".." => at.parent(),
                _ => Some(at.join(part)),
            }),
    }
}

/// `$NAME` and `${NAME}` at the start of each part, where the variable is set.
fn fill_in(text: &str, variable: impl Fn(&str) -> Option<String>) -> String {
    text.split('/')
        .map(|part| {
            let Some(rest) = part.strip_prefix('$') else {
                return part.to_owned();
            };
            let (name, after) =
                if let Some(split) = rest.strip_prefix('{').and_then(|rest| rest.split_once('}')) {
                    split
                } else {
                    let end = rest
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .unwrap_or(rest.len());
                    rest.split_at(end)
                };
            match variable(name) {
                Some(value) => value.trim_end_matches('/').to_owned() + after,
                None => part.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::entry::tests::entry;

    fn resolved(text: &str) -> Option<Location> {
        resolve_with(
            text,
            &Location::local("/now"),
            Path::new("/home/me"),
            |name| (name == "WORK").then(|| "/srv/work/".to_owned()),
        )
    }

    #[test]
    fn typed_paths_lead_where_a_shell_would_go() {
        for (text, path) in [
            ("/etc", "/etc"),
            ("~", "/home/me"),
            ("~/a b", "/home/me/a b"),
            ("$WORK/x", "/srv/work/x"),
            ("${WORK}/x", "/srv/work/x"),
            ("$WORKX/x", "/now/$WORKX/x"),
            ("sub/../other", "/now/other"),
            ("", "/now"),
            ("~other", "/now/~other"),
        ] {
            assert_eq!(resolved(text), Some(Location::local(path)), "{text}");
        }
    }

    #[test]
    fn servers_are_reached_by_their_address() {
        assert_eq!(
            resolved("smb://nas/a b"),
            Location::from_uri("smb://nas/a%20b")
        );
        assert_eq!(resolved("smb:"), None);
        assert_eq!(resolved("smb:/"), None);
        assert_eq!(resolved("smb://nas"), Location::from_uri("smb://nas/"));
        let nas = Location::from_uri("smb://nas/photos").unwrap();
        assert_eq!(
            resolve("2026/../2025", &nas),
            Location::from_uri("smb://nas/photos/2025")
        );
    }

    #[test]
    fn text_is_split_after_the_last_slash() {
        let now = Location::local("/now");
        let typed = Typed::read("/usr/li", &now).unwrap();
        assert_eq!(typed.folder, Location::local("/usr"));
        assert_eq!(
            (typed.before.as_str(), typed.partial.as_str()),
            ("/usr/", "li")
        );
        assert_eq!(Typed::read("su", &now).unwrap().folder, now);
        assert_eq!(Typed::read("~", &now), None);
    }

    #[test]
    fn candidates_start_with_what_is_typed() {
        let entries = [
            entry("lib.txt", Kind::File),
            entry("Library", Kind::Folder),
            entry("lib", Kind::Folder),
            entry(".libs", Kind::Folder),
            entry("bin", Kind::Folder),
        ];
        let read = |text| Typed::read(text, &Location::local("/")).unwrap();
        let typed = read("/x/li");
        let names = |files| -> Vec<_> {
            let found = typed.candidates(&entries, files);
            found.iter().map(|e| typed.completed(e)).collect()
        };
        assert_eq!(names(true), ["/x/lib/", "/x/lib.txt", "/x/Library/"]);
        assert_eq!(names(false), ["/x/lib/", "/x/Library/"]);
        assert_eq!(read("/x/.l").candidates(&entries, true).len(), 1);
        assert_eq!(read("/x/").candidates(&entries, true).len(), 4);
        assert_eq!(read("/x/").candidates(&entries, false).len(), 3);
        assert_eq!(read("/x/Li").candidates(&entries, true)[0].name, "Library");
    }

    #[test]
    fn launchers_are_completed_by_the_name_of_their_file() {
        let launcher = crate::launcher::Launcher {
            name: "Paint".to_owned(),
            icon: None,
        };
        let entries = [Entry {
            folded: fold(&launcher.name),
            launcher: Some(Box::new(launcher)),
            ..entry("org.Draw.desktop", Kind::File)
        }];
        let read = |text| Typed::read(text, &Location::local("/")).unwrap();
        assert_eq!(read("/x/org").candidates(&entries, true).len(), 1);
        assert!(read("/x/pa").candidates(&entries, true).is_empty());
    }
}
