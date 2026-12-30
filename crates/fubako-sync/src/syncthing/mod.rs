//! Syncthing, as it runs for this user.

mod api;
mod discover;
mod http;
mod state;
mod tls;
mod wire;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::channel::mpsc::{Sender, channel};
use futures::future::BoxFuture;
use futures::stream::{self, BoxStream};
use futures::{FutureExt as _, SinkExt as _, StreamExt as _, TryStreamExt as _};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::{Answer, Asked, Error, Folder, News, Provider};
use api::{MOST_LISTED, Server};
use http::Endpoint;
use state::{Lists, Peer, State};
use wire::Event;

const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MOST: Duration = Duration::from_secs(60);
/// How long changes of a folder are gathered before they are told.
const GATHER: Duration = Duration::from_secs(1);
/// Syncthing is left alone this many times as long as its last lists took.
const REST: u32 = 5;
/// How long it may take to find out where the folders really are.
const PATIENCE: Duration = Duration::from_secs(5);
/// How many files are asked for at once.
const AT_ONCE: usize = 6;

/// The lists of a folder. Whoever wants them first fetches them for the others.
type Cell = Arc<tokio::sync::OnceCell<Arc<Lists>>>;

#[derive(Debug, Default)]
struct Known {
    server: Option<Server>,
    state: State,
    lists: HashMap<String, Cell>,
    /// The folders whose devices were all asked how many files they need since the last change.
    counted: HashMap<String, Arc<tokio::sync::OnceCell<()>>>,
    /// How long it took to find out what is outstanding in a folder.
    took: HashMap<String, Duration>,
}

#[derive(Debug, Clone)]
pub struct Syncthing {
    configs: Vec<PathBuf>,
    known: Arc<Mutex<Known>>,
    /// Told when an answer changed what is known of the folders.
    counted: Arc<Notify>,
}

impl Default for Syncthing {
    fn default() -> Self {
        Self::with_config(discover::candidates(|name| std::env::var(name).ok()))
    }
}

