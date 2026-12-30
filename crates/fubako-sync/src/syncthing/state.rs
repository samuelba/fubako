//! What is known of Syncthing's folders, and what follows from it for a file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use super::wire::{Config, Event, File, FileError, FileInfo, FolderConfig, Summary};
use crate::{Asked, Device, Folder, Status};

/// How many errors a folder tells.
const MOST_ERRORS: usize = 3;

#[derive(Debug, Clone)]
pub struct Shared {
    config: FolderConfig,
    pub summary: Summary,
    pub errors: Vec<FileError>,
    /// Where it really is.
    path: PathBuf,
    /// The other devices that have it.
    pub devices: Vec<Peer>,
}

#[derive(Debug, Clone)]
pub struct Peer {
    pub id: String,
    /// How many files it still needs, if that is known.
    pub needs: Option<u64>,
    /// How often Syncthing told that by itself, to tell when an answer is older.
    pub told: u64,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    names: HashMap<String, String>,
    pub connected: BTreeSet<String>,
    pub folders: Vec<Shared>,
}

impl Shared {
    pub fn is_paused(&self) -> bool {
        self.config.paused
    }

    pub fn id(&self) -> &str {
        &self.config.id
    }
}

impl State {
    pub fn new(config: Config, my_id: &str, connected: Vec<String>) -> Self {
        let folders = config.folders.into_iter().map(|config| Shared {
            devices: config
                .devices
                .iter()
                .filter(|device| device.id != my_id)
                .map(|device| Peer {
                    id: device.id.clone(),
                    needs: None,
                    told: 0,
                })
                .collect(),
            path: full_path(&config.path),
            config,
            summary: Summary::default(),
            errors: Vec::new(),
        });
        let names = config.devices.into_iter().map(|it| (it.id, it.name));
        Self {
            folders: folders.collect(),
            names: names.collect(),
            connected: connected.into_iter().collect(),
        }
    }

    pub fn folder(&self, id: &str) -> Option<&Shared> {
        self.folders.iter().find(|folder| folder.id() == id)
    }

    pub fn folder_mut(&mut self, id: &str) -> Option<&mut Shared> {
        self.folders.iter_mut().find(|folder| folder.id() == id)
    }

    /// Whether another device that has this folder is there.
    pub fn is_reached(&self, folder: &Shared) -> bool {
        let mut devices = folder.devices.iter();
        devices.any(|device| self.connected.contains(&device.id))
    }

    /// The paths of the folders as they are configured.
    pub fn paths(&self) -> Vec<String> {
        let folders = self.folders.iter();
        folders.map(|it| it.config.path.clone()).collect()
    }

    /// Takes in where the folders really are, in the same order.
    pub fn place(&mut self, paths: Vec<PathBuf>) {
        for (folder, path) in self.folders.iter_mut().zip(paths) {
            folder.path = path;
        }
    }

    /// Takes over what `old` knows of the other devices, until they are asked again. Of those that
    /// are away nothing would have been told meanwhile.
    pub fn remember(&mut self, old: &Self) {
        for folder in &mut self.folders {
            let Some(known) = old.folder(&folder.config.id) else {
                continue;
            };
            let there = folder.devices.iter_mut();
            for device in there.filter(|it| self.connected.contains(&it.id)) {
                let known = known.devices.iter().find(|it| it.id == device.id);
                device.needs = known.and_then(|it| it.needs);
            }
        }
    }

    /// Takes in how many files a device needs, as answered to a question asked when Syncthing
    /// had `told` so often.
    pub fn count(&mut self, folder: &str, device: &str, told: u64, needs: u64) {
        let folder = self.folder_mut(folder);
        let mut devices = folder.into_iter().flat_map(|it| &mut it.devices);
        if let Some(it) = devices.find(|it| it.id == device && it.told == told) {
            it.needs = Some(needs);
        }
    }

