//! Making Fubako the program that folders open in, and giving that back to the one before.
//!
//! Two things decide it: `mimeapps.list`, for folders that are opened, and a D-Bus service, for
//! programs that show a file in its folder. Both are the user's own files, so nothing here needs
//! more rights than the user has.

mod dialogs;

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fubako_core::replace;
use serde::{Deserialize, Serialize};

pub use dialogs::restart_portal;

use super::launch;
use crate::APP_ID;
use crate::storage::{paths, store};

const FOLDERS: &str = "inode/directory";
const DEFAULTS: &str = "[Default Applications]";
const MIMEAPPS: &str = "mimeapps.list";
const SERVICE: &str = "org.freedesktop.FileManager1.service";
/// Tells the files Fubako wrote from those of others.
const MARK: &str = "# Written by Fubako.";
const COSMIC_FILES: &str = "cosmic-files";

/// Where all this is kept.
#[derive(Debug, Clone)]
pub struct Folders {
    /// `~/.config`.
    config: PathBuf,
    /// `~/.local/share`.
    data: PathBuf,
    /// `~/.local/bin`.
    bin: PathBuf,
    /// Remembers what was there before.
    before: PathBuf,
    /// The folders with the installed programs' desktop entries.
    entries: Vec<PathBuf>,
    /// The folders in which the system may keep what portals it prefers.
    portals: Vec<PathBuf>,
    /// The names of the desktop, as `gnome`.
    desktops: Vec<String>,
    program: PathBuf,
}

/// What was in the places Fubako took.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Before {
    handler: Option<String>,
    service: Option<String>,
}

type Result<T> = std::result::Result<T, String>;

impl Folders {
    /// `None` in tests, which must not change what the user's folders open in.
    pub fn here() -> Option<Self> {
        let before = paths::state("default.ron")?;
        let folders = directories::BaseDirs::new()?;
        let data = glib::user_data_dir();
        let mut entries = vec![data.join("applications")];
        entries.extend(
            glib::system_data_dirs()
                .iter()
                .map(|it| it.join("applications")),
        );
        let mut portals = glib::system_config_dirs();
        portals.extend(["/etc".into(), data.clone()]);
        portals.extend(glib::system_data_dirs());
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Some(Self {
            config: glib::user_config_dir(),
            data,
            bin: folders.executable_dir()?.to_owned(),
            before,
            entries,
            portals,
            desktops: desktops.split(':').map(str::to_lowercase).collect(),
            program: launch::exe().ok()?,
        })
    }

    /// Whether folders open in Fubako.
    pub fn is_set(&self) -> bool {
        self.handler()
            .is_some_and(|(_, value)| first(&value) == Some(&*entry()))
    }

    /// Without its desktop entry nothing can open Fubako.
    pub fn is_installed(&self) -> bool {
        self.entries.iter().any(|it| it.join(entry()).is_file())
    }

    pub fn set(&self) -> Result<()> {
        if !self.is_installed() {
            return Err("Fubako is not installed. Run its installer first".to_owned());
        }
        let list = self.config.join(MIMEAPPS);
        let service = self.service();
        // Nothing is changed when it would not count.
        self.only_ours_in_desktop_files()?;
        if service.is_symlink() {
            return Err(format!("{} is a link to another file", service.display()));
        }
        let (text, old) = (read(&list)?, read(&service)?);
        let handler = value(&text, DEFAULTS, FOLDERS).map(str::to_owned);
        let mut before: Before = store::read(&self.before).unwrap_or_default();
        if handler.as_deref().and_then(first) != Some(&*entry()) {
            before.handler = handler;
        }
        if !is_ours(&old) {
            before.service = (!old.is_empty()).then_some(old);
        }
        // First, so that there is always a way back.
        store::save(&self.before, &before)?;
        let ours = self.service_file()?;
        let done = write(&list, &with(&text, DEFAULTS, FOLDERS, Some(&entry())))
            .and_then(|()| write(&service, &ours));
        done.map_err(|error| match self.put_back(&before) {
            Ok(()) => error,
            Err(more) => format!("{error}, and {more}"),
        })
    }

    /// Puts back what was there before. What was changed since by others stays.
    pub fn unset(&self) -> Result<()> {
        let before: Before = store::read(&self.before).unwrap_or_default();
        self.put_back(&before)?;
        self.leave_cosmic()?;
        self.leave_dialogs()?;
        remove(&self.before)?;
        match self.handler() {
            Some((file, value)) if first(&value) == Some(&*entry()) => Err(still(&file, &value)),
            _ => Ok(()),
        }
    }

