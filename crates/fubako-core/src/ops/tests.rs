use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use tempfile::TempDir;

use super::*;

/// Answers from a list, and notes what was asked.
#[derive(Default)]
struct Script {
    answers: VecDeque<Answer>,
    remedies: VecDeque<Remedy>,
    asked: Vec<String>,
    /// Cancels as soon as this many bytes are copied.
    cancel_at: Option<(u64, gio::Cancellable)>,
    /// Cancels as soon as this many files are done.
    cancel_after: Option<(u64, gio::Cancellable)>,
    last: Progress,
}

impl Dialog for Script {
    fn progress(&mut self, progress: &Progress) {
        if let Some((bytes, cancellable)) = &self.cancel_at
            && progress.bytes >= *bytes
        {
            cancellable.cancel();
        }
        if let Some((files, cancellable)) = &self.cancel_after
            && progress.files >= *files
        {
            cancellable.cancel();
        }
        self.last = progress.clone();
    }

    fn conflict(&mut self, conflict: &Conflict) -> Answer {
        self.asked.push(conflict.target.name.clone());
        self.answers.pop_front().expect("no conflict was expected")
    }

    fn trouble(&mut self, trouble: &Trouble) -> Remedy {
        self.asked
            .push(format!("{}: {}", trouble.file.label(), trouble.error));
        self.remedies.pop_front().unwrap_or(Remedy::Skip)
    }
}

/// Merges folders and skips files. In which order it is asked is up to the disk.
#[derive(Default)]
struct Merging {
    asked: usize,
}

impl Dialog for Merging {
    fn progress(&mut self, _: &Progress) {}

    fn conflict(&mut self, conflict: &Conflict) -> Answer {
        self.asked += 1;
        let folder = conflict.source.is_folder();
        answer(if folder { Choice::Merge } else { Choice::Skip })
    }

    fn trouble(&mut self, _: &Trouble) -> Remedy {
        Remedy::Cancel
    }
}

fn answer(choice: Choice) -> Answer {
    Answer {
        choice: Some(choice),
        for_all: false,
    }
}

fn answering(answers: impl Into<VecDeque<Answer>>) -> Script {
    Script {
        answers: answers.into(),
        ..Script::default()
    }
}

fn carry_out(request: Request, script: &mut Script) -> Done {
    run(request, script, &gio::Cancellable::new())
}

/// Runs what must go through without a question.
fn smoothly(request: Request) -> Done {
    let mut script = Script::default();
    let done = carry_out(request, &mut script);
    assert_eq!(script.asked, Vec::<String>::new());
    assert!(!done.cancelled && done.skipped == 0);
    done
}

/// Makes files and folders, which end with a slash. Files hold their own path.
fn tree(paths: &[&str]) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    grow(folder.path(), paths);
    folder
}

fn grow(folder: &Path, paths: &[&str]) {
    for path in paths {
        let at = folder.join(path);
        if path.ends_with('/') {
            std::fs::create_dir_all(at).unwrap();
        } else {
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, path).unwrap();
        }
    }
}

/// Everything below `folder` as `path=content`, folders with a slash and links with an arrow.
fn seen(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut waiting = vec![folder.to_owned()];
    while let Some(at) = waiting.pop() {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(folder).unwrap().display().to_string();
            if path.is_symlink() {
                let target = path.read_link().unwrap();
                found.push(format!("{name}->{}", target.display()));
            } else if path.is_dir() {
                found.push(format!("{name}/"));
                waiting.push(path);
            } else {
                let content = std::fs::read(&path).unwrap();
                found.push(format!("{name}={}", String::from_utf8_lossy(&content)));
            }
        }
    }
    found.sort();
    found
}

fn at(folder: &TempDir, path: &str) -> Location {
    Location::local(folder.path().join(path))
}

fn copy(files: Vec<Location>, into: Location) -> Request {
    Request::Copy { files, into }
}

fn move_to(files: Vec<Location>, into: Location) -> Request {
    Request::Move { files, into }
}

/// A folder on another disk than the other temporary ones, where there is one.
fn elsewhere() -> Option<TempDir> {
    use std::os::unix::fs::MetadataExt as _;
    let there = tempfile::tempdir_in("/dev/shm").ok()?;
    let here = tempfile::tempdir().unwrap();
    let disk = |folder: &TempDir| folder.path().metadata().unwrap().dev();
    (disk(&there) != disk(&here)).then_some(there)
}

#[test]
fn folders_are_copied_whole_with_their_links_and_permissions() {
    let folder = tree(&["a/sub/x.txt", "a/run.sh", "a/empty/", "to/"]);
    let from = folder.path().join("a");
    symlink("/nonexistent", from.join("broken")).unwrap();
    symlink("sub", from.join("link")).unwrap();
    let mode = std::fs::Permissions::from_mode;
    std::fs::set_permissions(from.join("run.sh"), mode(0o750)).unwrap();
    std::fs::set_permissions(from.join("sub"), mode(0o555)).unwrap();
    let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    let file = std::fs::File::options()
        .write(true)
        .open(from.join("run.sh"));
    file.unwrap().set_modified(time).unwrap();

    let done = smoothly(copy(vec![at(&folder, "a")], at(&folder, "to")));
    let copied = folder.path().join("to/a");
    assert_eq!(seen(&copied), seen(&from));
    let run = copied.join("run.sh").metadata().unwrap();
    assert_eq!(run.permissions().mode() & 0o777, 0o750);
    assert_eq!(run.modified().unwrap(), time);
    let sub = copied.join("sub").metadata().unwrap();
    assert_eq!(sub.permissions().mode() & 0o777, 0o555);
    assert_eq!(done.change, Some(Change::Made(vec![at(&folder, "to/a")])));
    assert_eq!(done.select, [at(&folder, "to/a")]);
    for sub in [from.join("sub"), copied.join("sub")] {
        std::fs::set_permissions(sub, mode(0o755)).unwrap();
    }
}

