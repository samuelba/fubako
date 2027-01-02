//! Launchers: desktop files that start a program, and whether the user trusts them.

use std::io::Read as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use crate::apps::Icon;
use crate::details::{self, Identity};
use crate::{Error, Location, Result, list};

/// The MIME type of desktop files.
pub const TYPE: &str = "application/x-desktop";
const GROUP: &str = "Desktop Entry";
/// None is longer, even with its words in all languages.
const MOST_BYTES: u64 = 1024 * 1024;
/// Longer chains of links than this are a mistake.
const MOST_LINKS: usize = 10;
/// A longer name could push the words of a dialog out of sight.
const MOST_LETTERS: usize = 100;

/// What a launcher says of its program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    /// In the user's language.
    pub name: String,
    pub icon: Option<Icon>,
}

/// What opening a desktop file leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    Trusted,
    /// The launcher is this file, which may be at the end of a link.
    Untrusted(Launcher, PathBuf, Identity),
    /// It starts no program.
    Other,
}

/// The launcher at `path`, if it is one that is trusted.
pub(crate) fn trusted(path: &Path) -> Option<Launcher> {
    is_trusted(path).then(|| read(path)).flatten()
}

/// Looks at the desktop file at `path` before it is opened.
pub fn look(path: &Path) -> Result<Look> {
    // From here on it is this file, wherever a link may lead later.
    let file = path.canonicalize()?;
    let identity = details::details(&Location::local(&file))?.identity;
    let Some(launcher) = read(&file) else {
        return Ok(Look::Other);
    };
    if is_trusted(path) {
        return Ok(Look::Trusted);
    }
    Ok(Look::Untrusted(launcher, file, identity))
}

/// Trusts the launcher at `file` from now on, if it is still the one of this `identity`.
pub fn trust(file: &Path, identity: Identity) -> Result<()> {
    if !keeps_modes(file) {
        let words = "The disk it is on cannot keep that it is trusted";
        return Err(Error::Other(words.to_owned()));
    }
    details::change_mode(&Location::local(file), identity, 0o100, 0o100)
}

/// Whether the launcher or `AppImage` at `path` is marked as a program, or was installed for all
/// users.
pub fn is_trusted(path: &Path) -> bool {
    let runs = std::fs::metadata(path).is_ok_and(|it| it.is_file() && it.mode() & 0o111 != 0);
    (runs && keeps_modes(path)) || is_installed(path)
}

fn read(path: &Path) -> Option<Launcher> {
    let file = list::open_file(path).ok()?;
    if file.metadata().ok()?.len() > MOST_BYTES {
        return None;
    }
    let mut text = String::new();
    file.take(MOST_BYTES).read_to_string(&mut text).ok()?;
    let keys = glib::KeyFile::new();
    keys.load_from_data(&text, glib::KeyFileFlags::NONE).ok()?;
    if keys.string(GROUP, "Type").ok()? != "Application" {
        return None;
    }
    let name = keys.locale_string(GROUP, "Name", None).ok()?;
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().take(MOST_LETTERS).collect();
    let icon = keys.locale_string(GROUP, "Icon", None).ok();
    let icon = icon.and_then(|icon| gio::Icon::for_string(&icon).ok());
    (!name.is_empty()).then(|| Launcher {
        name,
        icon: icon.as_ref().and_then(Icon::of),
    })
}

/// Some disks and servers keep no modes, and say that every file is a program.
fn keeps_modes(path: &Path) -> bool {
    const FAT: u32 = 0x4d44;
    const EXFAT: u32 = 0x2011_bab0;
    const NTFS: u32 = 0x5346_544e;
    const NTFS3: u32 = 0x7366_746e;
    const FUSE: u32 = 0x6573_5546;
    const CIFS: u32 = 0xff53_4d42;
    const SMB2: u32 = 0xfe53_4d42;
    const ISO: u32 = 0x9660;
    const HFS: u32 = 0x4244;
    const VIRTUALBOX: u32 = 0x786f_4256;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // the numbers have 32 bits
    let kind = rustix::fs::statfs(path).map(|disk| disk.f_type as u32);
    let keeps = |kind| {
        !matches!(
            kind,
            FAT | EXFAT | NTFS | NTFS3 | FUSE | CIFS | SMB2 | ISO | HFS | VIRTUALBOX
        )
    };
    kind.is_ok_and(keeps)
}

/// Whether `path`, or a file it is a link to, is among the system's launchers.
fn is_installed(path: &Path) -> bool {
    let places: Vec<PathBuf> = glib::system_data_dirs()
        .iter()
        .filter_map(|folder| folder.join("applications").canonicalize().ok())
        .collect();
    is_in(path, &places)
}