    /// Takes an event in, and tells which folders have files whose status it may change.
    pub fn take(&mut self, event: Event) -> Vec<String> {
        match event {
            Event::State {
                folder,
                state,
                error,
            } => {
                let Some(it) = self.folder_mut(&folder) else {
                    return Vec::new();
                };
                let kind = |summary: &Summary| {
                    let busy = summary.is_syncing() || summary.is_scanning();
                    (busy, summary.is_stopped())
                };
                let was = kind(&it.summary);
                (it.summary.state, it.summary.error) = (state, error);
                let same = was == kind(&it.summary);
                return if same { Vec::new() } else { vec![folder] };
            }
            Event::Summary { folder, summary } => {
                if let Some(it) = self.folder_mut(&folder) {
                    let outstanding = |it: &Summary| {
                        let local = it.receive_only_total_items;
                        (it.need_total_items, local, it.is_stopped())
                    };
                    let same = outstanding(&it.summary) == outstanding(&summary);
                    if summary.pull_errors == 0 {
                        it.errors.clear();
                    }
                    it.summary = summary;
                    if !same {
                        return vec![folder];
                    }
                }
            }
            Event::Errors(told) => {
                if let Some(it) = self.folder_mut(&told.folder) {
                    it.errors = told.errors.unwrap_or_default();
                    return vec![told.folder];
                }
            }
            Event::Completion(told) => {
                let folder = self.folder_mut(&told.folder);
                let mut devices = folder.into_iter().flat_map(|it| &mut it.devices);
                if let Some(device) = devices.find(|it| it.id == told.device) {
                    device.told += 1;
                    let now = Some(told.needs());
                    if device.needs != now {
                        device.needs = now;
                        return vec![told.folder];
                    }
                }
            }
            Event::Device { id, connected } => {
                if connected {
                    self.connected.insert(id.clone());
                } else {
                    self.connected.remove(&id);
                }
                let there = self.folders.iter();
                let there = there.filter(|it| it.devices.iter().any(|device| device.id == id));
                return there.map(|it| it.id().to_owned()).collect();
            }
            Event::Changed(folder) => return vec![folder],
            Event::Config | Event::Other => {}
        }
        Vec::new()
    }

    pub fn described(&self) -> Vec<Folder> {
        self.folders.iter().map(|it| self.describe(it)).collect()
    }

    fn describe(&self, folder: &Shared) -> Folder {
        let (config, summary) = (&folder.config, &folder.summary);
        let name = if config.label.is_empty() {
            &config.id
        } else {
            &config.label
        };
        let devices = folder.devices.iter().map(|Peer { id, needs, .. }| {
            let name = self.names.get(id).filter(|name| !name.is_empty());
            let short = || id.split('-').next().unwrap_or(id).to_owned();
            Device {
                name: name.cloned().unwrap_or_else(short),
                connected: self.connected.contains(id),
                needs: *needs,
            }
        });
        let stopped = summary.is_stopped() && !summary.error.is_empty();
        let stopped = stopped.then(|| summary.error.clone());
        let errors = folder.errors.iter();
        let errors = errors.map(|it| format!("{}: {}", it.path, it.error));
        let here = summary.global_bytes.saturating_sub(summary.need_bytes);
        let percent = u128::from(here) * 100 / u128::from(summary.global_bytes.max(1));
        let fetches = summary.need_total_items > 0 && !config.paused;
        Folder {
            id: config.id.clone(),
            name: name.clone(),
            path: folder.path.clone(),
            status: self.status(folder),
            percent: u8::try_from(percent).ok().filter(|_| fetches),
            needs: summary.need_total_items,
            local: summary.receive_only_total_items,
            errors: stopped
                .into_iter()
                .chain(errors)
                .take(MOST_ERRORS)
                .collect(),
            devices: devices.collect(),
        }
    }

