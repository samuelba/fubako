use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

use tempfile::TempDir;

use super::*;

/// Waits patiently, or cancels after some reports.
#[derive(Default)]
struct Patience {
    last: Progress,
    reports: u32,
    most: Option<u32>,
}

impl Watch for Patience {
    fn progress(&mut self, progress: &Progress) {
        self.last = progress.clone();
        self.reports += 1;
    }

    fn is_cancelled(&self) -> bool {
        self.most.is_some_and(|most| self.reports >= most)
    }
}

const ALL: [New; 7] = [
    New::Zip,
    New::Seven,
    New::Tar(None),
    New::Tar(Some(Codec::Gzip)),
    New::Tar(Some(Codec::Bzip2)),
    New::Tar(Some(Codec::Xz)),
    New::Tar(Some(Codec::Zstd)),
];

/// A folder `things` with all sorts of files in it.
fn things() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    let things = folder.path().join("things");
    fs::create_dir_all(things.join("sub/empty")).unwrap();
    fs::write(things.join("a.txt"), "hello").unwrap();
    fs::write(things.join("nothing"), "").unwrap();
    fs::write(things.join("sub/ü 文.bin"), vec![7; 300_000]).unwrap();
    fs::write(things.join("sub/run.sh"), "#!/bin/sh\n").unwrap();
    let mode = fs::Permissions::from_mode(0o750);
    fs::set_permissions(things.join("sub/run.sh"), mode).unwrap();
    symlink("../a.txt", things.join("sub/link")).unwrap();
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_mins(25_000_000);
    let file = File::options().write(true).open(things.join("a.txt"));
    file.unwrap().set_modified(old).unwrap();
    folder
}

/// All that is below `folder`: what kind, with which content or target.
fn seen(folder: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut waiting = vec![folder.to_owned()];
    while let Some(at) = waiting.pop() {
        for entry in fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(folder).unwrap().display().to_string();
            let what = if path.is_symlink() {
                format!("-> {}", path.read_link().unwrap().display())
            } else if path.is_dir() {
                waiting.push(path);
                "folder".to_owned()
            } else {
                let content = fs::read(&path).unwrap();
                format!("{} {:?}", content.len(), &content[..content.len().min(9)])
            };
            found.insert(name, what);
        }
    }
    found
}

fn make(files: &[PathBuf], into: &Path, kind: New, password: Option<&str>) -> Result<Outcome> {
    let mut watch = Patience::default();
    compress(files, into, OsStr::new("made"), kind, password, &mut watch)
}

fn unpack(archive: &Path, into: &Path, password: Option<&str>) -> Result<Outcome> {
    extract(archive, into, password, &mut Patience::default())
}

fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).unwrap().next().is_none()
}

#[test]
fn every_kind_gives_back_what_went_in() {
    let from = things();
    let source = from.path().join("things");
    for kind in ALL {
        let to = tempfile::tempdir().unwrap();
        let mut watch = Patience::default();
        let stem = OsStr::new("made");
        let files = [source.clone()];
        let made = compress(&files, to.path(), stem, kind, None, &mut watch).unwrap();
        assert_eq!(
            made.path,
            to.path().join(format!("made{}", extension(kind)))
        );
        assert_eq!(made.skipped, 0);
        assert_eq!(watch.last.total, Some(300_015), "{kind:?}");
        assert_eq!(watch.last.bytes, 300_015, "{kind:?}");

        let items = list(&made.path, None, &mut Patience::default()).unwrap();
        assert_eq!(items.len(), 8, "{kind:?}: {items:?}");

        let out = tempfile::tempdir().unwrap();
        let done = unpack(&made.path, out.path(), None).unwrap();
        assert_eq!(done.path, out.path().join("things"));
        assert_eq!(seen(out.path()), seen(from.path()), "{kind:?}");
        let status = fs::metadata(done.path.join("sub/run.sh")).unwrap();
        assert_eq!(status.mode() & 0o777, 0o750, "{kind:?}");
        let status = fs::metadata(done.path.join("a.txt")).unwrap();
        assert_eq!(status.mtime(), 1_500_000_000, "{kind:?}");
    }
}

