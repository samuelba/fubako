use std::sync::Mutex;

use fubako_sync::{Device, Error};
use fubako_ui::Palette;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use futures::stream::BoxStream;

use super::super::keys::Command;
use super::super::preview::demo;
use super::*;

/// A program that says `Synced` to all, and remembers what it was asked.
#[derive(Debug, Default)]
pub struct Fake {
    asked: Mutex<Vec<(String, Asked)>>,
    told: Mutex<Vec<String>>,
    /// It does nothing it is told.
    fails: bool,
    /// It has no answer for files with this name.
    odd: &'static str,
}

impl Fake {
    fn do_it(&self, what: String) -> BoxFuture<'static, Result<(), Error>> {
        self.told.lock().unwrap().push(what);
        let done = if self.fails {
            Err(Error::Closed("it is gone".to_owned()))
        } else {
            Ok(())
        };
        futures::future::ready(done).boxed()
    }

    fn places(&self) -> Vec<String> {
        let mut asked = std::mem::take(&mut *self.asked.lock().unwrap());
        asked.sort_by(|(a, one), (b, other)| (a, &one.place).cmp(&(b, &other.place)));
        let places = asked.into_iter();
        places
            .map(|(folder, asked)| format!("{folder}:{}", asked.place))
            .collect()
    }
}

impl Provider for Fake {
    fn news(&self) -> BoxStream<'static, News> {
        futures::stream::empty().boxed()
    }

    fn statuses(&self, folder: String, files: Vec<Asked>) -> BoxFuture<'static, Vec<Answer>> {
        let gone = || Error::Closed("it is gone".to_owned());
        let answer = |file: &Asked| {
            if file.place == self.odd && !file.place.is_empty() {
                Err(gone())
            } else {
                Ok(Some(Status::Synced))
            }
        };
        let answers = files.iter().map(answer).collect();
        let asked = files.into_iter().map(|file| (folder.clone(), file));
        self.asked.lock().unwrap().extend(asked);
        futures::future::ready(answers).boxed()
    }

    fn rescan(
        &self,
        folder: String,
        place: Option<String>,
    ) -> BoxFuture<'static, Result<(), Error>> {
        self.do_it(format!("scan {folder} {place:?}"))
    }

    fn pause(&self, folder: String, paused: bool) -> BoxFuture<'static, Result<(), Error>> {
        self.do_it(format!("pause {folder} {paused}"))
    }

    fn page(&self) -> Option<String> {
        None
    }
}

pub fn folder(id: &str, path: &Path) -> Folder {
    Folder {
        id: id.to_owned(),
        name: format!("The {id}"),
        path: path.to_owned(),
        status: Some(Status::Synced),
        percent: None,
        needs: 0,
        local: 0,
        errors: Vec::new(),
        devices: Vec::new(),
    }
}

fn wanted(path: &Path) -> Wanted {
    Wanted {
        location: Location::local(path),
        path: path.to_owned(),
        is_folder: path.is_dir(),
        is_link: path.is_symlink(),
        stamp: Some(Stamp::default()),
    }
}

fn spot(folder: &str, place: &str) -> Spot {
    Spot {
        folder: folder.to_owned(),
        place: place.to_owned(),
    }
}

/// A synced folder that another one is in, and a link to it from outside.
fn tree() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("sync/inner")).unwrap();
    std::fs::create_dir_all(root.join("sync2")).unwrap();
    std::fs::write(root.join("sync/a.txt"), "a").unwrap();
    std::os::unix::fs::symlink(root.join("sync"), root.join("link")).unwrap();
    std::os::unix::fs::symlink(root.join("sync2"), root.join("sync/away")).unwrap();
    (folder, root)
}

