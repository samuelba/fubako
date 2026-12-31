//! File operations as the window sees them: each runs on a thread of its own, tells how far it
//! is, and waits for the answers to its questions.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc as sync;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use fubako_core::Location;
use fubako_core::ops::{
    self, Answer, Change, Choice, Conflict, Dialog, Done, Progress, Remedy, Request, Trouble,
};
use futures::channel::mpsc;
use futures::{Stream, StreamExt as _};
use gio::prelude::CancellableExt as _;

use super::archives::{self, Pack, Secret, Unpack};
use super::format;

pub type Id = u64;

/// The least time between two reports of progress.
const PAUSE: Duration = Duration::from_millis(100);
/// Operations done sooner than this are not shown.
pub const PATIENCE: Duration = Duration::from_millis(600);

/// Answers a question; dropping it cancels the operation.
#[derive(Debug, Clone)]
pub struct Reply<T>(sync::Sender<T>);

impl<T> Reply<T> {
    pub fn channel() -> (Self, sync::Receiver<T>) {
        let (sender, receiver) = sync::channel();
        (Self(sender), receiver)
    }

    pub fn send(self, answer: T) {
        // The operation may be gone already.
        let _ = self.0.send(answer);
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// It waits for other operations that move much data.
    Waiting,
    Progress(Progress),
    Conflict(Box<Conflict>, Reply<Answer>),
    Trouble(Trouble, Reply<Remedy>),
    /// An archive needs a password; the last one was wrong if it says so.
    Password(Location, bool, Reply<Option<Secret>>),
    Done(Done),
    /// It ended without saying how.
    Lost,
}

#[derive(Debug)]
pub enum Question {
    Conflict {
        conflict: Box<Conflict>,
        for_all: bool,
        reply: Reply<Answer>,
    },
    Trouble {
        trouble: Trouble,
        reply: Reply<Remedy>,
    },
    Password {
        archive: Location,
        wrong: bool,
        /// What was typed so far, and whether to show it.
        typed: Secret,
        shown: bool,
        reply: Reply<Option<Secret>>,
    },
}

/// What an operation does.
#[derive(Debug, Clone)]
pub enum Work {
    Files(Request),
    Pack(Pack),
    Unpack(Unpack),
}

impl From<Request> for Work {
    fn from(request: Request) -> Self {
        Self::Files(request)
    }
}

/// What an operation is for, which decides what follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Plain,
    /// Puts cut files down, which empties the clipboard.
    PasteCut,
    /// Makes something that is given its name next.
    Create,
    /// Makes an archive or takes one apart.
    Archive,
    Undo,
    Redo,
}

#[derive(Debug)]
pub struct Job {
    pub id: Id,
    pub title: String,
    pub purpose: Purpose,
    pub started: Instant,
    /// It takes long enough to be told about.
    pub shown: bool,
    pub waiting: bool,
    pub progress: Progress,
    pub question: Option<Question>,
    pub cancelled: bool,
    /// What it moves, if that was cut.
    pub cut: Vec<Location>,
    uses: Vec<Location>,
    pace: Pace,
    cancellable: gio::Cancellable,
}

/// How fast it goes, evened out over the last seconds.
#[derive(Debug, Default)]
struct Pace {
    last: Option<(Instant, u64)>,
    /// Bytes a second.
    rate: f64,
}

impl Pace {
    #[allow(clippy::cast_precision_loss)] // it is an estimate
    fn update(&mut self, now: Instant, bytes: u64) {
        let Some((then, before)) = self.last else {
            self.last = Some((now, bytes));
            return;
        };
        let seconds = now.duration_since(then).as_secs_f64();
        if seconds < 0.25 {
            return;
        }
        let rate = bytes.saturating_sub(before) as f64 / seconds;
        let weight = if self.rate == 0.0 {
            1.0
        } else {
            1.0 - (-seconds / 3.0).exp()
        };
        self.rate += (rate - self.rate) * weight;
        self.last = Some((now, bytes));
    }
}

