//! The desktop's own dialog to choose a folder, through the `FileChooser` portal.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use fubako_core::Location;
use futures::StreamExt as _;
use zbus::{OwnedVariant, Variant};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

/// Asks for a folder, starting in `current`; `None` when the dialog was cancelled.
pub async fn choose_folder(
    title: &str,
    accept: &str,
    current: &Path,
) -> Result<Option<Location>, String> {
    let answer = ask(title, accept, current).await;
    let answer = answer.map_err(|error| format!("The folder dialog failed: {error}"))?;
    Ok(answer.and_then(|results| chosen(&results)))
}

fn chosen(results: &HashMap<String, OwnedVariant>) -> Option<Location> {
    let uris = Vec::<String>::try_from(results.get("uris")?.clone()).ok()?;
    Location::from_uri(uris.first()?)
}

async fn ask(
    title: &str,
    accept: &str,
    current: &Path,
) -> zbus::Result<Option<HashMap<String, OwnedVariant>>> {
    use std::os::unix::ffi::OsStrExt as _;
    static REQUESTS: AtomicU32 = AtomicU32::new(0);

    let connection = zbus::Connection::session().await?;
    let sender = connection
        .unique_name()
        .map(|name| name.trim_start_matches(':').replace('.', "_"))
        .ok_or_else(|| zbus::Error::Failure("the bus gave no name".to_owned()))?;
    let request = REQUESTS.fetch_add(1, Ordering::Relaxed);
    let token = format!("fubako_{}_{request}", std::process::id());
    let path = format!("{PATH}/request/{sender}/{token}");
    let request = zbus::Proxy::new(
        &connection,
        DESTINATION,
        path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .await?;
    // Before asking, so that no answer is missed.
    let mut responses = request.receive_signal("Response").await?;
    // The portal wants the bytes of a path to end with a zero.
    let mut folder = current.as_os_str().as_bytes().to_vec();
    folder.push(0);
    let options: HashMap<&str, Variant<'_>> = HashMap::from([
        ("handle_token", Variant::from(token)),
        ("modal", Variant::from(true)),
        ("directory", Variant::from(true)),
        ("accept_label", Variant::from(accept)),
        ("current_folder", Variant::from(folder)),
    ]);
    let chooser = "org.freedesktop.portal.FileChooser";
    zbus::Proxy::new(&connection, DESTINATION, PATH, chooser)
        .await?
        .call_method("OpenFile", &("", title, options))
        .await?;
    let answer = responses
        .next()
        .await
        .ok_or_else(|| zbus::Error::Failure("the portal did not answer".to_owned()))?;
    let (response, results): (u32, HashMap<String, OwnedVariant>) = answer.body().deserialize()?;
    if response > 1 {
        // Not the user's own cancelling, though some desktops say so when the dialog is closed.
        tracing::info!(response, "the folder dialog ended without an answer");
    }
    Ok((response == 0).then_some(results))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_read_from_the_answer() {
        let uris = |uris: Vec<&str>| {
            let uris: Vec<String> = uris.into_iter().map(str::to_owned).collect();
            let value = OwnedVariant::try_from(Variant::from(uris)).unwrap();
            HashMap::from([("uris".to_owned(), value)])
        };
        let folder = chosen(&uris(vec!["file:///srv/a%20b"]));
        assert_eq!(folder, Some(Location::local("/srv/a b")));
        assert_eq!(chosen(&uris(Vec::new())), None);
        assert_eq!(chosen(&HashMap::new()), None);
    }
}