#[test]
fn files_are_found_among_the_synced_folders() {
    let (_keep, root) = tree();
    let folders = [
        folder("outer", &root.join("sync")),
        folder("inner", &root.join("sync/inner")),
    ];
    let place = |path: &str| locate(&folders, &[wanted(&root.join(path))]).remove(0);
    assert_eq!(place("sync/a.txt"), Some(spot("outer", "a.txt")));
    assert_eq!(place("sync"), Some(spot("outer", "")));
    assert_eq!(place("sync/inner"), Some(spot("inner", "")));
    assert_eq!(place("sync/inner/b"), Some(spot("inner", "b")));
    assert_eq!(place("link"), Some(spot("outer", "")), "a link leads there");
    assert_eq!(place("link/a.txt"), Some(spot("outer", "a.txt")));
    assert_eq!(
        place("sync/away"),
        Some(spot("outer", "away")),
        "itself is synced"
    );
    assert_eq!(place("sync2"), None, "a name that begins alike");
    assert_eq!(place("gone/x"), None);
}

/// Files the way the views ask for them, until all is known.
async fn settle(sync: &mut Sync, fake: &Arc<Fake>, files: &[Wanted]) -> Vec<String> {
    let before = sync.questions;
    let _ = sync.fetch(files.iter().cloned());
    if sync.questions > before {
        let question = sync.questions;
        let of_question = |file: &&Wanted| sync.files[&file.location].asked == Some(question);
        let asked: Vec<_> = files.iter().filter(of_question).cloned().collect();
        let found = ask(fake.clone(), sync.folders.clone(), asked).await;
        let _ = sync.found(question, found);
    }
    fake.places()
}

fn synced(folders: Vec<Folder>) -> (Sync, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    let mut sync = Sync {
        provider: Some(fake.clone()),
        ..Sync::default()
    };
    sync.news(News::Folders(folders.into()));
    (sync, fake)
}

#[tokio::test]
async fn files_are_asked_about_once_until_something_changes() {
    let (_keep, root) = tree();
    let (one, two) = (root.join("sync/a.txt"), root.join("sync2/b"));
    let files = [wanted(&one), wanted(&two), wanted(&root.join("sync"))];
    let folders = vec![
        folder("one", &root.join("sync")),
        folder("two", &root.join("sync2")),
    ];
    let (mut sync, fake) = synced(folders.clone());
    let asked = settle(&mut sync, &fake, &files).await;
    assert_eq!(asked, ["one:", "one:a.txt", "two:b"]);
    assert_eq!(sync.status(&Location::local(&one)), Some(Status::Synced));
    assert!(settle(&mut sync, &fake, &files).await.is_empty());

    sync.news(News::Changed("two".to_owned()));
    let known = sync.status(&Location::local(&two));
    assert_eq!(
        known,
        Some(Status::Synced),
        "it stays until there is an answer"
    );
    assert_eq!(settle(&mut sync, &fake, &files).await, ["two:b"]);

    let mut paused = folders.clone();
    paused[0].status = Some(Status::Paused);
    sync.news(News::Folders(paused.into()));
    let whole = sync.status(&Location::local(root.join("sync")));
    assert_eq!(whole, Some(Status::Paused), "told without asking");
    assert!(settle(&mut sync, &fake, &files).await.is_empty());

    sync.news(News::Folders(folders[..1].to_vec().into()));
    assert_eq!(
        settle(&mut sync, &fake, &files).await,
        ["one:", "one:a.txt"]
    );
    assert_eq!(sync.status(&Location::local(&two)), None);

    sync.news(News::Folders(Arc::default()));
    assert_eq!(
        sync.status(&Location::local(&one)),
        None,
        "it is not running"
    );
    assert!(settle(&mut sync, &fake, &files).await.is_empty());
}

