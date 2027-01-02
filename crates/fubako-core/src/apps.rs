//! The installed programs, and which of them open what.

use std::collections::HashSet;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};

use gio_unix::prelude::*;

use crate::{Error, Location, Result, launcher};

/// An installed program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// The name of its desktop file.
    pub id: String,
    pub name: String,
    pub icon: Option<Icon>,
}

/// Where a program's picture is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Icon {
    /// In the icon theme, under the first of these names it has.
    Named(Vec<String>),
    At(PathBuf),
}

impl Icon {
    pub(crate) fn of(icon: &gio::Icon) -> Option<Self> {
        if let Some(file) = icon.downcast_ref::<gio::FileIcon>() {
            return file.file().path().map(Self::At);
        }
        let names = icon.downcast_ref::<gio::ThemedIcon>()?.names();
        let names = names.iter().map(|name| {
            // Some give the name of a file.
            let bare = name
                .strip_suffix(".png")
                .or_else(|| name.strip_suffix(".svg"));
            bare.unwrap_or(name).to_owned()
        });
        Some(Self::Named(names.collect()))
    }
}

impl App {
    fn of(info: &gio::AppInfo) -> Option<Self> {
        Some(Self {
            id: info.id()?.into(),
            name: info.display_name().into(),
            icon: info.icon().as_ref().and_then(Icon::of),
        })
    }
}

/// The programs that open files of all of these MIME types, the usual one first.
pub fn for_types(types: &[&str]) -> Vec<App> {
    let mut types = types.iter();
    let Some(first) = types.next() else {
        return Vec::new();
    };
    let mut apps = for_type(first);
    for other in types {
        let ids: HashSet<String> = for_type(other).into_iter().map(|app| app.id).collect();
        apps.retain(|app| ids.contains(&app.id));
    }
    apps
}

fn for_type(content_type: &str) -> Vec<App> {
    let usual = gio::AppInfo::default_for_type(content_type, false);
    let mut known = HashSet::new();
    usual
        .into_iter()
        .chain(gio::AppInfo::recommended_for_type(content_type))
        // Programs for a more general type, as those for text open source code.
        .chain(gio::AppInfo::fallback_for_type(content_type))
        .filter_map(|info| App::of(&info))
        .filter(|app| known.insert(app.id.clone()))
        .collect()
}

/// All programs shown in menus, by name.
pub fn all() -> Vec<App> {
    let mut apps: Vec<App> = gio::AppInfo::all()
        .iter()
        .filter(|info| info.should_show())
        .filter_map(App::of)
        .collect();
    apps.sort_by_cached_key(|app| (crate::fold::fold(&app.name), app.id.clone()));
    apps
}

fn find(id: &str) -> Result<gio::AppInfo> {
    let all = gio::AppInfo::all();
    let found = all
        .into_iter()
        .find(|info| info.id().as_deref() == Some(id));
    found.ok_or(Error::NotFound)
}

/// Lets a program that is started come to the front, with a `token` from the compositor.
fn context(token: Option<&str>) -> gio::AppLaunchContext {
    let context = gio::AppLaunchContext::new();
    // Ours was for the start of this program.
    for name in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        match token {
            Some(token) => context.setenv(name, token),
            None => context.unsetenv(name),
        }
    }
    context
}

/// Opens `files` in the program with this `id`.
pub fn open_in(id: &str, files: &[Location], token: Option<&str>) -> Result<()> {
    let uris: Vec<String> = files.iter().map(Location::uri).collect();
    let uris: Vec<&str> = uris.iter().map(String::as_str).collect();
    launch(find(id)?, &uris, token)
}