#[test]
fn other_programs_read_what_is_made() {
    let from = things();
    let source = [from.path().join("things")];
    let there = |program: &str| {
        let found = std::process::Command::new(program).arg("--help").output();
        found.is_ok()
    };
    for kind in ALL {
        let to = tempfile::tempdir().unwrap();
        let archive = make(&source, to.path(), kind, None).unwrap().path;
        let (program, arguments): (_, &[&str]) = match kind {
            New::Tar(_) => ("tar", &["-tf"]),
            _ => ("7z", &["t", "-bd"]),
        };
        if there(program) {
            let mut command = std::process::Command::new(program);
            let output = command.args(arguments).arg(&archive).output().unwrap();
            let said = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{kind:?}: {said}");
        }
    }
}

#[test]
fn passwords_are_needed_and_checked() {
    let from = things();
    let source = [from.path().join("things")];
    for kind in [New::Zip, New::Seven] {
        let to = tempfile::tempdir().unwrap();
        let archive = make(&source, to.path(), kind, Some("sésame")).unwrap().path;
        let out = tempfile::tempdir().unwrap();
        let without = unpack(&archive, out.path(), None);
        assert!(
            matches!(without, Err(Error::Password { wrong: false })),
            "{kind:?}: {without:?}"
        );
        let wrong = unpack(&archive, out.path(), Some("other"));
        assert!(
            matches!(wrong, Err(Error::Password { wrong: true })),
            "{kind:?}: {wrong:?}"
        );
        assert!(is_empty(out.path()), "nothing is left of the failures");
        unpack(&archive, out.path(), Some("sésame")).unwrap();
        assert_eq!(seen(out.path()), seen(from.path()));
    }
    let tar = make(&source, from.path(), New::Tar(None), Some("x"));
    assert!(matches!(tar, Err(Error::Unsupported(_))));
}

#[test]
fn several_files_get_a_folder_and_nothing_is_replaced() {
    let from = tempfile::tempdir().unwrap();
    let files = ["a", "b"].map(|name| from.path().join(name));
    for file in &files {
        fs::write(file, "new").unwrap();
    }
    let archive = make(&files, from.path(), New::Zip, None).unwrap().path;
    let again = make(&files, from.path(), New::Zip, None).unwrap().path;
    assert_eq!(again.file_name(), Some(OsStr::new("made (2).zip")));

    let out = tempfile::tempdir().unwrap();
    fs::write(out.path().join("made"), "old").unwrap();
    let done = unpack(&archive, out.path(), None).unwrap();
    assert_eq!(done.path, out.path().join("made (2)"));
    assert_eq!(fs::read_to_string(done.path.join("a")).unwrap(), "new");
    assert_eq!(fs::read_to_string(out.path().join("made")).unwrap(), "old");

    let single = make(&files[..1], out.path(), New::Zip, None).unwrap().path;
    fs::write(out.path().join("a"), "old").unwrap();
    let done = unpack(&single, out.path(), None).unwrap();
    assert_eq!(done.path, out.path().join("a (2)"));
}

/// A `tar` with names and links nobody should trust.
fn hostile(entries: &[(&str, ::tar::EntryType, &str)]) -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("hostile.tar");
    let mut builder = ::tar::Builder::new(File::create(&path).unwrap());
    for (name, kind, content) in entries {
        let mut header = ::tar::Header::new_gnu();
        // The checked way to set a name refuses such ones.
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o4777);
        let is_link = kind.is_symlink() || kind.is_hard_link();
        if is_link {
            header.as_old_mut().linkname[..content.len()].copy_from_slice(content.as_bytes());
        }
        let data = if is_link { "" } else { content };
        header.set_size(data.len() as u64);
        header.set_cksum();
        builder.append(&header, data.as_bytes()).unwrap();
    }
    builder.into_inner().unwrap().flush().unwrap();
    (folder, path)
}

#[test]
fn nothing_is_written_outside_the_folder() {
    use ::tar::EntryType::{Fifo, Link, Regular, Symlink};
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret");
    fs::write(&secret, "mine").unwrap();
    let target = outside.path().to_str().unwrap();
    let absolute = secret.to_str().unwrap();
    let (_folder, archive) = hostile(&[
        ("ok", Regular, "fine"),
        ("../escaped", Regular, "x"),
        ("a/../../escaped", Regular, "x"),
        (absolute, Regular, "x"),
        // Through a link to a folder outside.
        ("door", Symlink, target),
        ("door/secret", Regular, "x"),
        ("way", Symlink, target),
        ("way/new", Symlink, "anywhere"),
        // Another name for a file outside, to write to later.
        ("same", Link, absolute),
        ("same", Regular, "x"),
        ("other", Link, "../../../../../etc/passwd"),
        ("pipe", Fifo, ""),
    ]);
    let around = tempfile::tempdir().unwrap();
    let into = around.path().join("into");
    fs::create_dir(&into).unwrap();
    let done = unpack(&archive, &into, None).unwrap();
    assert_eq!(done.path, into.join("hostile"));
    assert_eq!(fs::read_to_string(&secret).unwrap(), "mine");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(around.path()).unwrap().count(), 1);
    assert!(!into.join("escaped").exists());
    assert!(!done.path.join("door").is_symlink());
    assert!(!done.path.join("other").exists());
    assert!(!done.path.join("pipe").exists());
    let mode = fs::metadata(done.path.join("ok")).unwrap().mode();
    assert_eq!(mode & 0o7000, 0, "no program gets the rights of its owner");
    assert!(done.skipped >= 6, "{}", done.skipped);
}