    fn put_back(&self, before: &Before) -> Result<()> {
        let list = self.config.join(MIMEAPPS);
        let text = read(&list)?;
        if value(&text, DEFAULTS, FOLDERS).and_then(first) == Some(&*entry()) {
            write(
                &list,
                &with(&text, DEFAULTS, FOLDERS, before.handler.as_deref()),
            )?;
        }
        let service = self.service();
        if is_ours(&read(&service)?) {
            match &before.service {
                Some(old) => write(&service, old)?,
                None => remove(&service)?,
            }
        }
        Ok(())
    }

    fn only_ours_in_desktop_files(&self) -> Result<()> {
        match self.handler() {
            Some((file, value))
                if file != self.config.join(MIMEAPPS) && first(&value) != Some(&*entry()) =>
            {
                Err(still(&file, &value))
            }
            _ => Ok(()),
        }
    }

    fn service(&self) -> PathBuf {
        self.data.join("dbus-1/services").join(SERVICE)
    }

    fn service_file(&self) -> Result<String> {
        let program = quoted(&self.program)?;
        Ok(format!(
            "{MARK}\n[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec={program} --service\n"
        ))
    }

    /// The file that says what folders open in, and what that is. The desktop may have a file of
    /// its own, which comes first.
    fn handler(&self) -> Option<(PathBuf, String)> {
        let own = self
            .desktops
            .iter()
            .filter(|name| !name.is_empty())
            .map(|name| format!("{name}-{MIMEAPPS}"));
        own.chain([MIMEAPPS.to_owned()]).find_map(|name| {
            let file = self.config.join(name);
            let value = value(&read(&file).ok()?, DEFAULTS, FOLDERS)?.to_owned();
            Some((file, value))
        })
    }

    /// COSMIC shows files in their folder with COSMIC Files, by the name of its program, whatever
    /// folders open in.
    pub fn is_cosmic(&self) -> bool {
        self.desktops.iter().any(|name| name == "cosmic")
    }

    fn cosmic(&self) -> PathBuf {
        self.bin.join(COSMIC_FILES)
    }

    /// Whether Fubako stands in for COSMIC Files.
    pub fn is_for_cosmic(&self) -> bool {
        read(&self.cosmic()).is_ok_and(|text| is_ours(&text))
    }

    /// Puts a script with the name of COSMIC Files where it is found first. Never in place of
    /// something else.
    pub fn stand_in_for_cosmic(&self) -> Result<()> {
        if self.is_for_cosmic() {
            return Ok(());
        }
        let program = quoted(&self.program)?;
        let script = format!(
            "#!/bin/sh\n{MARK} COSMIC starts this to show files in their folder.\n\
             # Fubako's settings take it away again.\n\
             [ ! -x {program} ] || exec {program} -- \"$@\"\n\
             exec /usr/bin/{COSMIC_FILES} \"$@\"\n"
        );
        let path = self.cosmic();
        let failed = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => {
                format!("{} is there already, and not Fubako's", path.display())
            }
            _ => format!("cannot write {}: {error}", path.display()),
        };
        std::fs::create_dir_all(&self.bin).map_err(failed)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&path)
            .and_then(|mut file| {
                // Half a script would hide the real COSMIC Files.
                file.write_all(script.as_bytes()).inspect_err(|_| {
                    let _ = std::fs::remove_file(&path);
                })
            })
            .map_err(failed)
    }

    pub fn leave_cosmic(&self) -> Result<()> {
        if self.is_for_cosmic() {
            remove(&self.cosmic())?;
        }
        Ok(())
    }
}

/// Lets the bus see the service that was written or taken away. One that watches its folders
/// has seen it already.
pub async fn tell_bus() {
    const PATIENCE: Duration = Duration::from_secs(5);
    let told = async {
        let bus = zbus::Connection::session().await?;
        let name = "org.freedesktop.DBus";
        bus.call_method(
            Some(name),
            "/org/freedesktop/DBus",
            Some(name),
            "ReloadConfig",
            &(),
        )
        .await
    };
    match tokio::time::timeout(PATIENCE, told).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!(%error, "the bus did not read its services again"),
        Err(_) => tracing::warn!("the bus does not answer"),
    }
}