impl Job {
    pub fn new(id: Id, work: &Work, purpose: Purpose) -> Self {
        Self {
            id,
            title: title(work),
            purpose,
            started: Instant::now(),
            shown: false,
            waiting: false,
            progress: Progress::default(),
            question: None,
            cancelled: false,
            cut: match work {
                Work::Files(Request::Move { files, .. } | Request::Trash(files))
                    if purpose == Purpose::PasteCut =>
                {
                    files.clone()
                }
                _ => Vec::new(),
            },
            uses: used(work),
            pace: Pace::default(),
            cancellable: gio::Cancellable::new(),
        }
    }

    /// Whether it works on files in `folder`.
    pub fn is_in(&self, folder: &Location) -> bool {
        let mut uses = self.uses.iter();
        uses.any(|it| it.is_within(folder) || folder.is_within(it))
    }

    /// Starts the operation.
    pub fn run(&self, work: Work, turns: &Turns) -> impl Stream<Item = Event> + use<> {
        let (sender, receiver) = mpsc::unbounded();
        let mut bridge = Bridge {
            sender,
            turns: turns.clone(),
            turn: None,
            told: None,
        };
        let cancellable = self.cancellable.clone();
        let spawned = std::thread::Builder::new()
            .name("fubako-operation".into())
            .stack_size(ops::STACK)
            .spawn(move || {
                let done = match work {
                    Work::Files(request) => ops::run(request, &mut bridge, &cancellable),
                    Work::Pack(pack) => archives::pack(&pack, &mut bridge, &cancellable),
                    Work::Unpack(unpack) => archives::unpack(&unpack, &mut bridge, &cancellable),
                };
                bridge.send(Event::Done(done));
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "no thread for a file operation");
        }
        receiver.chain(futures::stream::once(futures::future::ready(Event::Lost)))
    }

    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.cancellable.cancel();
        self.question = None;
    }

    pub fn advance(&mut self, progress: Progress) {
        self.waiting = false;
        self.pace.update(Instant::now(), progress.bytes);
        self.progress = progress;
    }

    /// The share that is done, once it is known how much there is.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // it is drawn a few hundred pixels wide
    pub fn share(&self) -> Option<f32> {
        let (files, bytes) = self.progress.total?;
        let share = |done: u64, all: u64| (all > 0).then_some((done as f64 / all as f64) as f32);
        let share = share(self.progress.bytes, bytes).or_else(|| share(self.progress.files, files));
        share.map(|share| share.clamp(0.0, 1.0))
    }

    /// What the job is doing, below its title.
    pub fn details(&self) -> String {
        if self.cancelled {
            return "Stopping…".to_owned();
        }
        if self.waiting {
            return "Waits for the others".to_owned();
        }
        let done = self.progress.bytes;
        let Some((files, bytes)) = self.progress.total else {
            return self.progress.name.clone();
        };
        if bytes == 0 {
            return format!("{} of {files}", self.progress.files.min(files));
        }
        let mut words = format!(
            "{} of {}",
            format::size(done.min(bytes)),
            format::size(bytes)
        );
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )] // it is an estimate, and never negative
        if self.pace.rate >= 1.0 {
            let left = (bytes.saturating_sub(done) as f64 / self.pace.rate) as u64;
            let rate = format::size(self.pace.rate as u64);
            words = format!("{words}, {rate}/s, {} left", format::duration(left));
        }
        words
    }
}

/// Lets operations that move much data go one after another, in the order they came.
#[derive(Debug, Clone, Default)]
pub struct Turns(Arc<(Mutex<VecDeque<u64>>, Condvar)>);

struct Turn {
    turns: Turns,
    ticket: u64,
}

impl Turns {
    fn waiting(&self) -> MutexGuard<'_, VecDeque<u64>> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn join(&self) -> Turn {
        static TICKETS: AtomicU64 = AtomicU64::new(0);
        let ticket = TICKETS.fetch_add(1, Ordering::Relaxed);
        self.waiting().push_back(ticket);
        Turn {
            turns: self.clone(),
            ticket,
        }
    }
}

