//! Syncthing's answers and events, as far as they are used.

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::Error;

pub fn parse<T: DeserializeOwned>(what: &str, bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|error| Error::Protocol(format!("{what}: {error}")))
}

#[derive(Debug, Deserialize)]
pub struct SystemStatus {
    #[serde(rename = "myID")]
    pub my_id: String,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub folders: Vec<FolderConfig>,
    #[serde(default)]
    pub devices: Vec<DeviceConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FolderConfig {
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub path: String,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub devices: Vec<DeviceId>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceId {
    #[serde(rename = "deviceID")]
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceConfig {
    #[serde(rename = "deviceID")]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// `/rest/db/status`, and the summary in the event `FolderSummary`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Summary {
    pub state: String,
    pub global_bytes: u64,
    pub need_bytes: u64,
    pub need_total_items: u64,
    pub pull_errors: u64,
    /// What was changed here in a folder that only receives.
    pub receive_only_total_items: u64,
    /// Why the folder stopped.
    pub error: String,
}

impl Summary {
    pub fn is_syncing(&self) -> bool {
        matches!(&*self.state, "syncing" | "sync-preparing" | "sync-waiting")
    }

    /// Nothing in it is synced until someone helps.
    pub fn is_stopped(&self) -> bool {
        self.state == "error"
    }

    pub fn is_scanning(&self) -> bool {
        matches!(&*self.state, "scanning" | "scan-waiting")
    }
}

#[derive(Debug, Deserialize)]
pub struct Connections {
    pub connections: std::collections::HashMap<String, Connection>,
}

#[derive(Debug, Deserialize)]
pub struct Connection {
    #[serde(default)]
    pub connected: bool,
}

/// `/rest/db/completion` for a folder on a device, and the event `FolderCompletion`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Completion {
    pub folder: String,
    pub device: String,
    pub need_items: u64,
    pub need_deletes: u64,
}

impl Completion {
    pub fn needs(&self) -> u64 {
        self.need_items + self.need_deletes
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileError {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct FolderErrors {
    pub folder: String,
    pub errors: Option<Vec<FileError>>,
}

#[derive(Debug, Deserialize)]
pub struct Name {
    pub name: String,
}

/// `/rest/db/need`
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Need {
    /// What is fetched right now.
    pub progress: Option<Vec<Name>>,
    pub queued: Option<Vec<Name>>,
    pub rest: Option<Vec<Name>>,
}

/// `/rest/db/remoteneed` and `/rest/db/localchanged`
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Files {
    pub files: Option<Vec<Name>>,
}

/// `/rest/db/file`
#[derive(Debug, Deserialize)]
pub struct File {
    pub global: FileInfo,
    pub local: FileInfo,
    /// The connected devices that have the newest version.
    #[serde(default)]
    pub availability: Option<Vec<Availability>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Availability {
    /// It has only a part so far.
    #[serde(default)]
    pub from_temporary: bool,
}

impl File {
    pub fn is_elsewhere(&self) -> bool {
        let mut there = self.availability.iter().flatten();
        there.any(|device| !device.from_temporary)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FileInfo {
    pub ignored: bool,
    pub deleted: bool,
    pub invalid: bool,
    pub local_flags: u32,
    pub size: u64,
    pub modified: Option<jiff::Timestamp>,
    #[serde(rename = "type")]
    pub kind: String,
    pub version: Option<Vec<String>>,
}

impl FileInfo {
    /// It was changed in a folder that only receives, so the change is not sent.
    pub fn is_only_here(&self) -> bool {
        const RECEIVE_ONLY: u32 = 8;
        self.local_flags & RECEIVE_ONLY != 0
    }

    pub fn is_file(&self) -> bool {
        self.kind == "FILE_INFO_TYPE_FILE"
    }
}

#[derive(Debug, Deserialize)]
pub struct RawEvent {
    pub id: u64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug)]
pub enum Event {
    State {
        folder: String,
        state: String,
        /// Why it stopped, if it did.
        error: String,
    },
    Summary {
        folder: String,
        summary: Summary,
    },
    Errors(FolderErrors),
    Completion(Completion),
    Device {
        id: String,
        connected: bool,
    },
    /// Files in this folder changed, here or elsewhere.
    Changed(String),
    /// Folders or devices came, went or were paused.
    Config,
    Other,
}

pub const EVENTS: &str = "StateChanged,FolderSummary,FolderErrors,FolderCompletion,\
                          DeviceConnected,DeviceDisconnected,LocalIndexUpdated,\
                          RemoteIndexUpdated,ItemFinished,ConfigSaved";

impl From<RawEvent> for Event {
    fn from(event: RawEvent) -> Self {
        fn data<T: DeserializeOwned>(event: &RawEvent) -> Option<T> {
            T::deserialize(&event.data).ok()
        }
        #[derive(Deserialize)]
        struct Data {
            folder: String,
            #[serde(default)]
            error: String,
            #[serde(default)]
            to: String,
            #[serde(default)]
            summary: Summary,
        }
        #[derive(Deserialize)]
        struct Device {
            id: String,
        }
        let known = match &*event.kind {
            "StateChanged" => data(&event).map(|data: Data| Self::State {
                folder: data.folder,
                state: data.to,
                error: data.error,
            }),
            "FolderSummary" => data(&event).map(|data: Data| Self::Summary {
                folder: data.folder,
                summary: data.summary,
            }),
            "FolderErrors" => data(&event).map(Self::Errors),
            "FolderCompletion" => data(&event).map(Self::Completion),
            "DeviceConnected" | "DeviceDisconnected" => {
                data(&event).map(|Device { id }| Self::Device {
                    id,
                    connected: event.kind == "DeviceConnected",
                })
            }
            "LocalIndexUpdated" | "RemoteIndexUpdated" | "ItemFinished" => {
                data(&event).map(|data: Data| Self::Changed(data.folder))
            }
            "ConfigSaved" => Some(Self::Config),
            _ => None,
        };
        known.unwrap_or(Self::Other)
    }
}