    /// The status of a folder as a whole, `None` while it is not known what others have.
    fn status(&self, folder: &Shared) -> Option<Status> {
        let summary = &folder.summary;
        let needs = || folder.devices.iter().map(|device| device.needs);
        Some(if folder.is_paused() {
            Status::Paused
        } else if summary.is_stopped() || summary.pull_errors > 0 || !folder.errors.is_empty() {
            Status::Error
        } else if summary.is_syncing() {
            Status::Syncing
        } else if summary.need_total_items > 0 {
            Status::Waiting
        } else if folder.devices.is_empty() || summary.receive_only_total_items > 0 {
            Status::Local
        } else if needs().any(|needs| needs == Some(0)) {
            // It is enough that one other device has everything.
            Status::Synced
        } else if needs().any(|needs| needs.is_none()) {
            return None;
        } else {
            self.on_its_way(folder)
        })
    }

    /// The status of what no other device has.
    fn on_its_way(&self, folder: &Shared) -> Status {
        if self.is_reached(folder) {
            Status::Syncing
        } else {
            Status::Waiting
        }
    }

    /// The status of a file, as far as the lists tell. Otherwise the file has to be looked up.
    pub fn listed(&self, folder: &Shared, lists: &Lists, asked: &Asked) -> Option<Status> {
        if folder.is_paused() {
            return Some(Status::Paused);
        }
        if folder.summary.is_stopped() {
            return Some(Status::Error);
        }
        let place = &asked.place;
        let failed = |error: &FileError| {
            let rest = error.path.strip_prefix(place.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        if folder.errors.iter().any(failed) {
            return Some(Status::Error);
        }
        if let Some(moving) = lists.here(place) {
            // The files in a folder take turns.
            let moving = moving || (asked.is_folder && folder.summary.is_syncing());
            return Some(if moving {
                Status::Syncing
            } else {
                Status::Waiting
            });
        }
        if holds(&lists.local, place) {
            return Some(Status::Local);
        }
        holds(&lists.elsewhere, place).then(|| self.on_its_way(folder))
    }

    /// The status of a file that is on no list, by what is known of it. `None` if that does not
    /// tell whether it is up to date.
    pub fn looked_up(
        &self,
        folder: &Shared,
        lists: &Lists,
        asked: &Asked,
        file: Option<&File>,
    ) -> Option<Status> {
        let Some(file) = file else {
            // Those that are ignored are not told apart from those not seen yet.
            return Some(if asked.is_new || folder.summary.is_scanning() {
                Status::Waiting
            } else {
                Status::Ignored
            });
        };
        let local = &file.local;
        if local.ignored {
            return Some(Status::Ignored);
        }
        if local.is_only_here() || folder.devices.is_empty() {
            return Some(Status::Local);
        }
        if local.invalid {
            return Some(Status::Ignored);
        }
        // What is on the disk may not have been looked at yet.
        if local.deleted || local.version != file.global.version || differs(asked, local) {
            return Some(Status::Waiting);
        }
        if asked.is_folder && !lists.tells_all_in(&asked.place) {
            return None;
        }
        if !lists.may_be_missed(&asked.place) || file.is_elsewhere() {
            return Some(Status::Synced);
        }
        let mut devices = folder.devices.iter();
        let all_asked = devices.all(|device| self.connected.contains(&device.id));
        all_asked.then_some(Status::Syncing)
    }
}

/// Whether a file on the disk is not the one that Syncthing knows.
fn differs(asked: &Asked, known: &FileInfo) -> bool {
    /// Some file systems keep the time only this well, in seconds.
    const COARSE: u64 = 2;
    if asked.is_folder || !known.is_file() {
        return false;
    }
    let known_time = known.modified.map(jiff::Timestamp::as_second);
    let times = asked.modified.zip(known_time);
    asked.size.is_some_and(|size| size != known.size)
        || times.is_some_and(|(one, other)| one.abs_diff(other) > COARSE)
}

/// What is outstanding in a folder. Lists can be too long to be read to the end.
#[derive(Debug, Clone, Default)]
pub struct Lists {
    /// Those this computer still has to get, and whether that goes on right now.
    pub here: BTreeMap<String, bool>,
    pub here_goes_on: bool,
    /// Those changed here that are not sent on.
    pub local: BTreeSet<String>,
    pub local_goes_on: bool,
    /// Those no other device has.
    pub elsewhere: BTreeSet<String>,
    pub unsure: Unsure,
}

/// The files that perhaps no other device has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Unsure {
    #[default]
    None,
    Among(BTreeSet<String>),
    All,
}

impl Lists {
    /// Takes in what each of the other devices misses, and whether its list goes on.
    pub fn missed(&mut self, devices: &[(BTreeSet<String>, bool)]) {
        let in_all = |lists: Vec<&BTreeSet<String>>| -> Option<BTreeSet<String>> {
            let (first, others) = lists.split_first()?;
            let files = first.iter();
            let files = files.filter(|file| others.iter().all(|list| list.contains(*file)));
            Some(files.cloned().collect())
        };
        self.elsewhere =
            in_all(devices.iter().map(|(files, _)| files).collect()).unwrap_or_default();
        let whole = devices.iter().filter(|(_, goes_on)| !goes_on);
        let whole: Vec<_> = whole.map(|(files, _)| files).collect();
        self.unsure = if whole.len() == devices.len() {
            Unsure::None
        } else {
            in_all(whole).map_or(Unsure::All, Unsure::Among)
        };
    }