impl Turn {
    fn is_up(&self) -> bool {
        self.turns.waiting().front() == Some(&self.ticket)
    }

    fn wait(&self, cancellable: &gio::Cancellable) {
        let mut waiting = self.turns.waiting();
        while waiting.front() != Some(&self.ticket) && !cancellable.is_cancelled() {
            // Cancelling does not wake anyone.
            let woken = self.turns.0.1.wait_timeout(waiting, PAUSE);
            waiting = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.turns.waiting().retain(|ticket| *ticket != self.ticket);
        self.turns.0.1.notify_all();
    }
}

/// Carries what an operation says to the window, and the answers back.
pub struct Bridge {
    sender: mpsc::UnboundedSender<Event>,
    turns: Turns,
    turn: Option<Turn>,
    told: Option<Instant>,
}

impl Bridge {
    fn send(&self, event: Event) {
        let _ = self.sender.unbounded_send(event);
    }

    /// Asks for the password of an archive; `None` leaves the archive be.
    pub fn password(&mut self, archive: &Location, wrong: bool) -> Option<Secret> {
        let (reply, answer) = Reply::channel();
        self.send(Event::Password(archive.clone(), wrong, reply));
        answer.recv().ok().flatten()
    }
}

impl Dialog for Bridge {
    fn progress(&mut self, progress: &Progress) {
        if self.told.is_none_or(|told| told.elapsed() >= PAUSE) {
            self.told = Some(Instant::now());
            self.send(Event::Progress(progress.clone()));
        }
    }

    fn conflict(&mut self, conflict: &Conflict) -> Answer {
        let (reply, answer) = Reply::channel();
        self.send(Event::Conflict(Box::new(conflict.clone()), reply));
        answer.recv().unwrap_or(Answer {
            choice: None,
            for_all: false,
        })
    }

    fn trouble(&mut self, trouble: &Trouble) -> Remedy {
        let (reply, answer) = Reply::channel();
        self.send(Event::Trouble(trouble.clone(), reply));
        answer.recv().unwrap_or(Remedy::Cancel)
    }