#[test]
fn hard_links_stay_within_the_archive() {
    use ::tar::EntryType::{Link, Regular, Symlink};
    let (_folder, archive) = hostile(&[
        ("d/a", Regular, "content"),
        ("d/b", Link, "d/a"),
        ("d/c", Symlink, "a"),
        ("d/e", Link, "d/c"),
    ]);
    let out = tempfile::tempdir().unwrap();
    let done = unpack(&archive, out.path(), None).unwrap();
    assert_eq!(done.skipped, 0);
    assert_eq!(fs::read_to_string(done.path.join("b")).unwrap(), "content");
    assert_eq!(done.path.join("e").read_link().unwrap(), Path::new("a"));
}

#[test]
fn cancelling_leaves_nothing_behind() {
    let from = things();
    let source = [from.path().join("things")];
    for kind in ALL {
        let to = tempfile::tempdir().unwrap();
        let mut watch = Patience {
            most: Some(3),
            ..Patience::default()
        };
        let stem = OsStr::new("made");
        let made = compress(&source, to.path(), stem, kind, None, &mut watch);
        assert!(matches!(made, Err(Error::Cancelled)), "{kind:?}: {made:?}");
        assert!(is_empty(to.path()));

        let archive = make(&source, from.path(), kind, None).unwrap().path;
        let mut watch = Patience {
            most: Some(1),
            ..Patience::default()
        };
        let done = extract(&archive, to.path(), None, &mut watch);
        assert!(matches!(done, Err(Error::Cancelled)), "{kind:?}: {done:?}");
        assert!(is_empty(to.path()));
    }
}

#[test]
fn damaged_archives_are_told_apart() {
    let from = things();
    let source = [from.path().join("things")];
    for kind in ALL {
        let path = make(&source, from.path(), kind, None).unwrap().path;
        let whole = fs::read(&path).unwrap();
        fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        let out = tempfile::tempdir().unwrap();
        let done = unpack(&path, out.path(), None);
        assert!(matches!(done, Err(Error::Damaged(_))), "{kind:?}: {done:?}");
        assert!(is_empty(out.path()));
    }
    let empty = from.path().join("empty.tar");
    fs::write(&empty, [0; 1024]).unwrap();
    let done = unpack(&empty, from.path(), None);
    assert!(matches!(done, Err(Error::Empty)), "{done:?}");
}

#[test]
fn one_compressed_file_is_unpacked_beside_it() {
    let folder = tempfile::tempdir().unwrap();
    for (codec, name) in [
        (Codec::Gzip, "notes.txt.gz"),
        (Codec::Bzip2, "notes.txt.bz2"),
        (Codec::Xz, "notes.txt.xz"),
        (Codec::Zstd, "notes.txt.zst"),
    ] {
        let into = tempfile::tempdir_in(folder.path()).unwrap();
        let path = into.path().join(name);
        let mut writer = codec.writer(File::create(&path).unwrap()).unwrap();
        writer.write_all(b"hello").unwrap();
        writer.finish().unwrap();
        let done = unpack(&path, into.path(), None).unwrap();
        assert_eq!(done.path, into.path().join("notes.txt"));
        assert_eq!(fs::read_to_string(done.path).unwrap(), "hello");
    }
}