/// Starts `program` in a session of its own. GIO alone would leave it in the terminal Fubako runs
/// in, where Ctrl+C ends it too, and a shell it starts can be stopped, and Fubako with it.
fn launch(program: gio::AppInfo, uris: &[&str], token: Option<&str>) -> Result<()> {
    let program = program
        .downcast::<gio_unix::DesktopAppInfo>()
        .map_err(|_| Error::NotFound)?;
    // Runs between fork and exec, so it may do no more than this.
    let in_own_session = || {
        let _ = rustix::process::setsid();
    };
    Ok(program.launch_uris_as_manager_with_fds(
        uris,
        Some(&context(token)),
        glib::SpawnFlags::SEARCH_PATH,
        Some(Box::new(in_own_session)),
        None,
        None::<BorrowedFd<'_>>,
        None::<BorrowedFd<'_>>,
        None::<BorrowedFd<'_>>,
    )?)
}

/// Starts the program of the launcher at `path`, unless it is not trusted any more.
pub fn start(path: &Path, token: Option<&str>) -> Result<()> {
    if !launcher::is_trusted(path) {
        return Err(Error::Other("It is not trusted".to_owned()));
    }
    let program = gio_unix::DesktopAppInfo::from_filename(path)
        .ok_or_else(|| Error::Other("Its program is not installed".to_owned()))?;
    launch(program.upcast(), &[], token)
}

/// Opens `uri` in the program for its scheme, or else for the type of the file there.
fn launch_usual(uri: &str, token: Option<&str>) -> Result<()> {
    let for_scheme = glib::uri_parse_scheme(uri)
        .and_then(|scheme| gio::AppInfo::default_for_uri_scheme(&scheme));
    let program = match for_scheme {
        Some(program) => program,
        None => gio::File::for_uri(uri).query_default_handler(gio::Cancellable::NONE)?,
    };
    launch(program, &[uri], token)
}

/// Opens `file` in the program the desktop has for it.
pub fn open(file: &Location, token: Option<&str>) -> Result<()> {
    launch_usual(&file.uri(), token)
}

/// Opens a web or mail address in the program the desktop has for it.
pub fn open_address(address: &str, token: Option<&str>) -> Result<()> {
    launch_usual(address, token)
}

/// The programs for a MIME type, and all others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    /// Those that open it, the usual one first if there is any.
    pub listed: Vec<App>,
    pub others: Vec<App>,
    /// The first of them is the one files are opened in.
    pub has_usual: bool,
}

pub fn choice(content_type: &str) -> Choice {
    let has_usual = gio::AppInfo::default_for_type(content_type, false).is_some();
    let listed = for_type(content_type);
    let known: HashSet<&String> = listed.iter().map(|app| &app.id).collect();
    let mut others = all();
    others.retain(|app| !known.contains(&app.id));
    Choice {
        listed,
        others,
        has_usual,
    }
}

/// Adds the program with this `id` to those for a MIME type.
pub fn add(id: &str, content_type: &str) -> Result<()> {
    Ok(find(id)?.add_supports_type(content_type)?)
}

/// Takes the program with this `id` off those for a MIME type. If it is the usual one, the next
/// takes its place.
pub fn remove(id: &str, content_type: &str) -> Result<()> {
    find(id)?.remove_supports_type(content_type)?;
    // GIO goes on using a default that was removed.
    let usual = gio::AppInfo::default_for_type(content_type, false);
    if usual.is_none_or(|usual| usual.id().as_deref() != Some(id)) {
        return Ok(());
    }
    let next = for_type(content_type).into_iter().find(|app| app.id != id);
    match next {
        Some(next) => make_default(&next.id, content_type),
        None => remove_last(id, content_type),
    }
}

/// Removes the only program left for a MIME type. Its being the default can only be forgotten
/// together with the other programs being removed, so those are removed once more.
fn remove_last(id: &str, content_type: &str) -> Result<()> {
    reset(content_type);
    for app in for_type(content_type) {
        find(&app.id)?.remove_supports_type(content_type)?;
    }
    if gio::AppInfo::default_for_type(content_type, false).is_none() {
        return Ok(());
    }
    make_default(id, content_type)?;
    let words = "The system has a default for this kind, so one program has to stay";
    Err(Error::Other(words.to_owned()))
}