impl Syncthing {
    /// Finds out where Syncthing is from the first of these files that is its configuration.
    pub fn with_config(configs: Vec<PathBuf>) -> Self {
        Self {
            configs,
            known: Arc::default(),
            counted: Arc::default(),
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn server(&self) -> Result<Server, Error> {
        let gone = || Error::Closed("Syncthing does not run".to_owned());
        self.known().server.clone().ok_or_else(gone)
    }

    fn folders(&self) -> Arc<[Folder]> {
        self.known().state.described().into()
    }

    async fn follow(self, mut news: Sender<News>) {
        let mut failures = 0;
        while !news.is_closed() {
            let Some(local) = discover::discover_in(&self.configs) else {
                tokio::time::sleep(RETRY_MOST).await;
                continue;
            };
            let Ok(endpoint) = Endpoint::parse(&local.url) else {
                return;
            };
            let server = Server::new(endpoint, &local.api_key, local.cert_sha256.as_deref());
            let Err(error) = self.session(&server, &mut news, &mut failures).await else {
                continue;
            };
            tracing::info!(%error, "Syncthing");
            *self.known() = Known::default();
            let _ = news.send(News::Folders(Arc::default())).await;
            let wait = RETRY_FIRST.saturating_mul(2_u32.saturating_pow(failures));
            failures += 1;
            tokio::time::sleep(wait.min(RETRY_MOST)).await;
        }
    }

    /// Goes on until Syncthing is gone (`Err`), or until everything has to be read again, as after
    /// a change of its configuration.
    async fn session(
        &self,
        server: &Server,
        news: &mut Sender<News>,
        failures: &mut u32,
    ) -> Result<(), Error> {
        let mut since = server.last_event().await?;
        let mut state = snapshot(server).await?;
        *failures = 0;
        let mut changed: BTreeSet<String> = {
            let mut known = self.known();
            state.remember(&known.state);
            *known = Known {
                server: Some(server.clone()),
                state,
                took: std::mem::take(&mut known.took),
                ..Known::default()
            };
            let folders = known.state.folders.iter();
            folders.map(|folder| folder.id().to_owned()).collect()
        };
        let mut told = self.folders();
        let _ = news.send(News::Folders(told.clone())).await;
        let mut due: HashMap<String, Instant> = HashMap::new();
        let mut events = Box::pin(server.events(since));
        loop {
            for folder in std::mem::take(&mut changed) {
                let took = self.known().took.get(&folder).copied();
                let wait = GATHER.max(took.unwrap_or_default() * REST);
                due.entry(folder).or_insert_with(|| Instant::now() + wait);
            }
            let next = due.values().min().copied();
            let next = next.unwrap_or_else(|| Instant::now() + RETRY_MOST);
            tokio::select! {
                got = &mut events => {
                    for (id, event) in got? {
                        if id != since + 1 {
                            tracing::debug!("events of Syncthing were missed");
                            tokio::time::sleep(RETRY_FIRST).await;
                            return Ok(());
                        }
                        since = id;
                        if matches!(event, Event::Config) {
                            return Ok(());
                        }
                        changed.extend(self.known().state.take(event));
                    }
                    events.set(server.events(since));
                }
                () = self.counted.notified() => {}
                () = tokio::time::sleep_until(next) => {
                    let now = Instant::now();
                    for (folder, _) in due.extract_if(|_, due| *due <= now) {
                        {
                            let mut known = self.known();
                            known.lists.remove(&folder);
                            known.counted.remove(&folder);
                        }
                        let _ = news.send(News::Changed(folder)).await;
                    }
                }
            }
            let now = self.folders();
            if now != told {
                told = now;
                let _ = news.send(News::Folders(told.clone())).await;
            }
        }
    }

    /// What is outstanding in a folder.
    async fn lists(&self, server: &Server, folder: &str) -> Result<Arc<Lists>, Error> {
        let cell: Cell = self
            .known()
            .lists
            .entry(folder.to_owned())
            .or_default()
            .clone();
        let fetch = async {
            let start = Instant::now();
            let lists = self.fetch(server, folder).await;
            let took = start.elapsed();
            self.known().took.insert(folder.to_owned(), took);
            lists.map(Arc::new)
        };
        cell.get_or_try_init(|| fetch).await.cloned()
    }

    async fn fetch(&self, server: &Server, folder: &str) -> Result<Lists, Error> {
        let mut lists = Lists::default();
        let shared = self.known().state.folder(folder).cloned();
        let Some(shared) = shared.filter(|shared| !shared.is_paused()) else {
            return Ok(lists);
        };
        if shared.summary.need_total_items > 0 {
            let need = server.need(folder).await?;
            let moving = need
                .progress
                .into_iter()
                .flatten()
                .map(|it| (it.name, true));
            let rest = need.queued.into_iter().chain(need.rest).flatten();
            lists.here = rest.map(|it| (it.name, false)).chain(moving).collect();
            lists.here_goes_on = lists.here.len() >= MOST_LISTED;
        }
        if shared.summary.receive_only_total_items > 0 {
            (lists.local, lists.local_goes_on) = names(server.local_changes(folder).await?);
        }
        let mut in_need = Vec::new();
        for device in &shared.devices {
            if self.count(server, folder, device).await? > 0 {
                in_need.push(&device.id);
            }
        }
        // Nothing is outstanding once any device has it all.
        if in_need.len() == shared.devices.len() {
            let mut missed = Vec::new();
            for device in in_need {
                missed.push(names(server.remote_need(folder, device).await?));
            }
            lists.missed(&missed);
        }
        Ok(lists)
    }

    /// Asks how many files a device needs.
    async fn count(&self, server: &Server, folder: &str, device: &Peer) -> Result<u64, Error> {
        let needs = server.completion(folder, &device.id).await?.needs();
        let mut known = self.known();
        known.state.count(folder, &device.id, device.told, needs);
        self.counted.notify_one();
        Ok(needs)
    }

    /// Finds out about a folder as a whole. Syncthing tells nothing of devices that are away, so
    /// they are all asked after every change.
    async fn look_at(&self, server: &Server, folder: &str) -> Result<(), Error> {
        let cell = {
            let mut known = self.known();
            if known.lists.get(folder).is_some_and(|it| it.initialized()) {
                return Ok(());
            }
            known.counted.entry(folder.to_owned()).or_default().clone()
        };
        let ask = async {
            let start = Instant::now();
            let shared = self.known().state.folder(folder).cloned();
            let shared = shared.filter(|shared| !shared.is_paused());
            for device in shared.iter().flat_map(|shared| &shared.devices) {
                self.count(server, folder, device).await?;
            }
            let took = start.elapsed();
            self.known().took.insert(folder.to_owned(), took);
            Ok(())
        };
        cell.get_or_try_init(|| ask).await.copied()
    }

    async fn look(self, id: String, files: Vec<Asked>) -> Result<Vec<Answer>, Error> {
        let server = self.server()?;
        let lists = if files.iter().all(|asked| asked.place.is_empty()) {
            self.look_at(&server, &id).await?;
            Arc::default()
        } else {
            self.lists(&server, &id).await?
        };
        let (state, server) = (self.known().state.clone(), &server);
        let Some(folder) = state.folder(&id) else {
            return Ok(vec![Ok(None); files.len()]);
        };
        let whole = state.described().into_iter().find(|it| it.id == id);
        let whole = whole.and_then(|it| it.status);
        let (state, lists) = (&state, &*lists);
        let answers = files.into_iter().map(|asked| async move {
            if asked.place.is_empty() {
                return Ok(whole);
            }
            if is_internal(&asked.place) {
                return Ok(None);
            }
            if let Some(status) = state.listed(folder, lists, &asked) {
                return Ok(Some(status));
            }
            let file = server.file(folder.id(), &asked.place).await?;
            Ok(state.looked_up(folder, lists, &asked, file.as_ref()))
        });
        Ok(stream::iter(answers).buffered(AT_ONCE).collect().await)
    }
}

/// The names in an answer, and whether there are more.
fn names(files: wire::Files) -> (BTreeSet<String>, bool) {
    let names = files.files.into_iter().flatten();
    let names: BTreeSet<_> = names.map(|it| it.name).collect();
    let goes_on = names.len() >= MOST_LISTED;
    (names, goes_on)
}

/// Where the folders really are, or as they are configured if a dead server keeps it from being
/// found out. A thread of its own does not hold up the end of the program.
async fn real_paths(paths: Vec<String>) -> Vec<PathBuf> {
    let plain = paths.iter().map(|path| state::full_path(path)).collect();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(paths.iter().map(|path| state::real_path(path)).collect());
    });
    let found = tokio::time::timeout(PATIENCE, receiver).await;
    found.ok().and_then(Result::ok).unwrap_or(plain)
}

