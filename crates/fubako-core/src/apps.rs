//! The installed programs, and which of them open what.

use std::collections::HashSet;

use gio::prelude::*;

use crate::{Error, Location, Result};

/// An installed program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// The name of its desktop file.
    pub id: String,
    pub name: String,
    /// Its icon, by name in the icon theme or by path.
    pub icon: Option<String>,
}

impl App {
    fn of(info: &gio::AppInfo) -> Option<Self> {
        Some(Self {
            id: info.id()?.into(),
            name: info.display_name().into(),
            icon: info
                .icon()
                .and_then(|icon| IconExt::to_string(&icon))
                .map(Into::into),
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
    Ok(find(id)?.launch_uris(&uris, Some(&context(token)))?)
}

/// Opens `file` in the program the desktop has for it.
pub fn open(file: &Location, token: Option<&str>) -> Result<()> {
    Ok(gio::AppInfo::launch_default_for_uri(
        &file.uri(),
        Some(&context(token)),
    )?)
}

/// Opens a web or mail address in the program the desktop has for it.
pub fn open_address(address: &str, token: Option<&str>) -> Result<()> {
    Ok(gio::AppInfo::launch_default_for_uri(
        address,
        Some(&context(token)),
    )?)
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
    fn a_program_that_is_gone_is_told() {
        let id = "no.such.Program.desktop";
        assert_eq!(open_in(id, &[], None), Err(Error::NotFound));
        assert_eq!(make_default(id, "text/plain"), Err(Error::NotFound));
    }
}
