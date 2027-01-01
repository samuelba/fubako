//! One file or folder as the views show it.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use crate::Location;
use crate::fold::fold;
use crate::launcher::Launcher;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub location: Location,
    /// The name of the file, which may stand for bytes that are no text.
    pub name: String,
    /// The [title](Self::title) folded for sorting and matching.
    pub folded: String,
    /// A link to a folder is a folder.
    pub kind: Kind,
    /// Its MIME type.
    pub content_type: Arc<str>,
    /// `None` for folders and where it is not known.
    pub size: Option<u64>,
    /// Seconds since 1970.
    pub modified: Option<i64>,
    /// `None` where the disk does not keep it.
    pub created: Option<i64>,
    pub accessed: Option<i64>,
    pub hidden: bool,
    pub link: Option<Link>,
    /// The Unix permission bits.
    pub mode: Option<u32>,
    /// The names of the user and the group it belongs to.
    pub owner: Option<Arc<str>>,
    pub group: Option<Arc<str>>,
    /// What the user may not do with it.
    pub guard: Option<Guard>,
    /// It is to come before the others in its folder.
    pub pinned: bool,
    /// Where it leads when it is only a pointer, as in Recent and Network.
    pub target: Option<Location>,
    /// Where it was before it went to the trash, and when it did.
    pub trashed: Option<Trashed>,
    /// The program it starts, if the user trusts it to.
    pub launcher: Option<Box<Launcher>>,
}

/// How a file is kept from the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// It can be read but not changed, though files can be put beside it. In a folder where
    /// nothing can be changed there is nothing special about that.
    ReadOnly,
    /// It cannot even be read.
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub target: PathBuf,
    pub broken: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    pub from: PathBuf,
    pub at: Option<i64>,
}

impl Entry {
    pub fn is_folder(&self) -> bool {
        self.kind == Kind::Folder
    }

    /// The name to show: that of its program, or else its own.
    pub fn title(&self) -> &str {
        let launcher = self.launcher.as_ref();
        launcher.map_or(&self.name, |launcher| &launcher.name)
    }

    /// The name of the file folded, which launchers are found by too.
    pub fn folded_name(&self) -> Cow<'_, str> {
        match self.launcher {
            Some(_) => fold(&self.name).into(),
            None => self.folded.as_str().into(),
        }
    }

    /// What opening it leads to.
    pub fn destination(&self) -> &Location {
        self.target.as_ref().unwrap_or(&self.location)
    }

    /// The name without the extension, for renaming: `a.tar.gz` gives `a`. Folders and dot files
    /// have none.
    pub fn stem(&self) -> &str {
        if self.is_folder() {
            &self.name
        } else {
            split_extension(&self.name).0
        }
    }

    /// The extension in lower case, without the dot.
    pub fn extension(&self) -> Option<String> {
        if self.is_folder() {
            return None;
        }
        let (stem, extension) = self.name.rsplit_once('.')?;
        (!stem.is_empty() && !extension.is_empty()).then(|| extension.to_lowercase())
    }

    pub fn is_executable(&self) -> bool {
        !self.is_folder() && self.mode.is_some_and(|mode| mode & 0o111 != 0)
    }
}

/// `text` to be shown, without the characters that would hide or turn around parts of it: a name
/// can hold any, and is not to look like another one, or like more than a name.
pub fn plain(text: &str) -> Cow<'_, str> {
    let misleads = |c: char| {
        c.is_control()
            || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if text.contains(misleads) {
        text.replace(misleads, "\u{fffd}").into()
    } else {
        text.into()
    }
}

/// What files of this MIME type are, as `PNG image`.
pub fn describe(content_type: &str) -> String {
    // The MIME database has no words for these.
    let words = match content_type {
        "inode/x-empty" => "Empty file",
        "inode/fifo" => "Pipe",
        "inode/socket" => "Socket",
        "inode/chardevice" | "inode/blockdevice" => "Device",
        "inode/symlink" => "Link",
        _ => return gio::content_type_get_description(content_type).into(),
    };
    words.to_owned()
}

/// `name` split before its extension, keeping both parts of `.tar.gz`; the extension has its dot
/// or is empty.
pub fn split_extension(name: &str) -> (&str, &str) {
    let plausible = |extension: &str| {
        !extension.is_empty()
            && extension.len() <= 12
            && extension
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let Some(dot) = name
        .rfind('.')
        .filter(|dot| *dot > 0 && plausible(&name[dot + 1..]))
    else {
        return (name, "");
    };
    let stem = &name[..dot];
    let inner = stem
        .rfind('.')
        .filter(|inner| *inner > 0 && stem[*inner..].eq_ignore_ascii_case(".tar"));
    name.split_at(inner.unwrap_or(dot))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn names_cannot_pretend_to_be_others() {
        assert_eq!(plain("photo\u{202e}gpj.sh"), "photo\u{fffd}gpj.sh");
        assert_eq!(plain("a\nb\u{2066}\u{7f}"), "a\u{fffd}b\u{fffd}\u{fffd}");
        for name in ["文箱 été.txt", "שלום.txt", "👩\u{200d}💻"] {
            assert!(matches!(plain(name), Cow::Borrowed(same) if same == name));
        }
    }

    pub fn entry(name: &str, kind: Kind) -> Entry {
        Entry {
            location: Location::local("/test").join(name),
            name: name.to_owned(),
            folded: crate::fold::fold(name),
            kind,
            content_type: Arc::from(match kind {
                Kind::Folder => "inode/directory",
                Kind::File => "text/plain",
            }),
            size: None,
            modified: None,
            created: None,
            accessed: None,
            hidden: name.starts_with('.'),
            link: None,
            mode: None,
            owner: None,
            group: None,
            target: None,
            guard: None,
            pinned: false,
            trashed: None,
            launcher: None,
        }
    }

    #[test]
    fn names_split_before_the_extension() {
        for (name, stem) in [
            ("a.txt", "a"),
            ("a.tar.gz", "a"),
            ("a.b.txt", "a.b"),
            (".bashrc", ".bashrc"),
            (".config.toml", ".config"),
            ("Dr. Who", "Dr. Who"),
            ("a.", "a."),
            ("no extension", "no extension"),
        ] {
            assert_eq!(split_extension(name).0, stem, "{name}");
            let (stem, extension) = split_extension(name);
            assert_eq!(format!("{stem}{extension}"), name);
        }
    }

    #[test]
    fn folders_have_no_extension() {
        assert_eq!(entry("v1.2", Kind::Folder).stem(), "v1.2");
        assert_eq!(entry("v1.2", Kind::Folder).extension(), None);
        assert_eq!(
            entry("A.TXT", Kind::File).extension().as_deref(),
            Some("txt")
        );
        assert_eq!(entry(".bashrc", Kind::File).extension().as_deref(), None);
    }

    #[test]
    fn types_have_words_for_them() {
        assert!(!describe("image/png").is_empty());
        assert_eq!(describe("inode/x-empty"), "Empty file");
    }

    #[test]
    fn pointers_lead_elsewhere() {
        let mut recent = entry("a", Kind::File);
        assert_eq!(recent.destination(), &recent.location);
        recent.target = Some(Location::local("/real/a"));
        assert_eq!(recent.destination(), &Location::local("/real/a"));
    }
}
