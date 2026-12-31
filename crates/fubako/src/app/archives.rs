//! Making and taking apart archives, as operations of the window.

use std::path::PathBuf;

use fubako_archive::{Error as Failure, New, Outcome, Watch};
use fubako_core::ops::{Change, Dialog as _, Done, Progress, Remedy, Trouble};
use fubako_core::{Error, Location};
use gio::prelude::CancellableExt as _;
use iced::widget::Id;

use super::jobs::Bridge;

/// A password, which is never written to a log.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret")
    }
}

pub fn password_field() -> Id {
    Id::new("password")
}

/// Puts files into a new archive.
#[derive(Debug, Clone)]
pub struct Pack {
    pub files: Vec<Location>,
    pub into: Location,
    pub stem: String,
    pub kind: New,
    pub password: Option<Secret>,
}

/// Unpacks archives, each beside itself if no folder is given.
#[derive(Debug, Clone)]
pub struct Unpack {
    pub archives: Vec<Location>,
    pub into: Option<Location>,
}

/// Hands on how far an archive is, as one of several.
struct Watcher<'a> {
    bridge: &'a mut Bridge,
    cancellable: &'a gio::Cancellable,
    files: u64,
    done: u64,
}

impl Watch for Watcher<'_> {
    fn progress(&mut self, progress: &fubako_archive::Progress) {
        self.bridge.progress(&Progress {
            name: progress.name.clone(),
            files: self.done,
            bytes: progress.bytes,
            total: progress.total.map(|bytes| (self.files, bytes)),
        });
    }

    fn is_cancelled(&self) -> bool {
        self.cancellable.is_cancelled()
    }
}

/// A path the archive can be read or written by, also if it is on a server.
fn path(location: &Location) -> Result<PathBuf, Failure> {
    let words = || Failure::Unsupported(location.scheme().to_owned());
    location.reachable_path().ok_or_else(words)
}

fn explained(failure: Failure) -> Error {
    match failure {
        Failure::NoSpace => Error::NoSpace,
        Failure::Cancelled => Error::Cancelled,
        Failure::Io(error) => error.into(),
        other => Error::Other(other.to_string()),
    }
}

/// What one archive came to.
enum Came {
    To(Outcome),
    /// It was given up, and the next is to be tried.
    Skipped,
    Stopped,
}

/// Does `work` until it succeeds or is given up. `Err` with a password error is left to it.
fn attempt(
    file: &Location,
    bridge: &mut Bridge,
    skip_all: &mut bool,
    mut work: impl FnMut(&mut Bridge) -> Result<Option<Outcome>, Failure>,
) -> Came {
    loop {
        let error = match work(bridge) {
            Ok(Some(outcome)) => return Came::To(outcome),
            Ok(None) => return Came::Skipped,
            Err(Failure::Cancelled) => return Came::Stopped,
            Err(error) => error,
        };
        if *skip_all {
            return Came::Skipped;
        }
        let trouble = Trouble {
            file: file.clone(),
            error: explained(error),
            untrashable: false,
        };
        match bridge.trouble(&trouble) {
            Remedy::Retry => {}
            Remedy::Cancel => return Came::Stopped,
            remedy => {
                *skip_all |= remedy == Remedy::SkipAll;
                return Came::Skipped;
            }
        }
    }
}

/// Files in a mount of GVfs go by the address the window knows them by.
fn located(path: PathBuf) -> Location {
    Location::of_file(&gio::File::for_path(path))
}

fn made(files: Vec<Location>, cancelled: bool, skipped: usize) -> Done {
    Done {
        change: (!files.is_empty()).then(|| Change::Made(files.clone())),
        select: files,
        cancelled,
        skipped,
        ..Done::default()
    }
}

pub fn pack(pack: &Pack, bridge: &mut Bridge, cancellable: &gio::Cancellable) -> Done {
    bridge.wait_turn(cancellable);
    let password = pack.password.as_ref().map(|secret| secret.0.as_str());
    let came = attempt(&pack.into, bridge, &mut false, |bridge| {
        let files: Vec<PathBuf> = pack.files.iter().map(path).collect::<Result<_, _>>()?;
        let mut watch = Watcher {
            bridge,
            cancellable,
            files: 1,
            done: 0,
        };
        let (into, stem) = (path(&pack.into)?, pack.stem.as_ref());
        fubako_archive::compress(&files, &into, stem, pack.kind, password, &mut watch).map(Some)
    });
    match came {
        Came::To(outcome) => made(vec![located(outcome.path)], false, outcome.skipped),
        Came::Skipped | Came::Stopped => made(Vec::new(), true, 0),
    }
}