fn is_in(path: &Path, places: &[PathBuf]) -> bool {
    let mut path = path.to_owned();
    // Those of Flatpak are links out of that folder, so each step counts.
    for _ in 0..MOST_LINKS {
        let Some(folder) = path.parent().and_then(|it| it.canonicalize().ok()) else {
            return false;
        };
        if places.iter().any(|place| folder.starts_with(place)) {
            return true;
        }
        let Ok(target) = std::fs::read_link(&path) else {
            return false;
        };
        path = folder.join(target);
    }
    false
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    pub const TEXT: &str = "[Desktop Entry]\nType=Application\nName=Paint\nExec=true\nIcon=paint\n";

    pub fn write(path: &Path, text: &str, mode: u32) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    fn read_text(text: &str) -> Option<Launcher> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.desktop");
        write(&path, text, 0o600);
        read(&path)
    }

    #[test]
    fn a_launcher_tells_its_name_and_icon() {
        let launcher = read_text(&format!("#!/usr/bin/env xdg-open\n{TEXT}")).unwrap();
        assert_eq!(launcher.name, "Paint");
        let Some(Icon::Named(names)) = launcher.icon else {
            panic!("{:?}", launcher.icon);
        };
        assert_eq!(names[0], "paint");
        let launcher = read_text(&TEXT.replace("=paint", "=/opt/a b.png")).unwrap();
        assert_eq!(launcher.icon, Some(Icon::At("/opt/a b.png".into())));
        let launcher = read_text(&TEXT.replace("Icon=paint\n", "")).unwrap();
        assert_eq!(launcher.icon, None);
    }

    #[test]
    fn a_name_cannot_fill_a_dialog() {
        let named = |name: &str| read_text(&TEXT.replace("=Paint", name)).unwrap().name;
        assert_eq!(named("=My  \\n\\t  Paint "), "My Paint");
        assert_eq!(named(&format!("={}", "é".repeat(5000))), "é".repeat(100));
    }

    #[test]
    fn what_starts_no_program_is_no_launcher() {
        let long = format!("{TEXT}#{}", "x".repeat(1024 * 1024));
        for text in [
            "",
            "notes",
            "[Desktop Entry]\nName=Paint\n",
            &TEXT.replace("Application", "Link"),
            &TEXT.replace("Name=Paint\n", ""),
            &TEXT.replace("Name=Paint", "Name= "),
            &long,
        ] {
            assert_eq!(read_text(text), None, "{:?}", text.get(..60));
        }
        assert_eq!(read(Path::new("/nonexistent/a.desktop")), None);
    }

    #[test]
    fn a_launcher_is_trusted_once_it_is_marked() {
        let folder = tempfile::tempdir().unwrap();
        let (path, link) = (folder.path().join("a.desktop"), folder.path().join("link"));
        write(&path, TEXT, 0o640);
        symlink("a.desktop", &link).unwrap();
        assert_eq!(trusted(&path), None);
        let Look::Untrusted(launcher, file, identity) = look(&link).unwrap() else {
            panic!("it is not marked yet");
        };
        assert_eq!(launcher.name, "Paint");
        assert_eq!(file, path.canonicalize().unwrap());
        trust(&file, identity).unwrap();
        let mode = fs::metadata(&path).unwrap().mode();
        assert_eq!(mode & 0o7777, 0o740);
        for path in [&path, &link] {
            assert_eq!(look(path), Ok(Look::Trusted));
            assert!(trusted(path).is_some());
        }
        write(&path, "notes", 0o755);
        assert_eq!(look(&path), Ok(Look::Other));
        assert_eq!(trusted(&path), None);
    }

    #[test]
    fn only_the_launcher_that_was_looked_at_gets_trusted() {
        let folder = tempfile::tempdir().unwrap();
        let (path, other) = (folder.path().join("a.desktop"), folder.path().join("b"));
        write(&path, TEXT, 0o600);
        write(&other, TEXT, 0o600);
        let Ok(Look::Untrusted(_, file, identity)) = look(&path) else {
            panic!("it is not marked yet");
        };
        fs::rename(&other, &path).unwrap();
        assert_eq!(trust(&file, identity), Err(details::replaced()));
        assert!(!is_trusted(&path));
    }

    #[test]
    fn installed_launchers_need_no_mark() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let places = [root.join("share/applications")];
        fs::create_dir_all(places[0].join("more")).unwrap();
        fs::create_dir(root.join("app")).unwrap();
        write(&root.join("app/a.desktop"), TEXT, 0o644);
        write(&places[0].join("more/b.desktop"), TEXT, 0o644);
        symlink("../../app/a.desktop", places[0].join("a.desktop")).unwrap();
        symlink("share/applications/a.desktop", root.join("to-a")).unwrap();
        symlink("round", root.join("round")).unwrap();
        for (path, installed) in [
            ("share/applications/a.desktop", true),
            ("share/applications/more/b.desktop", true),
            ("to-a", true),
            ("app/a.desktop", false),
            ("round", false),
            ("gone/a.desktop", false),
        ] {
            assert_eq!(is_in(&root.join(path), &places), installed, "{path}");
        }
    }
}