#[tokio::test]
async fn what_changes_while_it_answers_is_asked_again() {
    let (_keep, root) = tree();
    let file = wanted(&root.join("sync/a.txt"));
    let (mut sync, fake) = synced(vec![folder("one", &root.join("sync"))]);
    let _ = sync.fetch([file.clone()].into_iter());
    let late = |status| Found {
        location: file.location.clone(),
        spot: Ok(Some(spot("one", "a.txt"))),
        status: Ok(Some(status)),
        is_new: false,
    };
    sync.news(News::Changed("one".to_owned()));
    let _ = sync.found(1, vec![late(Status::Waiting)]);
    assert_eq!(sync.status(&file.location), Some(Status::Waiting));
    let again = settle(&mut sync, &fake, std::slice::from_ref(&file)).await;
    assert_eq!(again, ["one:a.txt"]);
    let _ = sync.found(1, vec![late(Status::Error)]);
    assert_eq!(
        sync.status(&file.location),
        Some(Status::Synced),
        "too late"
    );
}

#[tokio::test]
async fn a_file_is_asked_about_again_when_it_changes_or_is_no_longer_new() {
    let (_keep, root) = tree();
    let mut file = [wanted(&root.join("sync/a.txt"))];
    let (mut sync, fake) = synced(vec![folder("one", &root.join("sync"))]);
    let place = file[0].location.clone();
    assert_eq!(settle(&mut sync, &fake, &file).await.len(), 1);
    assert!(sync.files[&place].again.is_some(), "it was just made");
    assert_eq!(settle(&mut sync, &fake, &file).await.len(), 0);
    sync.files.get_mut(&place).unwrap().again = Some(Instant::now());
    assert_eq!(settle(&mut sync, &fake, &file).await.len(), 1);
    file[0].stamp = Some((Some(1), Some(2)));
    assert_eq!(settle(&mut sync, &fake, &file).await.len(), 1);
    assert_eq!(settle(&mut sync, &fake, &file).await.len(), 0);
}

#[test]
fn files_are_described_as_they_are_on_the_disk() {
    let (_keep, root) = tree();
    let path = root.join("sync/a.txt");
    let old = std::time::UNIX_EPOCH + Duration::from_secs(1_000);
    let copy = std::fs::File::options().write(true).open(&path).unwrap();
    copy.set_modified(old).unwrap();
    let it = describe(&wanted(&path), &spot("one", "a.txt"));
    assert_eq!((it.size, it.modified), (Some(1), Some(1_000)));
    assert!(it.is_new, "it was copied just now, with its old time");
    let link = describe(&wanted(&root.join("sync/away")), &spot("one", "away"));
    assert_eq!((link.is_folder, link.size), (false, None));
    let gone = describe(&wanted(&root.join("sync/gone")), &spot("one", "gone"));
    assert!(!gone.is_new);
}

#[tokio::test]
async fn a_failed_question_keeps_what_was_known_and_is_asked_again_later() {
    let (_keep, root) = tree();
    std::fs::write(root.join("sync/b.txt"), "b").unwrap();
    let files = [
        wanted(&root.join("sync/a.txt")),
        wanted(&root.join("sync/b.txt")),
    ];
    let (mut sync, fake) = synced(vec![folder("one", &root.join("sync"))]);
    let _ = settle(&mut sync, &fake, &files).await;
    let fake = Arc::new(Fake {
        odd: "a.txt",
        ..Fake::default()
    });
    sync.provider = Some(fake.clone());
    let odd = files[0].location.clone();
    for failures in 1..=2 {
        sync.news(News::Changed("one".to_owned()));
        let asked = settle(&mut sync, &fake, &files).await;
        assert!(asked.contains(&"one:a.txt".to_owned()));
        assert_eq!(sync.status(&odd), Some(Status::Synced), "as last known");
        assert_eq!(sync.files[&odd].failures, failures);
        assert!(
            settle(&mut sync, &fake, &files).await.is_empty(),
            "it waits"
        );
    }
    let fine = Arc::new(Fake::default());
    sync.provider = Some(fine.clone());
    sync.files.get_mut(&odd).unwrap().again = Some(Instant::now());
    assert_eq!(settle(&mut sync, &fine, &files).await, ["one:a.txt"]);
    assert_eq!(sync.files[&odd].failures, 0);
}

