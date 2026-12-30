//! What other programs ask of the file manager over D-Bus: to show files in their folder.
//!
//! The bus starts Fubako for it, which opens windows and ends again soon after.

use std::collections::HashSet;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use fubako_core::Location;
use tokio::sync::Notify;

use super::launch;

const NAME: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";
/// How long to wait for another call.
const IDLE: Duration = Duration::from_secs(10);
/// How long a call takes at most that was sent just before the name was given up.
const LAST_CALLS: Duration = Duration::from_millis(500);
/// More files at once are a mistake.
const MOST: usize = 500;
/// Each is a tab.
const MOST_FOLDERS: usize = 20;

struct FileManager {
    called: Arc<Notify>,
}

#[allow(clippy::needless_pass_by_value)] // the bus hands them over
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
        self.show(&uris, &startup_id, false)
    }

    fn show_items(&self, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
        self.show(&uris, &startup_id, true)
    }

    /// Selects the files, from where their properties are a key away.
    fn show_item_properties(&self, uris: Vec<String>, startup_id: String) -> zbus::fdo::Result<()> {
        self.show(&uris, &startup_id, true)
    }
}

impl FileManager {
    fn show(&self, uris: &[String], token: &str, select: bool) -> zbus::fdo::Result<()> {
        self.called.notify_one();
        let places = places(uris, select);
        if places.is_empty() {
            let words = "there is nothing to show at these addresses".to_owned();
            return Err(zbus::fdo::Error::InvalidArgs(words));
        }
        let failed = |error: std::io::Error| zbus::fdo::Error::Failed(error.to_string());
        let program = launch::exe().map_err(failed)?;
        let mut command = Command::new(program);
        command.args(select.then_some("--select")).arg("--");
        command.args(places.iter().map(Location::uri));
        for name in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
            command.env_remove(name);
        }
        if !token.is_empty() {
            command.env("XDG_ACTIVATION_TOKEN", token);
        }
        launch::spawn(command).map_err(failed)
    }
}

/// What can be shown for another program, `inside` its folder or as one. Not as root: that is
/// only for the user to ask.
fn places(uris: &[String], inside: bool) -> Vec<Location> {
    let (mut seen, mut folders) = (HashSet::new(), HashSet::new());
    uris.iter()
        .take(MOST)
        .filter_map(|uri| Location::from_uri(uri))
        .filter(|place| place.scheme() != "admin" && seen.insert(place.clone()))
        .filter(|place| {
            let folder = place.parent().filter(|_| inside);
            let folder = folder.unwrap_or_else(|| place.clone());
            folders.contains(&folder) || folders.len() < MOST_FOLDERS && folders.insert(folder)
        })
        .collect()
}

/// Answers calls until none came for a while.
pub fn run() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(serve(IDLE))
}

async fn serve(idle: Duration) -> anyhow::Result<()> {
    let called = Arc::new(Notify::new());
    let manager = FileManager {
        called: called.clone(),
    };
    let connection = zbus::connection::Builder::session()
        .serve_at(PATH, manager)
        .name(NAME)
        .build()
        .await?;
    while tokio::time::timeout(idle, called.notified()).await.is_ok() {}
    // From here on the bus starts another one.
    connection.release_name(NAME).await?;
    tokio::time::sleep(LAST_CALLS).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_is_not_for_others_to_ask() {
        let uris = [
            "file:///home/me/a%20b",
            "admin:///etc",
            "no address",
            "smb://nas/x",
        ];
        let places = places(&uris.map(str::to_owned), false);
        let shown = [
            Location::local("/home/me/a b"),
            Location::from_uri("smb://nas/x").unwrap(),
        ];
        assert_eq!(places, shown);
    }

    #[test]
    fn many_files_are_fine_but_not_many_folders() {
        let uris = |uri: fn(usize) -> String| (0..100).map(uri).collect::<Vec<_>>();
        let files = uris(|number| format!("file:///a/{number}"));
        assert_eq!(places(&files, true).len(), 100);
        assert_eq!(places(&files, false).len(), MOST_FOLDERS);
        let same = uris(|_| "file:///usr".to_owned());
        assert_eq!(places(&same, false).len(), 1);
        let apart = uris(|number| format!("file:///{number}/a"));
        assert_eq!(places(&apart, true).len(), MOST_FOLDERS);
    }
}
