//! With a GVfs of its own, which `scripts/test-pins.sh` starts.

use std::path::Path;

use fubako_core::ops::{self, Conflict, Dialog, Progress, Remedy, Request, Trouble};
use fubako_core::{Entry, Location, list, pins};

struct Smooth;

impl Dialog for Smooth {
    fn progress(&mut self, _: &Progress) {}

    fn conflict(&mut self, conflict: &Conflict) -> ops::Answer {
        panic!("{} is in the way", conflict.target.name)
    }

    fn trouble(&mut self, trouble: &Trouble) -> Remedy {
        panic!("{}: {}", trouble.file.label(), trouble.error)
    }
}

fn run(request: Request) {
    let done = ops::run(request, &mut Smooth, &gio::Cancellable::new());
    assert!(!done.cancelled && done.skipped == 0);
}

fn pinned(folder: &Path) -> Vec<String> {
    let none = gio::Cancellable::new();
    let entries = list::list(&Location::local(folder), &none).unwrap();
    for entry in &entries {
        let alone = list::entry(&entry.location, &none).unwrap();
        assert_eq!(alone.pinned, entry.pinned, "{}", entry.name);
    }
    let pinned = entries.into_iter().filter(|entry: &Entry| entry.pinned);
    let mut names: Vec<String> = pinned.map(|entry| entry.name).collect();
    names.sort();
    names
}

#[test]
#[ignore = "needs scripts/test-pins.sh"]
fn pins_stay_with_their_files() {
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    let place = |name: &str| Location::local(at(name));
    let rename = |from: &str, to: &str| {
        run(Request::Rename {
            file: place(from),
            name: to.to_owned(),
        });
    };
    std::fs::create_dir_all(at("sub")).unwrap();
    for name in ["a", "b", "sub/c"] {
        std::fs::write(at(name), "").unwrap();
    }
    std::os::unix::fs::symlink("b", at("link")).unwrap();
    pins::set(
        &[place("a"), place("sub"), place("sub/c"), place("link")],
        true,
    )
    .unwrap();
    assert_eq!(pinned(folder.path()), ["a", "link", "sub"]);

    rename("a", "d");
    rename("sub", "other");
    std::fs::write(at("a"), "").unwrap();
    assert_eq!(pinned(folder.path()), ["d", "link", "other"]);
    assert_eq!(pinned(&at("other")), ["c"]);

    run(Request::Move {
        files: vec![place("d")],
        into: place("other"),
    });
    assert_eq!(pinned(&at("other")), ["c", "d"]);

    run(Request::Delete(vec![place("other/c")]));
    std::fs::write(at("other/c"), "").unwrap();
    assert_eq!(pinned(&at("other")), ["d"], "a new file is another one");

    pins::set(&[place("other"), place("link")], false).unwrap();
    assert!(pinned(folder.path()).is_empty());
}