#[test]
fn a_copy_beside_the_file_gets_another_name() {
    let folder = tree(&["a.txt", "b/c"]);
    let here = Location::local(folder.path());
    smoothly(copy(vec![at(&folder, "a.txt")], here));
    let both = vec![at(&folder, "a.txt"), at(&folder, "b")];
    let done = smoothly(Request::Duplicate(both));
    let copies = [at(&folder, "a (copy 2).txt"), at(&folder, "b (copy)")];
    assert_eq!(done.select, copies);
    assert_eq!(
        seen(folder.path()),
        [
            "a (copy 2).txt=a.txt",
            "a (copy).txt=a.txt",
            "a.txt=a.txt",
            "b (copy)/",
            "b (copy)/c=b/c",
            "b/",
            "b/c=b/c"
        ]
    );
}

#[test]
fn nothing_is_replaced_without_asking() {
    for (choice, expected) in [
        (Choice::Skip, vec!["a=to/a"]),
        (Choice::Replace, vec!["a=a"]),
        (Choice::KeepBoth, vec!["a (copy)=a", "a=to/a"]),
        // This does not fit two files, so nothing happens.
        (Choice::Merge, vec!["a=to/a"]),
    ] {
        for moving in [false, true] {
            let folder = tree(&["a", "to/a"]);
            let mut script = answering([answer(choice)]);
            let (files, into) = (vec![at(&folder, "a")], at(&folder, "to"));
            let request = if moving {
                move_to(files, into)
            } else {
                copy(files, into)
            };
            let done = carry_out(request, &mut script);
            assert_eq!(script.asked, ["a"]);
            assert_eq!(seen(&folder.path().join("to")), expected, "{choice:?}");
            let gone = moving && matches!(choice, Choice::Replace | Choice::KeepBoth);
            assert_eq!(folder.path().join("a").exists(), !gone, "{choice:?}");
            // What was replaced is gone, so there is no way back.
            assert_eq!(done.change.is_some(), choice == Choice::KeepBoth);
        }
    }
}

#[test]
fn one_answer_can_count_for_all_conflicts_of_a_kind() {
    let folder = tree(&["a", "b", "f/x", "to/a", "to/b", "to/f/x"]);
    let all = |choice| Answer {
        choice: Some(choice),
        for_all: true,
    };
    let mut script = answering([all(Choice::Skip), all(Choice::Merge)]);
    let files = ["a", "b", "f"].map(|name| at(&folder, name)).to_vec();
    let done = carry_out(copy(files, at(&folder, "to")), &mut script);
    assert_eq!(script.asked, ["a", "f"]);
    assert_eq!(done.skipped, 3);
}

#[test]
fn merging_puts_files_beside_those_already_there() {
    let folder = tree(&["f/new", "f/both", "f/sub/x", "to/f/both", "to/f/sub/y"]);
    let mut dialog = Merging::default();
    let request = move_to(vec![at(&folder, "f")], at(&folder, "to"));
    let done = run(request, &mut dialog, &gio::Cancellable::new());
    assert_eq!(dialog.asked, 3);
    assert_eq!(
        seen(folder.path()),
        [
            "f/",
            "f/both=f/both",
            "to/",
            "to/f/",
            "to/f/both=to/f/both",
            "to/f/new=f/new",
            "to/f/sub/",
            "to/f/sub/x=f/sub/x",
            "to/f/sub/y=to/f/sub/y"
        ],
        "what was skipped stays, and its folder with it"
    );
    // `f/sub` is gone, and comes back with its file.
    let change = done.change.unwrap();
    smoothly(Request::Revert(change));
    assert_eq!(
        seen(&folder.path().join("f")),
        ["both=f/both", "new=f/new", "sub/", "sub/x=f/sub/x"]
    );
    assert_eq!(
        seen(&folder.path().join("to/f")),
        ["both=to/f/both", "sub/", "sub/y=to/f/sub/y"]
    );
}

#[test]
fn a_folder_does_not_go_into_itself() {
    let folder = tree(&["a/b/", "x"]);
    symlink(folder.path().join("a/b"), folder.path().join("way")).unwrap();
    for into in ["a", "a/b", "way"] {
        for request in [
            copy(vec![at(&folder, "a")], at(&folder, into)),
            move_to(vec![at(&folder, "a")], at(&folder, into)),
        ] {
            let mut script = Script::default();
            let done = carry_out(request, &mut script);
            assert_eq!(script.asked, ["a: A folder cannot go into itself"]);
            assert_eq!(done.change, None);
        }
    }
    assert_eq!(seen(&folder.path().join("a")), ["b/"]);
}