/// Files Syncthing keeps for itself.
fn is_internal(place: &str) -> bool {
    let name = place.rsplit('/').next().unwrap_or(place);
    let top = matches!(place, ".stfolder" | ".stversions" | ".stignore");
    let half_done = name.starts_with(".syncthing.") || name.starts_with("~syncthing~");
    let within = |folder: &str| place.starts_with(folder);
    top || half_done || within(".stversions/") || within(".stfolder/")
}

async fn snapshot(server: &Server) -> Result<State, Error> {
    let my_id = server.my_id().await?;
    let config = server.config().await?;
    let mut state = State::new(config, &my_id, server.connected().await?);
    let real = real_paths(state.paths()).await;
    state.place(real);
    let known = state.folders.iter().filter(|folder| !folder.is_paused());
    let known: Vec<String> = known.map(|folder| folder.id().to_owned()).collect();
    let summaries = known.into_iter().map(|folder| async move {
        let summary = match server.summary(&folder).await {
            // It was paused or removed meanwhile.
            Err(Error::Status { status: 404, .. }) => return Ok(None),
            summary => summary?,
        };
        let errors = if summary.pull_errors > 0 {
            server.errors(&folder).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(Some((folder, summary, errors)))
    });
    let summaries: Vec<Option<_>> = stream::iter(summaries)
        .buffer_unordered(AT_ONCE)
        .try_collect()
        .await?;
    for (folder, summary, errors) in summaries.into_iter().flatten() {
        if let Some(shared) = state.folder_mut(&folder) {
            (shared.summary, shared.errors) = (summary, errors);
        }
    }
    Ok(state)
}

impl Provider for Syncthing {
    fn news(&self) -> BoxStream<'static, News> {
        let (sender, news) = channel(16);
        let follow = self.clone().follow(sender).into_stream();
        stream::select(news, follow.filter_map(|()| async { None })).boxed()
    }

    fn statuses(&self, folder: String, files: Vec<Asked>) -> BoxFuture<'static, Vec<Answer>> {
        let (this, count) = (self.clone(), files.len());
        async move {
            let answers = this.look(folder, files).await;
            answers.unwrap_or_else(|error| {
                tracing::debug!(%error, "no status from Syncthing");
                vec![Err(error); count]
            })
        }
        .boxed()
    }

    fn rescan(
        &self,
        folder: String,
        place: Option<String>,
    ) -> BoxFuture<'static, Result<(), Error>> {
        let this = self.clone();
        async move { this.server()?.rescan(&folder, place.as_deref()).await }.boxed()
    }

    fn pause(&self, folder: String, paused: bool) -> BoxFuture<'static, Result<(), Error>> {
        let this = self.clone();
        async move { this.server()?.pause(&folder, paused).await }.boxed()
    }

    fn page(&self) -> Option<String> {
        self.known().server.as_ref().map(Server::page)
    }
}