/// Puts the programs with these `ids` into this order for a MIME type. The first is the usual one.
pub fn arrange(ids: &[String], content_type: &str) -> Result<()> {
    // The one used last comes first.
    for id in ids.iter().rev() {
        find(id)?.set_as_last_used_for_type(content_type)?;
    }
    let usual = gio::AppInfo::default_for_type(content_type, false);
    let usual = usual.and_then(|usual| usual.id());
    match ids.first() {
        Some(first) if usual.as_deref() != Some(first) => make_default(first, content_type),
        _ => Ok(()),
    }
}

/// Forgets what the user chose for a MIME type, so that the system's choice counts again.
pub fn reset(content_type: &str) {
    gio::AppInfo::reset_type_associations(content_type);
}

/// Makes the program with this `id` the usual one for a MIME type.
pub fn make_default(id: &str, content_type: &str) -> Result<()> {
    Ok(find(id)?.set_as_default_for_type(content_type)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_listed_once() {
        let apps = for_types(&["text/plain", "text/plain"]);
        let ids: HashSet<&String> = apps.iter().map(|app| &app.id).collect();
        assert_eq!(ids.len(), apps.len());
        assert_eq!(for_types(&[]), []);
        assert_eq!(for_types(&["text/plain", "x-no/such-type"]), []);
    }

    #[test]
    fn a_choice_has_each_program_once() {
        let choice = choice("text/plain");
        let apps = || choice.listed.iter().chain(&choice.others);
        let ids: HashSet<&String> = apps().map(|app| &app.id).collect();
        assert_eq!(ids.len(), apps().count());
        assert!(!choice.has_usual || !choice.listed.is_empty());
    }

    #[test]
    fn icons_are_named_or_at_a_place() {
        let of = |text: &str| Icon::of(&gio::Icon::for_string(text).unwrap());
        assert_eq!(of("/opt/a.png"), Some(Icon::At("/opt/a.png".into())));
        for name in ["org.gnome.Calculator", "org.gnome.Calculator.png"] {
            let Some(Icon::Named(names)) = of(name) else {
                panic!("{name}");
            };
            assert_eq!(names[0], "org.gnome.Calculator");
        }
    }

    #[test]
    fn a_program_that_is_gone_is_told() {
        let id = "no.such.Program.desktop";
        assert_eq!(open_in(id, &[], None), Err(Error::NotFound));
        assert_eq!(make_default(id, "text/plain"), Err(Error::NotFound));
        assert_eq!(add(id, "text/plain"), Err(Error::NotFound));
        assert_eq!(remove(id, "text/plain"), Err(Error::NotFound));
    }

    #[test]
    fn an_address_nothing_opens_is_told() {
        assert!(open_address("x-no-such-scheme:thing", None).is_err());
    }

    #[test]
    fn a_trusted_launcher_starts_in_a_session_without_a_terminal() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let (entry, file) = (folder.path().join("a.desktop"), folder.path().join("stat"));
        let command = format!("cp /proc/self/stat {}", file.display());
        let text = format!("[Desktop Entry]\nType=Application\nName=A\nExec={command}\n");
        std::fs::write(&entry, text).unwrap();
        let untrusted = Error::Other("It is not trusted".to_owned());
        assert_eq!(start(&entry, None), Err(untrusted));
        let runs = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&entry, runs).unwrap();
        start(&entry, None).unwrap();

        let told = (0..500).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            std::fs::read_to_string(&file)
                .ok()
                .filter(|told| told.ends_with('\n'))
        });
        let told = told.expect("the program ran");
        let fields: Vec<&str> = told.split_whitespace().collect();
        let (process, session, terminal) = (fields[0], fields[5], fields[6]);
        assert_eq!(session, process);
        assert_eq!(terminal, "0");
    }
}