    fn wait_turn(&mut self, cancellable: &gio::Cancellable) {
        if self.turn.is_some() {
            return;
        }
        let turn = self.turns.join();
        if !turn.is_up() {
            self.send(Event::Waiting);
            turn.wait(cancellable);
        }
        self.turn = Some(turn);
    }
}

/// “a.txt”, or how many files there are.
pub fn named(files: &[Location]) -> String {
    match files {
        [only] => format!("“{}”", only.label()),
        _ => format::count(files.len(), "item"),
    }
}

/// The files and folders it reads or changes.
fn used(work: &Work) -> Vec<Location> {
    let with = |files: &[Location], into: &Location| {
        let into = std::iter::once(into.clone());
        files.iter().cloned().chain(into).collect()
    };
    let request = match work {
        Work::Files(request) => request,
        Work::Pack(pack) => return with(&pack.files, &pack.into),
        Work::Unpack(Unpack { archives, into }) => {
            // Each goes beside itself otherwise.
            return archives.iter().chain(into).cloned().collect();
        }
    };
    match request {
        Request::Copy { files, into }
        | Request::Move { files, into }
        | Request::Link { files, into } => with(files, into),
        Request::Duplicate(files)
        | Request::Trash(files)
        | Request::Delete(files)
        | Request::Revert(Change::Made(files)) => files.clone(),
        Request::Rename { file, .. } => vec![file.clone()],
        Request::RenameAll(files) => files.iter().map(|(file, _)| file.clone()).collect(),
        Request::CreateFolder { parent, .. } | Request::CreateFile { parent, .. } => {
            vec![parent.clone()]
        }
        Request::Restore(files) => files.iter().map(|(_, to)| Location::local(to)).collect(),
        Request::Revert(Change::Moved(pairs)) => {
            let both = pairs.iter().flat_map(|(from, to)| [from, to]);
            both.cloned().collect()
        }
        Request::Revert(Change::Trashed(items)) => {
            let places = items.iter().map(|item| Location::local(&item.original));
            places.collect()
        }
    }
}

fn title(work: &Work) -> String {
    let request = match work {
        Work::Files(request) => request,
        Work::Pack(pack) => return format!("Compressing {}", named(&pack.files)),
        Work::Unpack(unpack) => return format!("Extracting {}", named(&unpack.archives)),
    };
    match request {
        Request::Copy { files, into } => {
            format!("Copying {} to “{}”", named(files), into.label())
        }
        Request::Move { files, into } => {
            format!("Moving {} to “{}”", named(files), into.label())
        }
        Request::Duplicate(files) => format!("Duplicating {}", named(files)),
        Request::Link { files, .. } => format!("Linking {}", named(files)),
        Request::Rename { file, .. } => format!("Renaming “{}”", file.label()),
        Request::RenameAll(files) => format!("Renaming {}", format::count(files.len(), "item")),
        Request::CreateFolder { name, .. } | Request::CreateFile { name, .. } => {
            format!("Making “{name}”")
        }
        Request::Trash(files) => format!("Moving {} to the trash", named(files)),
        Request::Delete(files) => format!("Deleting {}", named(files)),
        Request::Restore(files) => {
            let files: Vec<Location> = files.iter().map(|(_, to)| Location::local(to)).collect();
            format!("Restoring {}", named(&files))
        }
        Request::Revert(Change::Moved(pairs)) => {
            let files: Vec<Location> = pairs.iter().map(|(from, _)| from.clone()).collect();
            format!("Moving {} back", named(&files))
        }
        Request::Revert(Change::Made(files)) => format!("Removing {} again", named(files)),
        Request::Revert(Change::Trashed(items)) => {
            let files: Vec<Location> = items
                .iter()
                .map(|item| Location::local(&item.original))
                .collect();
            format!("Taking {} out of the trash", named(&files))
        }
    }
}

/// How a choice is called on its button.
pub fn choice(choice: Choice) -> &'static str {
    match choice {
        Choice::Replace => "Replace",
        Choice::Merge => "Merge",
        Choice::KeepBoth => "Keep both",
        Choice::Skip => "Skip",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_wait_for_one_another_in_order() {
        let turns = Turns::default();
        let none = gio::Cancellable::new();
        let first = turns.join();
        let (second, third) = (turns.join(), turns.join());
        assert!(first.is_up() && !second.is_up());
        let cancelled = gio::Cancellable::new();
        cancelled.cancel();
        second.wait(&cancelled);
        drop(second);
        let waiter = std::thread::spawn(move || third.wait(&none));
        drop(first);
        waiter.join().unwrap();
    }

    #[test]
    fn the_pace_settles_on_the_speed() {
        let start = Instant::now();
        let mut pace = Pace::default();
        for second in 0..20_u64 {
            pace.update(start + Duration::from_secs(second), second * 1_000_000);
        }
        assert!((pace.rate - 1_000_000.0).abs() < 1.0, "{}", pace.rate);
    }

    #[test]
    fn a_job_tells_how_far_it_is() {
        let file = Location::local("/a/b.txt");
        let request = Request::Copy {
            files: vec![file],
            into: Location::local("/to"),
        };
        let mut job = Job::new(1, &request.into(), Purpose::Plain);
        assert_eq!(job.title, "Copying “b.txt” to “to”");
        assert_eq!(job.share(), None);
        job.advance(Progress {
            bytes: 250_000,
            total: Some((1, 1_000_000)),
            ..Progress::default()
        });
        assert_eq!(job.share(), Some(0.25));
        assert_eq!(job.details(), "250.0 kB of 1.0 MB");
        job.cancel();
        assert_eq!(job.details(), "Stopping…");
    }
}