#[test]
fn moves_are_undone_and_redone() {
    let folder = tree(&["a", "f/x", "to/"]);
    let before = seen(folder.path());
    let files = vec![at(&folder, "a"), at(&folder, "f")];
    let done = smoothly(move_to(files, at(&folder, "to")));
    let after = seen(folder.path());
    assert_eq!(after, ["to/", "to/a=a", "to/f/", "to/f/x=f/x"]);
    let undone = smoothly(Request::Revert(done.change.unwrap()));
    assert_eq!(seen(folder.path()), before);
    assert_eq!(undone.select, [at(&folder, "f"), at(&folder, "a")]);
    smoothly(Request::Revert(undone.change.unwrap()));
    assert_eq!(seen(folder.path()), after);
}

#[test]
fn a_file_dropped_where_it_is_stays() {
    let folder = tree(&["a"]);
    let done = smoothly(move_to(
        vec![at(&folder, "a")],
        Location::local(folder.path()),
    ));
    assert_eq!(done, Done::default());
    assert_eq!(seen(folder.path()), ["a=a"]);
}

#[test]
fn moves_reach_other_disks() {
    let Some(there) = elsewhere() else {
        return;
    };
    let folder = tree(&["f/sub/x", "f/y", "z"]);
    symlink("y", folder.path().join("f/link")).unwrap();
    let before = seen(folder.path());
    let files = vec![at(&folder, "f"), at(&folder, "z")];
    let mut script = Script::default();
    let done = carry_out(move_to(files, Location::local(there.path())), &mut script);
    assert_eq!(seen(folder.path()), Vec::<String>::new());
    assert_eq!(seen(there.path()), before);
    assert_eq!(script.last.total, Some((6, 11)));
    assert!(script.last.files <= 6 && script.last.bytes == 11);
    let undone = smoothly(Request::Revert(done.change.unwrap()));
    assert_eq!(seen(folder.path()), before);
    assert_eq!(seen(there.path()), Vec::<String>::new());
    assert!(matches!(undone.change, Some(Change::Moved(pairs)) if pairs.len() == 2));
}

#[test]
fn what_cannot_be_copied_is_not_removed_by_a_move() {
    let (Some(there), false) = (elsewhere(), rustix::process::getuid().is_root()) else {
        return;
    };
    let folder = tree(&["f/closed", "f/open"]);
    let closed = folder.path().join("f/closed");
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut script = Script::default();
    let request = move_to(vec![at(&folder, "f")], Location::local(there.path()));
    let done = carry_out(request, &mut script);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(script.asked, ["closed: You do not have permission"]);
    assert_eq!((done.skipped, done.change), (1, None));
    assert_eq!(
        seen(folder.path()),
        ["f/", "f/closed=f/closed", "f/open=f/open"]
    );
}

/// What a made-up drive was told to write, and what the dialog was told, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Wrote,
    Told(u64),
}

type Steps = Rc<RefCell<Vec<Step>>>;

/// Notes the progress among what the drive does.
struct Watching {
    steps: Steps,
    /// Cancels as soon as this many bytes are copied.
    cancel_at: Option<(u64, gio::Cancellable)>,
}

impl Watching {
    fn new() -> Self {
        Self {
            steps: Steps::default(),
            cancel_at: None,
        }
    }
}

impl Dialog for Watching {
    fn progress(&mut self, progress: &Progress) {
        if let Some((bytes, cancellable)) = &self.cancel_at
            && progress.bytes >= *bytes
        {
            cancellable.cancel();
        }
        self.steps.borrow_mut().push(Step::Told(progress.bytes));
    }

    fn conflict(&mut self, conflict: &Conflict) -> Answer {
        panic!("{conflict:?}");
    }

    fn trouble(&mut self, trouble: &Trouble) -> Remedy {
        panic!("{trouble:?}");
    }
}

/// Does `request` as if `drive` could be pulled out. Only its write number `fails` goes wrong.
fn with_drive(
    request: Request,
    drive: &TempDir,
    fails: Option<usize>,
    dialog: &mut Watching,
    cancellable: &gio::Cancellable,
) -> (Result<(), Stop>, Option<Error>) {
    use std::os::unix::fs::MetadataExt as _;
    let steps = dialog.steps.clone();
    let mut writes = 0;
    let drain = drain::Drain::new(move || {
        writes += 1;
        if fails == Some(writes) {
            return Err(std::io::Error::other("gone"));
        }
        steps.borrow_mut().push(Step::Wrote);
        Ok(())
    });
    let mut work = Work::new(dialog, cancellable);
    let disk = drive.path().metadata().unwrap().dev();
    work.drains.insert(disk, Some(drain));
    let done = work.carry_out(request);
    (done, work.finish())
}

fn big_file(size: u64) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::File::create(folder.path().join("big"))
        .unwrap()
        .set_len(size)
        .unwrap();
    folder
}