    /// Whether this file, or one in this folder, is still to come: then whether it does now.
    fn here(&self, place: &str) -> Option<bool> {
        let own = self.here.get(place).copied();
        let below = format!("{place}/");
        let mut below = self
            .here
            .range(below.clone()..)
            .take_while(|(name, _)| name.starts_with(&below))
            .map(|(_, moving)| *moving);
        own.into_iter()
            .chain(&mut below)
            .reduce(|one, other| one || other)
    }

    /// Whether a file, or one in this folder, may be missed by all other devices.
    fn may_be_missed(&self, place: &str) -> bool {
        match &self.unsure {
            Unsure::None => false,
            Unsure::Among(files) => holds(files, place),
            Unsure::All => true,
        }
    }

    /// Whether anything outstanding in this folder would be on a list.
    fn tells_all_in(&self, folder: &str) -> bool {
        !self.here_goes_on && !self.local_goes_on && !self.may_be_missed(folder)
    }
}

/// Whether `files` has this one, or one in this folder.
fn holds(files: &BTreeSet<String>, place: &str) -> bool {
    let below = format!("{place}/");
    let mut from = files.range(below.clone()..);
    files.contains(place) || from.next().is_some_and(|name| name.starts_with(&below))
}

/// Syncthing lets `~` stand for the home folder.
pub fn full_path(text: &str) -> PathBuf {
    match (text.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(text),
    }
}

/// Where a folder really is, by which files are compared with it. Can block.
pub fn real_path(text: &str) -> PathBuf {
    let path = full_path(text);
    std::fs::canonicalize(&path).unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::super::wire::{FileInfo, RawEvent};
    use super::*;

    const CONFIG: &str = r#"{
        "folders": [
            {"id": "docs", "label": "Documents", "path": "/none/docs",
             "devices": [{"deviceID": "ME"}, {"deviceID": "NAS"}, {"deviceID": "PHONE-1"}]},
            {"id": "old", "path": "/none/old", "paused": true, "devices": [{"deviceID": "ME"}]}
        ],
        "devices": [{"deviceID": "ME", "name": "desk"}, {"deviceID": "NAS", "name": "nas"},
                    {"deviceID": "PHONE-1"}]
    }"#;

    fn state() -> State {
        let config = serde_json::from_str(CONFIG).unwrap();
        State::new(config, "ME", vec!["NAS".to_owned()])
    }

    fn event(json: &str) -> Event {
        serde_json::from_str::<RawEvent>(json).unwrap().into()
    }

    fn asked(place: &str, is_folder: bool) -> Asked {
        Asked {
            place: place.to_owned(),
            is_folder,
            ..Asked::default()
        }
    }

