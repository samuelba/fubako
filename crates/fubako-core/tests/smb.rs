//! Against a real server, which `scripts/test-smb.sh` sets up. Its address is in `FUBAKO_SMB`.

use fubako_core::mount::{Answer, Question, mount};
use fubako_core::ops::{self, Conflict, Dialog, Progress, Remedy, Request, Trouble};
use fubako_core::{Error, Location, devices, list, search};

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

fn at(path: &str) -> Location {
    let server = std::env::var("FUBAKO_SMB").expect("run scripts/test-smb.sh");
    Location::from_uri(&format!("{server}/{path}")).unwrap()
}

fn login(password: &str) -> Answer {
    Answer::Login {
        user: "tester".to_owned(),
        password: password.to_owned(),
        domain: String::new(),
        keep: false,
    }
}

fn names(folder: &Location) -> Vec<String> {
    let entries = list::list(folder, &gio::Cancellable::new()).unwrap();
    let mut names: Vec<String> = entries.into_iter().map(|entry| entry.name).collect();
    names.sort();
    names
}

fn run(request: Request) -> ops::Done {
    let done = ops::run(request, &mut Smooth, &gio::Cancellable::new());
    assert!(!done.cancelled && done.skipped == 0);
    done
}

/// One test, as all of them share the connections.
#[test]
#[ignore = "needs the server of scripts/test-smb.sh"]
fn shares_are_connected_used_and_disconnected() {
    let none = gio::Cancellable::new();
    let share = at("private");
    assert_eq!(list::list(&share, &none).unwrap_err(), Error::NotMounted);
    let given_up = mount(&share, &none, &mut |_| None);
    assert_eq!(given_up, Err(Error::Cancelled));

    let mut again = Vec::new();
    let mounted = mount(&share, &none, &mut |question| {
        let Question::Login(asked) = question else {
            panic!("{question:?}");
        };
        assert!(asked.needs_user && asked.needs_domain && asked.can_be_guest && asked.can_be_kept);
        again.push(asked.again);
        Some(login(if asked.again { "secret" } else { "wrong" }))
    });
    assert_eq!(mounted, Ok(()));
    assert_eq!(again, [false, true]);
    assert_eq!(names(&share), ["hello.txt"]);
    mount(&share, &none, &mut |_| panic!("it is connected")).unwrap();

    files_go_there_and_back(&share);

    let device = devices::list()
        .into_iter()
        .find(|device| device.folder.as_ref() == Some(&share))
        .expect("it is no device");
    assert_eq!(device.kind, devices::Kind::Server);
    assert!(device.removable);
    let opened = devices::open(&device.id, &none, &mut |_| None);
    assert_eq!(opened, Ok(share.clone()));
    devices::remove(&device.id, &none, &mut |_| None).unwrap();
    assert_eq!(list::list(&share, &none).unwrap_err(), Error::NotMounted);

    let open = at("open");
    mount(&open, &none, &mut |_| Some(Answer::Guest)).unwrap();
    assert_eq!(names(&open), ["open.txt"]);

    let missing = mount(&at("missing"), &none, &mut |_| Some(login("secret")));
    assert!(matches!(missing, Err(Error::Other(_))), "{missing:?}");
}

fn files_go_there_and_back(share: &Location) {
    let local = tempfile::tempdir().unwrap();
    std::fs::create_dir(local.path().join("a b")).unwrap();
    std::fs::write(local.path().join("a b/ü.txt"), "1").unwrap();
    run(Request::Copy {
        files: vec![Location::local(local.path().join("a b"))],
        into: share.clone(),
    });
    let folder = share.join("a b");
    assert_eq!(names(&folder), ["ü.txt"]);
    let renamed = run(Request::Rename {
        file: folder.join("ü.txt"),
        name: "2 #%.txt".to_owned(),
    });
    run(Request::Copy {
        files: renamed.select,
        into: Location::local(local.path()),
    });
    let back = std::fs::read(local.path().join("2 #%.txt"));
    assert_eq!(back.unwrap(), b"1");

    let (query, none) = (search::Query::new("txt", false), gio::Cancellable::new());
    let mut found = Vec::new();
    let looked = search::search(
        std::slice::from_ref(share),
        &query.unwrap(),
        &none,
        |entries| {
            found.extend(entries);
        },
    );
    assert_eq!((looked.unwrap().closed, found.len()), (0, 2));
    run(Request::Delete(vec![folder]));
    assert_eq!(names(share), ["hello.txt"]);
}