#[test]
fn progress_waits_for_a_drive_that_can_be_pulled_out() {
    let Some(drive) = elsewhere() else {
        return;
    };
    let size = 5 * drain::LEAST + 1;
    let folder = big_file(size);
    let mut dialog = Watching::new();
    let request = copy(vec![at(&folder, "big")], Location::local(drive.path()));
    let none = gio::Cancellable::new();
    let done = with_drive(request, &drive, None, &mut dialog, &none);
    assert_eq!(done, (Ok(()), None));
    let steps = dialog.steps.borrow();
    assert!(steps.contains(&Step::Told(drain::LEAST)), "{steps:?}");
    assert_eq!(steps.last(), Some(&Step::Told(size)));
    let mut told = 0;
    for pair in steps.windows(2) {
        if let Step::Told(bytes) = pair[1] {
            assert!(bytes == told || pair[0] == Step::Wrote, "{steps:?}");
            told = bytes;
        }
    }
    let copied = drive.path().join("big").metadata().unwrap();
    assert_eq!(copied.len(), size);
}

#[test]
fn small_files_are_on_the_drive_at_the_end() {
    let Some(drive) = elsewhere() else {
        return;
    };
    let folder = tree(&["f/a", "f/b", "f/c"]);
    let mut dialog = Watching::new();
    let request = copy(vec![at(&folder, "f")], Location::local(drive.path()));
    let none = gio::Cancellable::new();
    let done = with_drive(request, &drive, None, &mut dialog, &none);
    assert_eq!(done, (Ok(()), None));
    let steps = dialog.steps.borrow();
    assert!(steps.ends_with(&[Step::Wrote, Step::Told(9)]), "{steps:?}");
    assert_eq!(steps.iter().filter(|it| **it == Step::Wrote).count(), 1);
}

#[test]
fn a_copy_to_a_drive_stops_soon() {
    let Some(drive) = elsewhere() else {
        return;
    };
    let folder = big_file(16 * drain::LEAST);
    let cancellable = gio::Cancellable::new();
    let mut dialog = Watching::new();
    dialog.cancel_at = Some((1, cancellable.clone()));
    let request = copy(vec![at(&folder, "big")], Location::local(drive.path()));
    let (done, _) = with_drive(request, &drive, None, &mut dialog, &cancellable);
    assert_eq!(done, Err(Stop));
    assert_eq!(
        dialog.steps.borrow().last(),
        Some(&Step::Told(drain::LEAST))
    );
    assert_eq!(seen(drive.path()), Vec::<String>::new());
}

fn gone() -> Error {
    Error::Other("gone".to_owned())
}

#[test]
fn a_drive_that_fails_ends_the_copy() {
    let Some(drive) = elsewhere() else {
        return;
    };
    let into = || Location::local(drive.path());
    let folder = big_file(3 * drain::LEAST);
    let mut dialog = Watching::new();
    let none = gio::Cancellable::new();
    let request = copy(vec![at(&folder, "big")], into());
    let done = with_drive(request, &drive, Some(2), &mut dialog, &none);
    assert_eq!(done, (Err(Stop), Some(gone())));
    assert_eq!(seen(drive.path()), Vec::<String>::new(), "no half file");

    let folder = tree(&["small"]);
    let mut dialog = Watching::new();
    let none = gio::Cancellable::new();
    let request = copy(vec![at(&folder, "small")], into());
    let done = with_drive(request, &drive, Some(1), &mut dialog, &none);
    assert_eq!(done, (Ok(()), Some(gone())));
}

#[test]
fn a_cancelled_copy_still_tells_that_the_drive_failed() {
    let Some(drive) = elsewhere() else {
        return;
    };
    let folder = tree(&["a", "b"]);
    let cancellable = gio::Cancellable::new();
    let mut dialog = Watching::new();
    dialog.cancel_at = Some((1, cancellable.clone()));
    let files = vec![at(&folder, "a"), at(&folder, "b")];
    let request = copy(files, Location::local(drive.path()));
    let done = with_drive(request, &drive, Some(1), &mut dialog, &cancellable);
    assert_eq!(done, (Err(Stop), Some(gone())));
}

#[test]
fn a_move_keeps_its_files_when_the_drive_fails() {
    let Some(drive) = elsewhere() else {
        return;
    };
    // The small ones wait together with the large one, during which the drive fails once.
    let folder = big_file(2 * drain::LEAST);
    grow(folder.path(), &["f/a", "f/b"]);
    std::fs::rename(folder.path().join("big"), folder.path().join("f/big")).unwrap();
    for (files, fails) in [("f/a", 1), ("f", 1), ("f", 2)] {
        let before = seen(folder.path());
        let mut dialog = Watching::new();
        let request = move_to(vec![at(&folder, files)], Location::local(drive.path()));
        let none = gio::Cancellable::new();
        let done = with_drive(request, &drive, Some(fails), &mut dialog, &none);
        assert_eq!(done, (Err(Stop), Some(gone())), "{files}");
        assert!(seen(folder.path()) == before, "{files}");
        for entry in std::fs::read_dir(drive.path()).unwrap() {
            let path = entry.unwrap().path();
            let _ = std::fs::remove_dir_all(&path).or_else(|_| std::fs::remove_file(&path));
        }
    }
}