    fn completion(device: &str, needs: u64) -> Event {
        event(&format!(
            r#"{{"id": 1, "type": "FolderCompletion",
                 "data": {{"folder": "docs", "device": "{device}", "needItems": {needs}}}}}"#
        ))
    }

    #[test]
    fn folders_are_described() {
        let folders = state().described();
        assert_eq!(folders[0].name, "Documents");
        assert_eq!(folders[0].status, None, "nobody told what the others have");
        let device = |name: &str, connected| Device {
            name: name.to_owned(),
            connected,
            needs: None,
        };
        assert_eq!(
            folders[0].devices,
            [device("nas", true), device("PHONE", false)]
        );
        assert_eq!(
            (&*folders[1].name, folders[1].status),
            ("old", Some(Status::Paused))
        );
        let place = folders[0].place_of(std::path::Path::new("/none/docs/a/b"));
        assert_eq!(place, Some(std::path::Path::new("a/b")));
        assert_eq!(
            folders[0].place_of(std::path::Path::new("/none/docs2")),
            None
        );
    }

    #[test]
    fn one_other_device_with_everything_is_enough() {
        let mut state = state();
        assert_eq!(state.take(completion("PHONE-1", 3)), ["docs"]);
        assert_eq!(
            state.described()[0].status,
            None,
            "the other one may have it"
        );
        assert_eq!(state.take(completion("NAS", 2)), ["docs"]);
        assert!(state.take(completion("NAS", 2)).is_empty(), "it is no news");
        assert_eq!(state.described()[0].status, Some(Status::Syncing));
        let gone = r#"{"id": 2, "type": "DeviceDisconnected", "data": {"id": "NAS"}}"#;
        assert_eq!(state.take(event(gone)), ["docs"]);
        assert_eq!(state.described()[0].status, Some(Status::Waiting));
        let _ = state.take(completion("NAS", 0));
        assert_eq!(state.described()[0].status, Some(Status::Synced));
    }

    #[test]
    fn what_comes_in_is_told_in_percent_until_it_is_here() {
        let mut state = state();
        let _ = state.take(completion("NAS", 0));
        let summary = |needs: u64, state: &str| {
            event(&format!(
                r#"{{"id": 1, "type": "FolderSummary", "data": {{"folder": "docs", "summary":
                    {{"state": "{state}", "globalBytes": 1000, "needBytes": 550,
                      "needTotalItems": {needs}}}}}}}"#
            ))
        };
        assert_eq!(state.take(summary(4, "syncing")), ["docs"]);
        let folder = &state.described()[0];
        assert_eq!(
            (folder.status, folder.percent),
            (Some(Status::Syncing), Some(45))
        );
        assert!(state.take(summary(4, "idle")).is_empty());
        assert_eq!(state.described()[0].status, Some(Status::Waiting));
        let _ = state.take(summary(0, "idle"));
        let folder = &state.described()[0];
        assert_eq!(
            (folder.status, folder.percent),
            (Some(Status::Synced), None)
        );
        let started = r#"{"id": 1, "type": "StateChanged",
                          "data": {"folder": "docs", "to": "syncing"}}"#;
        assert_eq!(state.take(event(started)), ["docs"]);
        assert_eq!(state.described()[0].status, Some(Status::Syncing));
    }

    #[test]
    fn errors_mark_the_file_and_the_folders_above_it() {
        let mut state = state();
        let errors = r#"{"id": 1, "type": "FolderErrors", "data": {"folder": "docs",
            "errors": [{"path": "a/b.txt", "error": "no space"}]}}"#;
        assert_eq!(state.take(event(errors)), ["docs"]);
        let folder = state.folder("docs").unwrap();
        let of = |place| state.listed(folder, &Lists::default(), &asked(place, true));
        assert_eq!(of("a/b.txt"), Some(Status::Error));
        assert_eq!(of("a"), Some(Status::Error));
        assert_eq!(of("a/b"), None);
        assert_eq!(state.described()[0].errors, ["a/b.txt: no space"]);
        assert_eq!(state.described()[0].status, Some(Status::Error));
    }

    #[test]
    fn folders_are_as_far_as_their_files() {
        let mut state = state();
        let lists = Lists {
            here: [("a/1".to_owned(), true), ("b-c".to_owned(), false)].into(),
            elsewhere: ["d/e/f".to_owned()].into(),
            ..Lists::default()
        };
        let of = |state: &State, place, is_folder| {
            let folder = state.folder("docs").unwrap();
            state.listed(folder, &lists, &asked(place, is_folder))
        };
        assert_eq!(of(&state, "a", true), Some(Status::Syncing));
        assert_eq!(of(&state, "b-c", false), Some(Status::Waiting));
        assert_eq!(of(&state, "b", true), None);
        assert_eq!(of(&state, "d", true), Some(Status::Syncing));
        assert_eq!(of(&state, "d/e/f", false), Some(Status::Syncing));
        assert_eq!(of(&state, "d/e/g", false), None);
        state.connected.clear();
        assert_eq!(of(&state, "d", true), Some(Status::Waiting));
        let paused = state.folder("old").unwrap();
        let any = state.listed(paused, &lists, &asked("x", false));
        assert_eq!(any, Some(Status::Paused));
    }

    /// A file as Syncthing answers, the same here and as the newest version.
    fn known() -> File {
        let info = r#"{"type": "FILE_INFO_TYPE_FILE", "size": 5, "version": ["ME:1"],
                       "modified": "2026-12-30T21:22:08.361460857+01:00"}"#;
        let file = format!(r#"{{"global": {info}, "local": {info}, "availability": null}}"#);
        serde_json::from_str(&file).unwrap()
    }

    fn look_up(state: &State, lists: &Lists, asked: &Asked, file: Option<&File>) -> Option<Status> {
        state.looked_up(state.folder("docs").unwrap(), lists, asked, file)
    }

    #[test]
    fn a_file_on_no_list_is_looked_up() {
        let (state, lists) = (state(), Lists::default());
        let mut it = asked("a", false);
        let of = |it: &Asked, file: &File| look_up(&state, &lists, it, Some(file));
        assert_eq!(of(&it, &known()), Some(Status::Synced));
        let with = |change: fn(&mut FileInfo)| {
            let mut file = known();
            change(&mut file.local);
            file
        };
        let older = with(|local| local.version = Some(vec!["ME:0".to_owned()]));
        assert_eq!(of(&it, &older), Some(Status::Waiting));
        let ignored = with(|local| local.ignored = true);
        assert_eq!(of(&it, &ignored), Some(Status::Ignored));
        let gone = with(|local| local.deleted = true);
        assert_eq!(of(&it, &gone), Some(Status::Waiting), "it is there again");
        let own = with(|local| (local.invalid, local.local_flags) = (true, 8));
        assert_eq!(of(&it, &own), Some(Status::Local));
        assert_eq!(look_up(&state, &lists, &it, None), Some(Status::Ignored));
        it.is_new = true;
        assert_eq!(look_up(&state, &lists, &it, None), Some(Status::Waiting));
    }

    #[test]
    fn a_file_changed_since_syncthing_looked_is_not_up_to_date() {
        let (state, lists) = (state(), Lists::default());
        let known = known();
        let of = |size, modified| {
            let it = Asked {
                size: Some(size),
                modified: Some(modified),
                ..asked("a", false)
            };
            look_up(&state, &lists, &it, Some(&known))
        };
        let time = known.local.modified.unwrap().as_second();
        assert_eq!(of(5, time), Some(Status::Synced));
        assert_eq!(of(5, time + 1), Some(Status::Synced), "FAT is not exact");
        assert_eq!(of(5, time + 60), Some(Status::Waiting));
        assert_eq!(of(6, time), Some(Status::Waiting));
    }

    #[test]
    fn nothing_is_said_of_files_that_a_cut_list_leaves_out() {
        let set = |names: &[&str]| names.iter().map(|it| (*it).to_owned()).collect();
        let mut state = state();
        let mut lists = Lists::default();
        lists.missed(&[(set(&["a", "b", "d/e"]), false), (set(&["b"]), true)]);
        let mut file = known();
        let of = |state: &State, file: &File, place, is_folder| {
            let (it, folder) = (asked(place, is_folder), state.folder("docs").unwrap());
            let listed = state.listed(folder, &lists, &it);
            listed.or_else(|| look_up(state, &lists, &it, Some(file)))
        };
        assert_eq!(of(&state, &file, "b", false), Some(Status::Syncing));
        assert_eq!(
            of(&state, &file, "c", false),
            Some(Status::Synced),
            "NAS has it"
        );
        assert_eq!(of(&state, &file, "a", false), None, "the phone is away");
        assert_eq!(of(&state, &file, "d", true), None);
        assert_eq!(of(&state, &file, "f", true), Some(Status::Synced));
        state.connected.insert("PHONE-1".to_owned());
        assert_eq!(of(&state, &file, "a", false), Some(Status::Syncing));
        file.availability = serde_json::from_str(r#"[{"fromTemporary": true}]"#).unwrap();
        assert_eq!(
            of(&state, &file, "a", false),
            Some(Status::Syncing),
            "a part"
        );
        file.availability = serde_json::from_str(r#"[{"id": "PHONE-1"}]"#).unwrap();
        assert_eq!(of(&state, &file, "a", false), Some(Status::Synced));

        lists.missed(&[(set(&["b"]), true)]);
        assert_eq!(lists.unsure, Unsure::All);
        lists.missed(&[(set(&["b"]), false)]);
        assert_eq!(lists.unsure, Unsure::None);
        lists.here_goes_on = true;
        let any = look_up(&state, &lists, &asked("f", true), Some(&file));
        assert_eq!(any, None, "more may be to come");
    }

    #[test]
    fn a_folder_that_stopped_or_keeps_changes_is_not_up_to_date() {
        let mut state = state();
        let _ = state.take(completion("NAS", 0));
        let summary = |data: &str| {
            event(&format!(
                r#"{{"id": 1, "type": "FolderSummary",
                     "data": {{"folder": "docs", "summary": {data}}}}}"#
            ))
        };
        let own = summary(r#"{"state": "idle", "receiveOnlyTotalItems": 2}"#);
        assert_eq!(state.take(own), ["docs"]);
        let folder = &state.described()[0];
        assert_eq!((folder.status, folder.local), (Some(Status::Local), 2));
        let lists = Lists {
            local: ["a/b".to_owned()].into(),
            ..Lists::default()
        };
        let listed = |state: &State, place| {
            let folder = state.folder("docs").unwrap();
            state.listed(folder, &lists, &asked(place, true))
        };
        assert_eq!(listed(&state, "a"), Some(Status::Local));
        assert_eq!(listed(&state, "c"), None);
        let stops = r#"{"id": 1, "type": "StateChanged", "data": {"folder": "docs", "to": "error", "error": "gone"}}"#;
        assert_eq!(state.take(event(stops)), ["docs"]);
        assert_eq!(listed(&state, "c"), Some(Status::Error));
        assert_eq!(state.described()[0].errors, ["gone"]);
        let _ = state.take(summary(r#"{"state": "error", "error": "marker missing"}"#));
        assert_eq!(state.described()[0].errors, ["marker missing"]);
        let alone =
            r#"{"folders": [{"id": "docs", "path": "/none", "devices": [{"deviceID": "ME"}]}]}"#;
        let alone = State::new(serde_json::from_str(alone).unwrap(), "ME", Vec::new());
        assert_eq!(alone.described()[0].status, Some(Status::Local));
    }

    #[test]
    fn a_late_answer_does_not_undo_what_was_told_meanwhile() {
        let mut state = state();
        let _ = state.take(completion("NAS", 1));
        state.count("docs", "NAS", 0, 0);
        assert_eq!(state.folder("docs").unwrap().devices[0].needs, Some(1));
        state.count("docs", "NAS", 1, 0);
        assert_eq!(state.described()[0].status, Some(Status::Synced));
        let again = |connected| {
            let mut again = State::new(serde_json::from_str(CONFIG).unwrap(), "ME", connected);
            again.remember(&state);
            again.described()[0].status
        };
        assert_eq!(again(vec!["NAS".to_owned()]), Some(Status::Synced));
        assert_eq!(again(Vec::new()), None, "it is away");
    }
}
