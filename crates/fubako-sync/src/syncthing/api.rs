//! What is asked of Syncthing over its REST API.

use std::time::Duration;

use hyper::Method;
use serde::de::DeserializeOwned;

use super::http::{Endpoint, Http, escape};
use super::wire::{self, Completion, Config, Event, FileError, Files, Need, RawEvent, Summary};
use crate::Error;

/// Lists of a large folder take seconds.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long Syncthing holds a request for events before it answers with none.
const EVENT_WAIT: Duration = Duration::from_secs(60);
/// The most files a list of outstanding ones is read to.
pub const MOST_LISTED: usize = 2000;

#[derive(Debug, Clone)]
pub struct Server {
    http: Http,
}

impl Server {
    pub fn new(endpoint: Endpoint, key: &str, pin: Option<&str>) -> Self {
        Self {
            http: Http::new(endpoint, key, pin),
        }
    }

    pub fn page(&self) -> String {
        self.http.endpoint().url()
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        let body = self.http.send(Method::GET, path, None, PATIENCE).await?;
        wire::parse(path, &body)
    }

    pub async fn my_id(&self) -> Result<String, Error> {
        let status: wire::SystemStatus = self.get("/rest/system/status").await?;
        Ok(status.my_id)
    }

    pub async fn config(&self) -> Result<Config, Error> {
        self.get("/rest/config").await
    }

    pub async fn connected(&self) -> Result<Vec<String>, Error> {
        let answer: wire::Connections = self.get("/rest/system/connections").await?;
        let connected = answer
            .connections
            .into_iter()
            .filter(|(_, it)| it.connected);
        Ok(connected.map(|(id, _)| id).collect())
    }

    pub async fn summary(&self, folder: &str) -> Result<Summary, Error> {
        self.get(&format!("/rest/db/status?folder={}", escape(folder)))
            .await
    }

    pub async fn errors(&self, folder: &str) -> Result<Vec<FileError>, Error> {
        let path = format!("/rest/folder/errors?folder={}", escape(folder));
        let answer: wire::FolderErrors = self.get(&path).await?;
        Ok(answer.errors.unwrap_or_default())
    }

    pub async fn completion(&self, folder: &str, device: &str) -> Result<Completion, Error> {
        let (folder, device) = (escape(folder), escape(device));
        self.get(&format!(
            "/rest/db/completion?folder={folder}&device={device}"
        ))
        .await
    }

    /// What this computer still has to get.
    pub async fn need(&self, folder: &str) -> Result<Need, Error> {
        let folder = escape(folder);
        self.get(&format!(
            "/rest/db/need?folder={folder}&perpage={MOST_LISTED}"
        ))
        .await
    }

    /// What a device still has to get.
    pub async fn remote_need(&self, folder: &str, device: &str) -> Result<Files, Error> {
        let (folder, device) = (escape(folder), escape(device));
        self.get(&format!(
            "/rest/db/remoteneed?folder={folder}&device={device}&perpage={MOST_LISTED}"
        ))
        .await
    }

    /// What was changed here in a folder that only receives.
    pub async fn local_changes(&self, folder: &str) -> Result<Files, Error> {
        let folder = escape(folder);
        self.get(&format!(
            "/rest/db/localchanged?folder={folder}&perpage={MOST_LISTED}"
        ))
        .await
    }

    /// What is known of a file. `None` if it has never been seen, or is ignored.
    pub async fn file(&self, folder: &str, place: &str) -> Result<Option<wire::File>, Error> {
        let (folder, place) = (escape(folder), escape(place));
        let path = format!("/rest/db/file?folder={folder}&file={place}");
        match self.get(&path).await {
            Ok(file) => Ok(Some(file)),
            Err(Error::Status { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The number of the newest event, to wait for those after it.
    pub async fn last_event(&self) -> Result<u64, Error> {
        let path = format!("/rest/events?events={}&limit=1&timeout=0", wire::EVENTS);
        let events: Vec<RawEvent> = self.get(&path).await?;
        Ok(events.last().map_or(0, |event| event.id))
    }

    /// The events after `since`, for which it waits up to a minute.
    pub async fn events(&self, since: u64) -> Result<Vec<(u64, Event)>, Error> {
        let path = format!(
            "/rest/events?events={}&since={since}&timeout={}",
            wire::EVENTS,
            EVENT_WAIT.as_secs()
        );
        let patience = EVENT_WAIT + PATIENCE;
        let body = self.http.send(Method::GET, &path, None, patience).await?;
        let events: Vec<RawEvent> = wire::parse("/rest/events", &body)?;
        let events = events.into_iter().map(|event| (event.id, event.into()));
        Ok(events.collect())
    }

    pub async fn rescan(&self, folder: &str, place: Option<&str>) -> Result<(), Error> {
        let mut path = format!("/rest/db/scan?folder={}", escape(folder));
        if let Some(place) = place {
            path = format!("{path}&sub={}", escape(place));
        }
        // It answers when it is done, which can take minutes.
        let patience = Duration::from_secs(3600);
        self.http.send(Method::POST, &path, None, patience).await?;
        Ok(())
    }

    pub async fn pause(&self, folder: &str, paused: bool) -> Result<(), Error> {
        let path = format!("/rest/config/folders/{}", escape(folder));
        let body = format!("{{\"paused\":{paused}}}").into_bytes();
        self.http
            .send(Method::PATCH, &path, Some(body), PATIENCE)
            .await?;
        Ok(())
    }
}