#[test]
fn names_that_are_no_text_only_go_into_a_tar() {
    use std::os::unix::ffi::OsStrExt as _;
    let folder = tempfile::tempdir().unwrap();
    let odd = folder.path().join(OsStr::from_bytes(b"odd\xff"));
    fs::write(&odd, "x").unwrap();
    let odd = [odd];
    for kind in [New::Zip, New::Seven] {
        let made = make(&odd, folder.path(), kind, None);
        assert!(matches!(made, Err(Error::Name(_))), "{made:?}");
    }
    let made = make(&odd, folder.path(), New::Tar(None), None).unwrap();
    let out = tempfile::tempdir().unwrap();
    let done = unpack(&made.path, out.path(), None).unwrap();
    assert_eq!(done.path.file_name(), odd[0].file_name());
}

#[test]
fn installed_programs_unpack_the_rest() {
    let from = things();
    let source = [from.path().join("things")];
    for password in [None, Some("secret")] {
        let archive = make(&source, from.path(), New::Seven, password).unwrap();
        // By its name nobody but another program knows it.
        let foreign = from.path().join("foreign.cab");
        fs::rename(&archive.path, &foreign).unwrap();
        let out = tempfile::tempdir().unwrap();
        let done = unpack(&foreign, out.path(), password);
        if matches!(done, Err(Error::NoTool(_))) {
            return;
        }
        let done = done.unwrap();
        assert_eq!(done.path, out.path().join("things"));
        assert_eq!(done.skipped, 0);
        assert_eq!(seen(&done.path), seen(&source[0]));
        if password.is_some() {
            let empty = tempfile::tempdir().unwrap();
            for (given, wrong) in [(None, false), (Some("no"), true)] {
                let done = unpack(&foreign, empty.path(), given);
                let Err(Error::Password { wrong: is }) = done else {
                    panic!("{done:?}");
                };
                assert_eq!(is, wrong);
            }
            assert!(is_empty(empty.path()));
        }
    }
}

#[test]
fn a_star_in_a_name_stands_for_nothing_else() {
    let from = things();
    let folder = from.path().join("into *");
    fs::create_dir(&folder).unwrap();
    for (name, content) in [("g*", "star"), ("gz", "other")] {
        let file = from.path().join(content);
        fs::write(&file, content).unwrap();
        let made = make(&[file], from.path(), New::Seven, None).unwrap();
        fs::rename(made.path, from.path().join(name).with_extension("cab")).unwrap();
    }
    let archive = from.path().join("g*.cab");
    let done = unpack(&archive, &folder, None);
    if matches!(done, Err(Error::NoTool(_))) {
        return;
    }
    assert_eq!(done.unwrap().path, folder.join("star"));
    let names: Vec<_> = fs::read_dir(&folder).unwrap().flatten().collect();
    assert_eq!(names.len(), 1);
    assert!(fs::read_dir(from.path()).unwrap().flatten().all(|entry| {
        let name = entry.file_name().into_string().unwrap();
        !name.starts_with("into g") && !name.starts_with(".extracting")
    }));
}

#[test]
fn a_name_without_end_does_not_fill_the_memory() {
    let folder = tempfile::tempdir().unwrap();
    let archive = folder.path().join("long.tar.gz");
    let out = flate2::write::GzEncoder::new(
        fs::File::create(&archive).unwrap(),
        flate2::Compression::fast(),
    );
    let mut builder = ::tar::Builder::new(out);
    let mut header = ::tar::Header::new_gnu();
    header.set_entry_type(::tar::EntryType::GNULongName);
    header.set_size(64 << 20);
    header.set_cksum();
    let name = std::io::Read::take(std::io::repeat(b'a'), 64 << 20);
    builder.append(&header, name).unwrap();
    builder.into_inner().unwrap().finish().unwrap();
    let done = unpack(&archive, folder.path(), None);
    assert!(
        matches!(&done, Err(Error::Damaged(words)) if words.contains("no end")),
        "{done:?}"
    );
}

#[test]
fn large_files_and_long_names_fit_in_a_tar() {
    let folder = tempfile::tempdir().unwrap();
    let top = folder.path().join("top");
    let deep = top.join("d".repeat(200)).join("e".repeat(200));
    fs::create_dir_all(&deep).unwrap();
    for index in 0..3 {
        fs::write(deep.join(format!("{index}")), vec![index; 3 << 20]).unwrap();
    }
    let top = [top];
    let made = make(&top, folder.path(), New::Tar(None), None).unwrap();
    assert_eq!(
        list(&made.path, None, &mut Patience::default())
            .unwrap()
            .len(),
        6,
        "what is skipped does not count as a name"
    );
    let out = tempfile::tempdir().unwrap();
    let done = unpack(&made.path, out.path(), None).unwrap();
    assert_eq!(seen(&done.path), seen(&top[0]));
}