#[tokio::test]
async fn a_folder_in_one_pane_that_the_other_shows_is_asked_about_once() {
    let (_keep, root) = tree();
    let (mut sync, fake) = synced(vec![folder("one", &root.join("sync"))]);
    let entry = Wanted {
        stamp: Some((Some(1), None)),
        ..wanted(&root.join("sync"))
    };
    let shown = Wanted::folder(&entry.location).unwrap();
    let panes = [entry, shown];
    for _ in 0..3 {
        let _ = settle(&mut sync, &fake, &panes).await;
    }
    assert_eq!(sync.questions, 1);
    let panes = [panes[1].clone(), panes[0].clone()];
    for _ in 0..3 {
        let _ = settle(&mut sync, &fake, &panes).await;
    }
    assert_eq!(sync.questions, 1);
}

#[tokio::test]
async fn it_wakes_up_for_each_file_that_waits() {
    let (mut sync, _) = synced(vec![folder("one", Path::new("/srv/one"))]);
    let now = Instant::now();
    let (soon, later) = (now + Duration::from_secs(5), now + Duration::from_secs(9));
    for (name, again) in [("a", later), ("b", soon), ("c", now)] {
        let file = File {
            again: Some(again),
            ..File::default()
        };
        sync.files.insert(Location::local(name), file);
    }
    let _ = sync.wake();
    assert_eq!(sync.wakes, Some(soon));
    let _ = sync.wake();
    assert_eq!(sync.wakes, Some(soon), "one timer is enough");
    sync.files.remove(&Location::local("b"));
    sync.wakes = Some(now);
    let _ = sync.wake();
    assert_eq!(sync.wakes, Some(later));
}

#[tokio::test]
async fn few_questions_wait_at_once_and_what_is_out_of_sight_is_let_go() {
    let (mut sync, _) = synced(vec![folder("one", Path::new("/srv/one"))]);
    let file = |number: usize| wanted(Path::new(&format!("/srv/one/{number}")));
    for number in 0..10 {
        let _ = sync.fetch(std::iter::once(file(number)));
    }
    assert_eq!(sync.running, AT_ONCE);
    let _ = sync.fetch((0..MOST_KEPT).map(file));
    let _ = sync.fetch((MOST_KEPT..MOST_KEPT + 5).map(file));
    assert_eq!(sync.files.len(), 5);
}

/// The demo folder in a synced one, with each status among its files.
pub fn syncing(palette: Palette) -> App {
    const ALL: [Status; 7] = [
        Status::Synced,
        Status::Syncing,
        Status::Waiting,
        Status::Error,
        Status::Paused,
        Status::Ignored,
        Status::Local,
    ];
    syncing_as(palette, &ALL)
}

/// The files have these states, one after another and again from the first.
pub fn syncing_as(palette: Palette, states: &[Status]) -> App {
    let mut app = demo(palette);
    let mut srv = folder("srv", Path::new("/srv"));
    srv.name = "Documents".to_owned();
    (srv.status, srv.percent, srv.needs) = (Some(Status::Syncing), Some(64), 12);
    srv.errors = vec!["documents/old backup: permission denied".to_owned()];
    srv.devices = [
        ("nas", true, Some(0)),
        ("laptop", true, Some(3)),
        ("phone", false, None),
    ]
    .map(|(name, connected, needs)| Device {
        name: name.to_owned(),
        connected,
        needs,
    })
    .into();
    let _ = app.update(Message::Sync(Event::Ready(Arc::new(Fake::default()))));
    let _ = app.update(Message::Sync(Event::News(News::Folders([srv].into()))));
    let files = &app.tab().folder;
    let files = (0..files.len()).map(|position| &files.entry(position).location);
    let found = files
        .zip(states.iter().copied().cycle())
        .map(|(location, status)| Found {
            location: location.clone(),
            spot: Ok(Some(spot(
                "srv",
                &format!("documents/{}", location.label()),
            ))),
            status: Ok(Some(status)),
            is_new: false,
        });
    let here = Found {
        location: app.tab().location().clone(),
        spot: Ok(Some(spot("srv", "documents"))),
        status: Ok(Some(Status::Syncing)),
        is_new: false,
    };
    let found = found.chain([here]).collect();
    let question = app.sync.questions;
    let _ = app.update(Message::Sync(Event::Found(question, found)));
    app
}