fn still(file: &Path, value: &str) -> String {
    format!("{} still says that folders open in {value}", file.display())
}

fn entry() -> String {
    format!("{APP_ID}.desktop")
}

/// The program a list begins with.
fn first(list: &str) -> Option<&str> {
    list.split(';').map(str::trim).find(|it| !it.is_empty())
}

fn is_ours(text: &str) -> bool {
    text.lines().take(2).any(|line| line.starts_with(MARK))
}

/// For a shell, and for D-Bus, which reads quotes the same way.
fn quoted(program: &Path) -> Result<String> {
    let text = program.to_str().filter(|it| !it.contains(['\n', '\r']));
    let text = text.ok_or_else(|| format!("{} has an odd name", program.display()))?;
    Ok(glib::shell_quote(text).to_string_lossy().into_owned())
}

fn read(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

fn write(path: &Path, text: &str) -> Result<()> {
    replace::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {error}", path.display()))
        }
        _ => Ok(()),
    }
}

/// The key and value of a line such as `inode/directory=nemo.desktop`.
fn pair(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

/// The value of `wanted` in a `section` of the text of a file such as `mimeapps.list`.
fn value<'a>(text: &'a str, section: &str, wanted: &str) -> Option<&'a str> {
    text.lines()
        .map(str::trim)
        .skip_while(|line| *line != section)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(pair)
        .find_map(|(key, value)| (key == wanted).then_some(value))
}