pub fn unpack(unpack: &Unpack, bridge: &mut Bridge, cancellable: &gio::Cancellable) -> Done {
    bridge.wait_turn(cancellable);
    let (mut files, mut skipped, mut skip_all) = (Vec::new(), 0, false);
    // Several archives often have the same.
    let mut password: Option<Secret> = None;
    for (done, archive) in (0..).zip(&unpack.archives) {
        let into = unpack.into.clone().or_else(|| archive.parent());
        let Some(into) = into else {
            continue;
        };
        let mut asked = false;
        let came = attempt(archive, bridge, &mut skip_all, |bridge| {
            loop {
                let mut watch = Watcher {
                    bridge,
                    cancellable,
                    files: unpack.archives.len() as u64,
                    done,
                };
                let given = password.as_ref().map(|secret| secret.0.as_str());
                let result =
                    fubako_archive::extract(&path(archive)?, &path(&into)?, given, &mut watch);
                let Err(Failure::Password { wrong }) = result else {
                    return result.map(Some);
                };
                // That of the archive before was only a guess.
                password = bridge.password(archive, wrong && asked);
                asked = true;
                if password.is_none() {
                    return Ok(None);
                }
            }
        });
        match came {
            Came::To(outcome) => {
                files.push(located(outcome.path));
                skipped += outcome.skipped;
            }
            Came::Skipped => {}
            Came::Stopped => return made(files, true, skipped),
        }
    }
    made(files, false, skipped)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use futures::StreamExt as _;

    use super::super::jobs::{Event, Job, Purpose, Turns, Work};
    use super::*;

    /// Runs an operation, with `answer` for its questions.
    async fn run(work: Work, mut answer: impl FnMut(Event)) -> Done {
        let job = Job::new(1, &work, Purpose::Archive);
        let mut events = Box::pin(job.run(work, &Turns::default()));
        while let Some(event) = events.next().await {
            match event {
                Event::Done(done) => return done,
                Event::Lost => break,
                event => answer(event),
            }
        }
        panic!("it was lost");
    }

    fn pack_of(folder: &std::path::Path, password: Option<&str>) -> Pack {
        let file = folder.join("a.txt");
        fs::write(&file, "hello").unwrap();
        Pack {
            files: vec![Location::local(file)],
            into: Location::local(folder),
            stem: "a".to_owned(),
            kind: New::Zip,
            password: password.map(|it| Secret(it.to_owned())),
        }
    }

    #[tokio::test]
    async fn a_password_is_asked_for_until_it_is_right() {
        let folder = tempfile::tempdir().unwrap();
        let pack = pack_of(folder.path(), Some("open"));
        let packed = run(Work::Pack(pack), |_| {}).await;
        let archive = Location::local(folder.path().join("a.zip"));
        assert_eq!(packed.select, std::slice::from_ref(&archive));
        assert_eq!(packed.change, Some(Change::Made(vec![archive.clone()])));

        let into = folder.path().join("into");
        fs::create_dir(&into).unwrap();
        let work = Work::Unpack(Unpack {
            archives: vec![archive.clone(), archive.clone()],
            into: Some(Location::local(&into)),
        });
        let mut asked = Vec::new();
        let mut answers = ["no", "open"].into_iter();
        let done = run(work.clone(), |event| {
            if let Event::Password(_, wrong, reply) = event {
                asked.push(wrong);
                reply.send(answers.next().map(|it| Secret(it.to_owned())));
            }
        })
        .await;
        assert_eq!(asked, [false, true], "the second archive has the same");
        assert_eq!(done.select.len(), 2);
        assert_eq!(fs::read_to_string(into.join("a.txt")).unwrap(), "hello");

        let left = run(work, |event| {
            if let Event::Password(_, _, reply) = event {
                reply.send(None);
            }
        })
        .await;
        assert_eq!((left.change, left.cancelled), (None, false));
    }

    #[tokio::test]
    async fn a_damaged_archive_does_not_keep_the_others() {
        let folder = tempfile::tempdir().unwrap();
        let good = run(Work::Pack(pack_of(folder.path(), None)), |_| {}).await;
        let bad = Location::local(folder.path().join("bad.zip"));
        fs::write(bad.path().unwrap(), "nothing").unwrap();
        let work = Work::Unpack(Unpack {
            archives: vec![bad.clone(), good.select[0].clone()],
            into: None,
        });
        let mut troubles = Vec::new();
        let done = run(work, |event| {
            if let Event::Trouble(trouble, reply) = event {
                troubles.push(trouble.file);
                reply.send(Remedy::Skip);
            }
        })
        .await;
        assert_eq!(troubles, [bad]);
        let copy = folder.path().join("a (2).txt");
        assert_eq!(done.select, [Location::local(copy)]);
    }

    #[test]
    fn a_password_stays_out_of_logs() {
        let secret = Secret("hunter2".to_owned());
        assert!(!format!("{secret:?}").contains("hunter2"));
    }
}