#[tokio::test]
async fn the_menu_acts_on_the_folder_that_is_synced() {
    let mut app = syncing(Palette::DARK);
    let here = app.tab().location().clone();
    let place = app.synced(&here).unwrap();
    assert_eq!(
        (place.folder.id.as_str(), &*place.spot.place),
        ("srv", "documents")
    );
    let fake = Arc::new(Fake {
        fails: true,
        ..Fake::default()
    });
    app.sync.provider = Some(fake.clone());
    let _ = app.update(Message::Sync(Event::Rescan(spot("srv", "documents"))));
    assert!(app.toast.as_ref().unwrap().text.contains("“documents”"));
    let _ = app.update(Message::Sync(Event::Rescan(spot("srv", ""))));
    assert!(app.toast.as_ref().unwrap().text.contains("“Documents”"));
    let _ = app.update(Message::Sync(Event::Pause("srv".to_owned(), true)));
    assert_eq!(
        *fake.told.lock().unwrap(),
        [
            "scan srv Some(\"documents\")",
            "scan srv None",
            "pause srv true"
        ]
    );
    let failed = Event::Failed("Syncing could not be paused", "it is gone".to_owned());
    let _ = app.update(Message::Sync(failed));
    assert!(
        app.toast
            .as_ref()
            .unwrap()
            .text
            .ends_with("paused: it is gone")
    );
}

#[tokio::test]
async fn badges_can_be_switched_off() {
    let mut app = syncing(Palette::DARK);
    let entry = app.tab().folder.entry(0).clone();
    assert!(app.sync_status(&entry).is_some() && app.sync_note(app.tab()).is_some());
    app.settings.sync = false;
    assert!(app.sync_status(&entry).is_none() && app.sync_note(app.tab()).is_none());
    let questions = app.sync.questions;
    let _ = app.command(Command::Home);
    assert_eq!(app.sync.questions, questions);
}

#[tokio::test]
async fn the_note_is_never_about_something_else_than_what_is_selected() {
    let mut app = syncing(Palette::DARK);
    app.tab_mut()
        .folder
        .pick(0, super::super::folder::Pick::Only);
    assert!(app.sync_note(app.tab()).is_some());
    let place = app.tab().folder.entry(0).location.clone();
    app.sync.files.get_mut(&place).unwrap().status = None;
    assert!(app.sync_note(app.tab()).is_none(), "not that of the folder");
}

#[test]
fn the_hint_tells_how_far_everyone_is() {
    let mut it = folder("a", Path::new("/a"));
    assert_eq!(view::details(&it), ["“The a” in Syncthing", "Up to date"]);
    (it.status, it.local) = (Some(Status::Local), 1);
    let lines = view::details(&it);
    assert_eq!(lines[1..], ["1 change only on this computer"]);
    it.local = 0;
    (it.status, it.percent, it.needs) = (Some(Status::Syncing), Some(7), 1);
    it.devices = vec![Device {
        name: "nas".to_owned(),
        connected: true,
        needs: Some(2),
    }];
    it.errors = vec!["bad\u{202e}name: why".to_owned(); 9];
    let lines = view::details(&it);
    assert_eq!(lines[1], "Syncing, 7 %, 1 change to come");
    assert_eq!(lines.len(), 6, "only the first errors");
    assert_eq!(lines[2], "bad\u{fffd}name: why");
    assert_eq!(lines[5], "nas: 2 changes to go");
}