/// The same text with `value` for `wanted` in the `section`, or none. All other lines stay.
fn with(text: &str, section: &str, wanted: &str, value: Option<&str>) -> String {
    let line = value.map(|value| format!("{wanted}={value}"));
    let mut lines = Vec::new();
    let (mut inside, mut done) = (false, false);
    for old in text.lines() {
        let trimmed = old.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == section;
        }
        let same = inside && pair(trimmed).is_some_and(|(key, _)| key == wanted);
        if !same {
            lines.push(old);
        } else if !done {
            lines.extend(line.as_deref());
            done = true;
        }
    }
    if let Some(line) = line.as_deref().filter(|_| !done) {
        if let Some(at) = lines.iter().position(|it| it.trim() == section) {
            lines.insert(at + 1, line);
        } else {
            lines.extend([section, line]);
        }
    }
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "[Default Applications]\ntext/plain=gedit.desktop\n\
                        inode/directory=nemo.desktop;\n\n[Added Associations]\n\
                        inode/directory=nemo.desktop;code.desktop;\n";

    pub fn home(folder: &Path, desktop: &str) -> Folders {
        let entries = folder.join("share/applications");
        std::fs::create_dir_all(&entries).unwrap();
        std::fs::write(entries.join(entry()), "").unwrap();
        Folders {
            config: folder.join("config"),
            data: folder.join("share"),
            bin: folder.join("bin"),
            before: folder.join("state/default.ron"),
            entries: vec![entries],
            portals: vec![folder.join("system")],
            desktops: vec![desktop.to_owned()],
            program: "/home/me/my apps/fubako".into(),
        }
    }

    fn list(home: &Folders) -> String {
        read(&home.config.join(MIMEAPPS)).unwrap()
    }

    #[test]
    fn tests_never_change_the_real_one() {
        assert!(Folders::here().is_none());
    }

    #[test]
    fn the_program_from_before_comes_back() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path(), "gnome");
        write(&home.config.join(MIMEAPPS), LIST).unwrap();
        write(&home.service(), "[D-BUS Service]\nExec=other\n").unwrap();
        // Twice, as the second time must not remember Fubako as the one before.
        for _ in 0..2 {
            home.set().unwrap();
            assert!(home.is_set());
        }
        let set = LIST.replacen("nemo.desktop;", "dev.samuelba.Fubako.desktop", 1);
        assert_eq!(list(&home), set);
        let service = read(&home.service()).unwrap();
        assert!(service.contains("\nExec='/home/me/my apps/fubako' --service\n"));

        home.unset().unwrap();
        assert_eq!(list(&home), LIST);
        let service = read(&home.service()).unwrap();
        assert_eq!(service, "[D-BUS Service]\nExec=other\n");
        assert!(!home.is_set() && !home.before.exists());
    }

    #[test]
    fn where_nothing_was_nothing_is_left() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path(), "gnome");
        home.set().unwrap();
        assert!(home.is_set());
        home.unset().unwrap();
        assert_eq!(list(&home), "[Default Applications]\n");
        assert!(!home.service().exists());
        home.unset().unwrap();
    }

    #[test]
    fn a_later_choice_of_the_user_stays() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path(), "gnome");
        write(&home.config.join(MIMEAPPS), LIST).unwrap();
        home.set().unwrap();
        let later = LIST.replacen("nemo.desktop;", "thunar.desktop", 1);
        write(&home.config.join(MIMEAPPS), &later).unwrap();
        write(&home.service(), "[D-BUS Service]\nExec=thunar\n").unwrap();
        assert!(!home.is_set());
        home.unset().unwrap();
        assert_eq!(list(&home), later);
        assert!(read(&home.service()).unwrap().contains("Exec=thunar"));
    }

    #[test]
    fn a_file_of_the_desktop_comes_first_and_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path(), "kde");
        write(&home.config.join("kde-mimeapps.list"), LIST).unwrap();
        let told = home.set().unwrap_err();
        assert!(told.contains("kde-mimeapps.list still says"), "{told}");
        assert!(!home.is_set() && !home.service().exists());
        assert_eq!(list(&home), "", "nothing is changed");

        let ours = with(LIST, DEFAULTS, FOLDERS, Some(&entry()));
        write(&home.config.join("kde-mimeapps.list"), &ours).unwrap();
        home.set().unwrap();
        let told = home.unset().unwrap_err();
        assert!(told.contains("kde-mimeapps.list still says"), "{told}");
        assert!(!home.service().exists() && !home.before.exists());
    }

    #[test]
    fn what_fails_halfway_is_taken_back() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path(), "gnome");
        write(&home.config.join(MIMEAPPS), LIST).unwrap();
        // The service cannot be written where its folder should be.
        std::fs::write(home.data.join("dbus-1"), "").unwrap();
        assert!(home.set().is_err());
        std::fs::remove_file(home.data.join("dbus-1")).unwrap();
        assert_eq!(list(&home), LIST);
        assert!(!home.is_set());
    }

    #[test]
    fn a_linked_service_stays_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path(), "gnome");
        let vendor = folder.path().join("vendor.service");
        std::fs::write(&vendor, "Exec=other").unwrap();
        std::fs::create_dir_all(home.service().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&vendor, home.service()).unwrap();
        assert!(home.set().is_err());
        assert_eq!(std::fs::read(&vendor).unwrap(), b"Exec=other");
        assert_eq!(list(&home), "");
    }

    #[test]
    fn it_has_to_be_installed() {
        let folder = tempfile::tempdir().unwrap();
        let mut home = home(folder.path(), "gnome");
        home.entries.clear();
        assert!(home.set().is_err());
        assert!(!home.config.exists() && !home.before.exists());
    }

    #[test]
    fn it_stands_in_for_cosmic_files_only_where_nothing_is() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let mut home = home(folder.path(), "cosmic");
        home.program = folder.path().join("it's fubako");
        std::fs::write(&home.program, "#!/bin/sh\nprintf '%s|' \"$@\"\n").unwrap();
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&home.program, runs).unwrap();
        home.stand_in_for_cosmic().unwrap();
        assert!(home.is_for_cosmic());
        let said = std::process::Command::new(home.cosmic())
            .args(["/a b", "-x"])
            .output()
            .unwrap();
        assert_eq!(said.stdout, b"--|/a b|-x|");
        home.unset().unwrap();
        assert!(!home.cosmic().exists());

        std::fs::write(home.cosmic(), "mine").unwrap();
        assert!(home.stand_in_for_cosmic().is_err());
        home.leave_cosmic().unwrap();
        assert_eq!(std::fs::read(home.cosmic()).unwrap(), b"mine");
    }

    #[test]
    fn only_the_section_of_defaults_counts() {
        let text = "[Added Associations]\ninode/directory=a.desktop\n";
        assert_eq!(value(text, DEFAULTS, FOLDERS), None);
        let set = with(text, DEFAULTS, FOLDERS, Some("b.desktop"));
        assert_eq!(value(&set, DEFAULTS, FOLDERS), Some("b.desktop"));
        assert!(set.starts_with(text));
        let twice = "[Default Applications]\ninode/directory=a\n#c\n inode/directory = b\nx/y=z\n";
        assert_eq!(
            with(twice, DEFAULTS, FOLDERS, Some("c")),
            "[Default Applications]\ninode/directory=c\n#c\nx/y=z\n"
        );
    }
}