#[test]
fn a_cancelled_copy_leaves_no_half_file() {
    let folder = tree(&["to/"]);
    let big = folder.path().join("big");
    std::fs::write(&big, vec![7; 32 * 1024 * 1024]).unwrap();
    // A copy within a disk that shares its blocks is over at once, so this goes to another.
    let there = elsewhere();
    let into = there
        .as_ref()
        .map_or_else(|| at(&folder, "to"), |there| Location::local(there.path()));
    let cancellable = gio::Cancellable::new();
    let mut script = Script {
        cancel_at: Some((1, cancellable.clone())),
        ..Script::default()
    };
    let request = copy(vec![Location::local(&big)], into.clone());
    let done = run(request, &mut script, &cancellable);
    let left = seen(into.path().unwrap());
    if done.cancelled {
        assert_eq!(left, Vec::<String>::new());
    } else {
        assert!(there.is_none() && left.len() == 1);
    }
}

#[test]
fn deleting_does_not_follow_links() {
    let folder = tree(&["kept/precious", "f/sub/x", "f/y"]);
    symlink(folder.path().join("kept"), folder.path().join("f/link")).unwrap();
    symlink(folder.path().join("kept"), folder.path().join("way")).unwrap();
    let files = ["f", "way", "missing"].map(|name| at(&folder, name));
    let done = smoothly(Request::Delete(files.to_vec()));
    assert_eq!(done.change, None);
    assert_eq!(
        seen(folder.path()),
        ["kept/", "kept/precious=kept/precious"]
    );
}

#[test]
fn a_folder_stays_with_what_cannot_be_deleted_in_it() {
    if rustix::process::getuid().is_root() {
        return;
    }
    let folder = tree(&["f/locked/x", "f/y"]);
    let locked = folder.path().join("f/locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let mut script = Script {
        remedies: [Remedy::Retry, Remedy::Skip].into(),
        ..Script::default()
    };
    let done = carry_out(Request::Delete(vec![at(&folder, "f")]), &mut script);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(script.asked, ["x: You do not have permission"; 2]);
    assert_eq!(done.skipped, 1);
    assert_eq!(
        seen(folder.path()),
        ["f/", "f/locked/", "f/locked/x=f/locked/x"]
    );
}

#[test]
fn renaming_never_takes_the_place_of_another_file() {
    let folder = tree(&["a", "b"]);
    let rename = |name: &str| Request::Rename {
        file: at(&folder, "a"),
        name: name.to_owned(),
    };
    for (name, words) in [
        ("b", "a: Something with that name already exists"),
        ("x/y", "a: A name cannot have a “/” in it"),
        ("", "a: A name is needed"),
    ] {
        let mut script = Script::default();
        let done = carry_out(rename(name), &mut script);
        assert_eq!(script.asked, [words]);
        assert_eq!(done.change, None);
    }
    assert_eq!(smoothly(rename("a")).change, None);
    let done = smoothly(rename("c"));
    assert_eq!(seen(folder.path()), ["b=b", "c=a"]);
    smoothly(Request::Revert(done.change.unwrap()));
    assert_eq!(seen(folder.path()), ["a=a", "b=b"]);
}

fn renaming(folder: &TempDir, pairs: &[(&str, &str)]) -> Request {
    let pairs = pairs
        .iter()
        .map(|(old, new)| (at(folder, old), (*new).to_owned()));
    Request::RenameAll(pairs.collect())
}

#[test]
fn many_files_can_take_each_others_names() {
    let folder = tree(&["1", "2", "3", "a", "b", "c", "x"]);
    let old = seen(folder.path());
    let pairs = [
        ("1", "2"),
        ("2", "3"),
        ("3", "4"),
        ("a", "b"),
        ("b", "c"),
        ("c", "a"),
        ("x", "x"),
    ];
    let done = smoothly(renaming(&folder, &pairs));
    let new = ["2=1", "3=2", "4=3", "a=c", "b=a", "c=b", "x=x"];
    assert_eq!(seen(folder.path()), new);
    let mut selected: Vec<String> = done.select.iter().map(Location::label).collect();
    selected.sort();
    assert_eq!(selected, ["2", "3", "4", "a", "b", "c"]);
    let undone = smoothly(Request::Revert(done.change.unwrap()));
    assert_eq!(seen(folder.path()), old);
    smoothly(Request::Revert(undone.change.unwrap()));
    assert_eq!(seen(folder.path()), new, "and done again");
}

#[test]
fn renaming_many_files_replaces_none_of_the_others() {
    let folder = tree(&["a", "b", "there"]);
    let mut script = Script::default();
    let pairs = [("a", "there"), ("b", "a")];
    let done = carry_out(renaming(&folder, &pairs), &mut script);
    assert_eq!(done.skipped, 2, "what waited for it stays too");
    assert_eq!(seen(folder.path()), ["a=a", "b=b", "there=there"]);
}

#[test]
fn a_long_row_of_names_is_done_at_once() {
    let names: Vec<String> = (0..3000).map(|number| number.to_string()).collect();
    let folder = tree(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let pairs =
        (0..3000).map(|number: u32| (at(&folder, &number.to_string()), (number + 1).to_string()));
    let done = smoothly(Request::RenameAll(pairs.collect()));
    assert_eq!(done.select.len(), 3000);
    let last = std::fs::read_to_string(folder.path().join("3000")).unwrap();
    assert_eq!(last, "2999");
}

#[test]
fn a_circle_that_is_cancelled_leaves_the_names_as_they_were() {
    let folder = tree(&["a", "b", "c", "x"]);
    let old = seen(folder.path());
    let circle = [("a", "b"), ("b", "c"), ("c", "a")];
    for files in 1..3 {
        let cancellable = gio::Cancellable::new();
        let mut script = Script {
            cancel_after: Some((files, cancellable.clone())),
            ..Script::default()
        };
        let done = run(renaming(&folder, &circle), &mut script, &cancellable);
        assert!(done.cancelled);
        assert_eq!(done.change, None);
        assert_eq!(seen(folder.path()), old);
    }
}

#[test]
fn a_circle_with_a_file_that_is_gone_leaves_the_names_as_they_were() {
    let folder = tree(&["a", "b", "x"]);
    let old = seen(folder.path());
    let mut script = Script::default();
    let pairs = [("a", "b"), ("b", "gone"), ("gone", "a"), ("x", "y")];
    let done = carry_out(renaming(&folder, &pairs), &mut script);
    assert_eq!(script.asked.len(), 1);
    assert_eq!(done.skipped, 1);
    assert_eq!(done.select, [at(&folder, "y")]);
    smoothly(Request::Revert(done.change.unwrap()));
    assert_eq!(seen(folder.path()), old);
}

#[test]
fn names_need_not_be_text() {
    let folder = tree(&["to/"]);
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    std::fs::write(folder.path().join(name), "x").unwrap();
    let file = Location::local(folder.path().join(name));
    smoothly(copy(vec![file.clone()], at(&folder, "to")));
    assert!(folder.path().join("to").join(name).exists());
    smoothly(Request::Duplicate(vec![file.clone()]));
    smoothly(Request::Delete(vec![file]));
    assert!(!folder.path().join(name).exists());
}

#[test]
fn files_and_folders_are_made() {
    let folder = tree(&["templates/letter.odt"]);
    let parent = Location::local(folder.path());
    smoothly(Request::CreateFolder {
        parent: parent.clone(),
        name: "new".to_owned(),
    });
    let file = |name: &str, template| Request::CreateFile {
        parent: parent.clone(),
        name: name.to_owned(),
        template,
    };
    smoothly(file("empty", None));
    let done = smoothly(file("mine.odt", Some(at(&folder, "templates/letter.odt"))));
    assert_eq!(done.select, [at(&folder, "mine.odt")]);
    let mut script = Script::default();
    carry_out(file("empty", None), &mut script);
    assert_eq!(
        script.asked,
        ["empty: Something with that name already exists"]
    );
    assert_eq!(
        seen(folder.path()),
        [
            "empty=",
            "mine.odt=templates/letter.odt",
            "new/",
            "templates/",
            "templates/letter.odt=templates/letter.odt"
        ]
    );
}

#[test]
fn links_lead_to_the_file() {
    let folder = tree(&["a", "to/"]);
    let link = |into| Request::Link {
        files: vec![at(&folder, "a")],
        into,
    };
    smoothly(link(at(&folder, "to")));
    smoothly(link(Location::local(folder.path())));
    let target = folder.path().join("a");
    for path in ["to/a", "Link to a"] {
        assert_eq!(folder.path().join(path).read_link().unwrap(), target);
    }
}

/// Runs `test` in a process whose home, and so its trash, is a temporary folder. `None` in the
/// process that only starts it.
fn in_own_home(test: &str) -> Option<PathBuf> {
    const HOME: &str = "FUBAKO_TEST_HOME";
    if let Some(home) = std::env::var_os(HOME) {
        let home = PathBuf::from(home);
        assert_eq!(glib::user_data_dir(), home.join("data"));
        return Some(home);
    }
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([&format!("ops::tests::{test}"), "--exact", "--nocapture"])
        .env(HOME, home.path())
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.path().join("data"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    None
}

#[test]
fn the_trash_gives_files_back() {
    let Some(home) = in_own_home("the_trash_gives_files_back") else {
        return;
    };
    let work = home.join("work");
    grow(&work, &["a.txt", "f/x", "ü b.txt"]);
    let before = seen(&work);
    // Two files of one name are told apart by their order.
    grow(&home, &["other/a.txt"]);
    smoothly(Request::Trash(vec![Location::local(
        home.join("other/a.txt"),
    )]));
    let files: Vec<_> = ["a.txt", "f", "ü b.txt"]
        .map(|name| Location::local(work.join(name)))
        .into();
    let done = smoothly(Request::Trash(files.clone()));
    assert_eq!(seen(&work), Vec::<String>::new());
    assert!(home.join("data/Trash/files/a.2.txt").exists());

    std::fs::remove_dir(&work).unwrap();
    let undone = smoothly(Request::Revert(done.change.unwrap()));
    assert_eq!(seen(&work), before);
    assert_eq!(undone.select, files);
    let left = std::fs::read_dir(home.join("data/Trash/info")).unwrap();
    assert_eq!(left.count(), 1, "only the other file is still listed");

    let redone = smoothly(Request::Revert(undone.change.unwrap()));
    assert_eq!(seen(&work), Vec::<String>::new());
    assert!(matches!(redone.change, Some(Change::Trashed(items)) if items.len() == 3));
}

#[test]
fn another_file_with_the_same_name_in_the_trash_is_not_taken_back() {
    let test = "another_file_with_the_same_name_in_the_trash_is_not_taken_back";
    let Some(home) = in_own_home(test) else {
        return;
    };
    grow(&home, &["one/notes", "two/notes"]);
    let trash = |path: &str| smoothly(Request::Trash(vec![Location::local(home.join(path))]));
    let first = trash("one/notes").change.unwrap();
    // The trash is emptied, and filled anew.
    for part in ["files/notes", "info/notes.trashinfo"] {
        std::fs::remove_file(home.join("data/Trash").join(part)).unwrap();
    }
    trash("two/notes");
    let mut script = Script::default();
    let done = carry_out(Request::Revert(first), &mut script);
    assert_eq!((script.asked.len(), done.change), (1, None));
    assert!(!home.join("one/notes").exists());
    assert!(home.join("data/Trash/files/notes").exists());
}

#[test]
fn what_cannot_go_to_the_trash_is_deleted_only_when_told() {
    let test = "what_cannot_go_to_the_trash_is_deleted_only_when_told";
    if in_own_home(test).is_none() {
        return;
    }
    // GIO keeps no trash on disks that belong to the system.
    let Some(there) = elsewhere() else {
        return;
    };
    grow(there.path(), &["a", "b/x", "c"]);
    let trash = |names: &[&str]| {
        let files = names.iter().map(|name| at(&there, name)).collect();
        Request::Trash(files)
    };
    let mut script = Script::default();
    let done = carry_out(trash(&["a"]), &mut script);
    assert_eq!(script.asked, ["a: There is no trash for it"]);
    assert_eq!(done.skipped, 1);
    assert!(there.path().join("a").exists());

    let mut script = Script {
        remedies: [Remedy::DeleteAll].into(),
        ..Script::default()
    };
    let done = carry_out(trash(&["a", "b", "c"]), &mut script);
    assert_eq!(script.asked.len(), 1);
    assert_eq!(done.change, None);
    assert_eq!(seen(there.path()), Vec::<String>::new());
}

/// Does something in between, as another program would.
struct Meanwhile<F: FnMut(&Progress)>(F, Vec<String>, Option<Choice>);

impl<F: FnMut(&Progress)> Dialog for Meanwhile<F> {
    fn progress(&mut self, progress: &Progress) {
        self.0(progress);
    }

    fn conflict(&mut self, conflict: &Conflict) -> Answer {
        assert!(conflict.same);
        assert!(!conflict.choices().contains(&Choice::Replace));
        Answer {
            choice: self.2,
            for_all: false,
        }
    }

    fn trouble(&mut self, trouble: &Trouble) -> Remedy {
        self.1.push(trouble.file.label());
        Remedy::Skip
    }
}

#[test]
fn a_move_leaves_what_came_in_or_changed_while_it_ran() {
    let names = ["a", "b", "c", "d"];
    let from = tree(&["d/a/x", "d/b/x", "d/c/x", "d/d/x"]);
    let Some(to) = elsewhere() else { return };
    let (source, target) = (from.path().join("d"), to.path().join("d"));
    let mut first = None;
    let mut dialog = Meanwhile(
        |_: &Progress| {
            // As soon as one of them is copied, but before the last one is.
            let copied = names
                .iter()
                .find(|name| target.join(name).join("x").exists());
            if let (None, Some(name)) = (first, copied) {
                first = Some(*name);
                std::fs::write(source.join(name).join("late"), "late").unwrap();
                std::fs::write(source.join(name).join("x"), "changed").unwrap();
            }
        },
        Vec::new(),
        None,
    );
    let request = move_to(vec![at(&from, "d")], Location::local(to.path()));
    let done = run(request, &mut dialog, &gio::Cancellable::new());
    assert_eq!(
        (dialog.1.as_slice(), done.skipped),
        (&["x".to_owned()][..], 1)
    );
    let first = first.unwrap();
    assert_eq!(
        seen(from.path()),
        [
            "d/".to_owned(),
            format!("d/{first}/"),
            format!("d/{first}/late=late"),
            format!("d/{first}/x=changed"),
        ]
    );
    for name in names {
        let there = std::fs::read_to_string(target.join(name).join("x"));
        assert_eq!(there.unwrap(), format!("d/{name}/x"));
    }
}

#[test]
fn only_what_was_copied_is_removed() {
    let from = tree(&["d/one", "d/late", "d/changed"]);
    let to = tree(&["d/"]);
    let mut script = Script::default();
    let cancellable = gio::Cancellable::new();
    let mut work = Work::new(&mut script, &cancellable);
    work.copied = Some(Vec::new());
    work.note(&at(&from, "d"), None);
    for name in ["d/one", "d/changed"] {
        let stamp = work.stamp(&at(&from, name)).unwrap();
        work.note(&at(&from, name), Some(stamp));
    }
    std::fs::write(from.path().join("d/changed"), "new").unwrap();
    let copied = work.copied.take().unwrap();
    work.leave(copied, &at(&to, "d")).unwrap();
    assert_eq!(work.skipped, 1);
    assert_eq!(seen(from.path()), ["d/", "d/changed=new", "d/late=d/late"]);
}

#[test]
fn a_file_is_not_replaced_by_itself() {
    let folder = tree(&["p/photo", "q/"]);
    let link = folder.path().join("q/photo");
    let into = at(&folder, "p");
    // A link to the file, and another name of it.
    let make: [fn(&Path, &Path) -> std::io::Result<()>; 2] =
        [|a, b| symlink(a, b), |a, b| std::fs::hard_link(a, b)];
    for make in make {
        make(&folder.path().join("p/photo"), &link).unwrap();
        for mode in [copy, move_to] {
            let mut dialog = Meanwhile(|_: &Progress| (), Vec::new(), Some(Choice::Replace));
            let request = mode(vec![at(&folder, "q/photo")], into.clone());
            let done = run(request, &mut dialog, &gio::Cancellable::new());
            assert_eq!((done.skipped, done.lasting), (1, false));
            let content = std::fs::read_to_string(folder.path().join("p/photo"));
            assert_eq!(content.unwrap(), "p/photo");
        }
        std::fs::remove_file(&link).unwrap();
    }
}

#[test]
fn an_answer_for_all_does_not_replace_a_file_by_itself() {
    let folder = tree(&["p/a", "p/b", "q/a"]);
    symlink(folder.path().join("p/b"), folder.path().join("q/b")).unwrap();
    let mut script = answering([
        Answer {
            choice: Some(Choice::Replace),
            for_all: true,
        },
        answer(Choice::Skip),
    ]);
    let files = vec![at(&folder, "q/a"), at(&folder, "q/b")];
    let done = carry_out(move_to(files, at(&folder, "p")), &mut script);
    assert_eq!(script.asked, ["a", "b"]);
    assert!(done.lasting);
    assert_eq!(
        std::fs::read_to_string(folder.path().join("p/b")).unwrap(),
        "p/b"
    );
}

#[test]
fn deep_folders_are_copied() {
    let folder = tree(&["to/"]);
    let deep = "d/".repeat(900);
    grow(folder.path(), &[&deep]);
    let request = copy(vec![at(&folder, "d")], at(&folder, "to"));
    let copied = std::thread::Builder::new().stack_size(STACK);
    let done = copied.spawn(move || smoothly(request)).unwrap().join();
    assert_eq!(done.unwrap().select.len(), 1);
    assert!(folder.path().join("to").join(deep).exists());
}

/// Runs in a container with GVfs and a polkit that allows all, see `scripts/test-root.sh`: `/srv/t`
/// belongs to root and has a file `theirs` and a folder `other`, both of another user.
#[test]
#[ignore = "changes files as root"]
fn root_keeps_what_is_its_own() {
    use crate::details;
    use std::os::unix::fs::MetadataExt as _;

    let here = Path::new("/srv/t");
    let root = crate::mount::as_root(&Location::local(here)).unwrap();
    crate::mount::mount(&root, &gio::Cancellable::new(), &mut |_| None).unwrap();
    let folder = tree(&["tool", "theirs", "tree/in/a", "gone/b"]);
    let at = |name: &str| folder.path().join(name);
    let state = |path: &Path| {
        let status = path.symlink_metadata().unwrap();
        (status.uid(), status.mode() & 0o7777)
    };
    std::fs::set_permissions(at("tool"), std::fs::Permissions::from_mode(0o6777)).unwrap();
    std::fs::set_permissions(at("tree/in"), std::fs::Permissions::from_mode(0o777)).unwrap();
    symlink("tool", at("link")).unwrap();
    let local = |names: &[&str]| -> Vec<Location> {
        names.iter().map(|name| Location::local(at(name))).collect()
    };

    smoothly(Request::Copy {
        files: local(&["tool", "link", "tree"]),
        into: root.clone(),
    });
    assert_eq!(state(&here.join("tool")), (0, 0o775));
    assert_eq!(std::fs::read(here.join("tool")).unwrap(), b"tool");
    assert_eq!(state(&here.join("tree/in")), (0, 0o775));
    assert_eq!(state(&here.join("tree/in/a")).0, 0);
    assert_eq!(
        std::fs::read_link(here.join("link")).unwrap(),
        Path::new("tool")
    );

    let before = state(&here.join("theirs"));
    let mut script = answering([answer(Choice::Replace)]);
    let request = Request::Copy {
        files: local(&["theirs"]),
        into: root.clone(),
    };
    let _ = carry_out(request, &mut script);
    assert_eq!(state(&here.join("theirs")), before);
    let written = root.join("theirs").file();
    let written = written.load_contents(gio::Cancellable::NONE).unwrap();
    assert_eq!(&*written.0, b"theirs");

    smoothly(Request::Move {
        files: local(&["gone"]),
        into: root.clone(),
    });
    assert!(!at("gone").exists());
    assert_eq!(state(&here.join("gone/b")).0, 0);

    let tool = root.join("tool");
    let identity = details::details(&tool).unwrap().identity;
    details::change_mode(&tool, identity, 0, 0o007).unwrap();
    assert_eq!(state(&here.join("tool")), (0, 0o770));
    let other = details::change_mode(&tool, Some(details::Known::default()), 0o777, 0o777);
    assert_eq!(other, Err(details::replaced()));

    smoothly(Request::Delete(vec![root.join("tree")]));
    assert!(!here.join("tree").exists());
    let mut script = Script::default();
    let refused = vec![root.join("other"), root.join("other/x")];
    let done = carry_out(Request::Delete(refused), &mut script);
    assert_eq!(
        (done.skipped, script.asked.len()),
        (2, 2),
        "{script:?}",
        script = script.asked
    );
    assert!(here.join("other/x").exists());
}
