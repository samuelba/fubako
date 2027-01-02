use std::fs;
use std::io::Cursor;
use std::os::unix::fs::PermissionsExt as _;

use backhand::{FilesystemWriter, NodeHeader};
use tempfile::TempDir;

use super::*;
use crate::{Location, list};

struct Bench {
    folder: TempDir,
    thumbnails: Thumbnails,
}

impl Bench {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let cache = folder.path().join("cache");
        let thumbnails = Thumbnails::with(cache, [folder.path().join("thumbnailers")]);
        Self { folder, thumbnails }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn photo(&self, name: &str, width: u32, height: u32) {
        let red = image::Rgb([200, 30, 20]);
        let photo = image::RgbImage::from_pixel(width, height, red);
        photo
            .save_with_format(self.path(name), image::ImageFormat::Png)
            .unwrap();
    }

    fn entry(&self, name: &str) -> Entry {
        let file = Location::local(self.path(name));
        list::entry(&file, &gio::Cancellable::new()).unwrap()
    }

    fn get(&self, name: &str, size: Size) -> Option<Picture> {
        let entry = self.entry(name);
        self.thumbnails.get(&entry, size, &gio::Cancellable::new())
    }

    fn appimage_icon(&self, name: &str) -> Option<Picture> {
        let mut entry = self.entry(name);
        entry.content_type = appimage::TYPE.into();
        self.thumbnails
            .get(&entry, Size::Normal, &gio::Cancellable::new())
    }

    fn cached(&self, folder: &str) -> Vec<PathBuf> {
        let entries = fs::read_dir(self.path("cache").join(folder));
        let entries = entries.into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).collect()
    }

    fn failures(&self) -> usize {
        self.cached(concat!("fail/fubako-", env!("CARGO_PKG_VERSION")))
            .len()
    }

    /// Describes a thumbnailer that runs `script` with the file, the picture, the size and the
    /// address of the file.
    fn describe(&mut self, script: &str) {
        let folder = self.path("thumbnailers");
        fs::create_dir_all(&folder).unwrap();
        let text = format!(
            "[Thumbnailer Entry]\nTryExec=sh\nExec=sh -c '{script}' sh %i %o %s %u\n\
             MimeType=application/pdf;\n"
        );
        fs::write(folder.join("test.thumbnailer"), text).unwrap();
        self.thumbnails = Thumbnails::with(self.path("cache"), [folder]);
    }
}

enum Part<'a> {
    File(&'a str, &'a [u8]),
    Link(&'a str, &'a str),
}

/// A program for a machine with this many bits that does nothing, with these files in it.
fn appimage(bits: u8, parts: &[Part]) -> Vec<u8> {
    let header = NodeHeader::default();
    let mut files = FilesystemWriter::default();
    for part in parts {
        let (Part::File(path, _) | Part::Link(path, _)) = part;
        let folder = Path::new(path).parent().unwrap();
        files.push_dir_all(folder, header).unwrap();
        match part {
            Part::File(path, bytes) => files.push_file(Cursor::new(*bytes), path, header),
            Part::Link(path, target) => files.push_symlink(target, path, header),
        }
        .unwrap();
    }
    let mut packed = Cursor::new(Vec::new());
    files.write(&mut packed).unwrap();

    // The files come after the table of sections, here two of 40 bytes from 64 on.
    let mut program = vec![0; 64 + 2 * 40];
    program[..4].copy_from_slice(b"\x7fELF");
    let (class, table, sections) = if bits == 64 { (2, 40, 58) } else { (1, 32, 46) };
    program[4] = class;
    program[table] = 64;
    program[sections] = 40;
    program[sections + 2] = 2;
    program.extend(packed.into_inner());
    program
}

/// Containers often do not allow it.
fn can_shut_in() -> bool {
    let run = std::process::Command::new("/usr/bin/bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
        .output();
    run.is_ok_and(|run| run.status.success())
}

#[test]
fn photos_are_made_small_and_kept() {
    let bench = Bench::new();
    bench.photo("a b.png", 600, 300);
    let made = bench.get("a b.png", Size::Large).unwrap();
    assert_eq!((made.width, made.height), (256, 128));
    assert_eq!(made.pixels[..4], [200, 30, 20, 255]);
    let [kept] = bench.cached("large").try_into().unwrap();
    assert_eq!(kept.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    // By the name other programs look for.
    let uri = Location::local(bench.path("a b.png")).file().uri();
    let name = glib::compute_checksum_for_string(glib::ChecksumType::Md5, &uri).unwrap();
    assert_eq!(kept.file_stem().unwrap(), &*name);
    assert_eq!(bench.get("a b.png", Size::Large), Some(made.clone()));
    assert_eq!(
        bench.get("a b.png", Size::Normal),
        Some(made),
        "a larger one"
    );
    assert!(bench.cached("normal").is_empty());
}

#[test]
fn a_changed_file_gets_a_new_picture() {
    let bench = Bench::new();
    bench.photo("a.png", 400, 400);
    let before = bench.entry("a.png");
    bench.get("a.png", Size::Normal).unwrap();
    bench.photo("a.png", 400, 100);
    let file = fs::File::options().write(true).open(bench.path("a.png"));
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    file.unwrap().set_modified(later).unwrap();
    assert_eq!(bench.get("a.png", Size::Normal).unwrap().height, 32);
    // What was listed before the change does not spoil the picture of the file as it is now.
    let cancellable = gio::Cancellable::new();
    let _ = bench.thumbnails.get(&before, Size::Normal, &cancellable);
    assert_eq!(bench.get("a.png", Size::Normal).unwrap().height, 32);
}

#[test]
fn what_cannot_be_read_is_tried_once() {
    let bench = Bench::new();
    fs::write(bench.path("broken.jpg"), "\u{1}no photo").unwrap();
    let mut broken = bench.entry("broken.jpg");
    broken.content_type = "image/jpeg".into();
    let cancellable = gio::Cancellable::new();
    for _ in 0..2 {
        let made = bench.thumbnails.get(&broken, Size::Normal, &cancellable);
        assert_eq!(made, None);
        assert_eq!(bench.failures(), 1);
    }
    fs::write(bench.path("notes.txt"), "text").unwrap();
    assert_eq!(bench.get("notes.txt", Size::Normal), None);
    assert_eq!(bench.failures(), 1, "nobody expects one of a text");
}

#[test]
fn drawings_read_no_other_files() {
    let bench = Bench::new();
    bench.photo("other.png", 10, 10);
    let other = bench.path("other.png");
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
        width="40" height="20"><rect width="20" height="20" fill="#0000ff"/>
        <image x="20" width="20" height="20" xlink:href="{}"/></svg>"##,
        other.display()
    );
    fs::write(bench.path("a.svg"), svg).unwrap();
    let made = bench.get("a.svg", Size::Normal).unwrap();
    assert_eq!((made.width, made.height), (128, 64));
    assert_eq!(made.pixels[..4], [0, 0, 255, 255]);
    let right = 4 * (128 * 32 + 100);
    assert_eq!(made.pixels[right + 3], 0, "the photo is left out");
}

#[test]
fn small_pictures_are_not_blown_up() {
    let bench = Bench::new();
    bench.photo("icon.png", 16, 16);
    let made = bench.get("icon.png", Size::Normal).unwrap();
    assert_eq!((made.width, made.height), (16, 16));
}

#[test]
fn appimages_show_the_icon_of_their_program() {
    let bench = Bench::new();
    bench.photo("icon.png", 300, 300);
    let photo = fs::read(bench.path("icon.png")).unwrap();
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">
        <rect width="20" height="10" fill="#0000ff"/></svg>"##;
    let red = [200, 30, 20, 255];
    let cases: [(&str, Vec<Part>, [u8; 4]); 4] = [
        ("within", vec![Part::File(".DirIcon", &photo)], red),
        (
            "linked",
            vec![
                Part::Link(".DirIcon", "paint.png"),
                Part::Link("paint.png", "usr/share/paint.png"),
                Part::Link("usr/share/paint.png", "../icons/./paint.png"),
                Part::File("usr/icons/paint.png", &photo),
            ],
            red,
        ),
        (
            "drawn",
            vec![
                Part::Link(".DirIcon", "paint.svg"),
                Part::File("paint.svg", svg),
            ],
            [0, 0, 255, 255],
        ),
        ("old", vec![Part::File(".DirIcon", &photo)], red),
    ];
    for (name, parts, color) in cases {
        let bits = if name == "old" { 32 } else { 64 };
        fs::write(bench.path(name), appimage(bits, &parts)).unwrap();
        let made = bench.appimage_icon(name).expect(name);
        assert_eq!(made.width, 128, "{name}");
        assert_eq!(made.pixels[..4], color, "{name}");
    }
    assert_eq!(bench.cached("normal").len(), 4);
}

#[test]
fn appimages_without_an_icon_keep_that_of_their_kind() {
    let bench = Bench::new();
    let whole = appimage(64, &[Part::File("AppRun", b"#!/bin/sh")]);
    let circle = [Part::Link(".DirIcon", "a"), Part::Link("a", ".DirIcon")];
    let outside = [Part::Link(".DirIcon", "../../../etc/hostname")];
    for (name, bytes) in [
        ("none", whole.clone()),
        ("circle", appimage(64, &circle)),
        ("outside", appimage(64, &outside)),
        ("text", appimage(64, &[Part::File(".DirIcon", b"no icon")])),
        ("cut", whole[..100].to_vec()),
        ("short", whole[..10].to_vec()),
    ] {
        fs::write(bench.path(name), bytes).unwrap();
        assert_eq!(bench.appimage_icon(name), None, "{name}");
    }
    assert_eq!(bench.failures(), 6);
}

#[test]
fn thumbnailers_see_only_the_file_and_no_network() {
    if !can_shut_in() {
        return;
    }
    let mut bench = Bench::new();
    bench.photo("doc.pdf", 64, 32);
    fs::write(bench.path("secret"), "x").unwrap();
    let secret = bench.path("secret");
    let script = format!(
        "test ! -e {} && test ! -e /home && test ! -e /etc/passwd && \
         test $(tail -n +3 /proc/net/dev | grep -vc lo:) = 0 && \
         ! (echo x >> $1) 2>/dev/null && \
         test $3 = 256 && test $4 = file://$1 && cp $1 $2",
        secret.display()
    );
    bench.describe(&script);
    let mut entry = bench.entry("doc.pdf");
    entry.content_type = "application/pdf".into();
    let cancellable = gio::Cancellable::new();
    let made = bench.thumbnails.get(&entry, Size::Large, &cancellable);
    let made = made.expect("the thumbnailer saw too much or too little");
    assert_eq!((made.width, made.height), (64, 32));
}

#[test]
fn a_thumbnailer_ends_with_the_interest_in_it() {
    if !can_shut_in() {
        return;
    }
    let mut bench = Bench::new();
    fs::write(bench.path("doc.pdf"), "%PDF-1.4").unwrap();
    bench.describe("sleep 30");
    let mut entry = bench.entry("doc.pdf");
    entry.content_type = "application/pdf".into();
    let cancellable = gio::Cancellable::new();
    let started = std::time::Instant::now();
    std::thread::scope(|scope| {
        let looking = scope.spawn(|| bench.thumbnails.get(&entry, Size::Large, &cancellable));
        std::thread::sleep(std::time::Duration::from_millis(100));
        cancellable.cancel();
        assert_eq!(looking.join().unwrap(), None);
    });
    assert!(started.elapsed().as_secs() < 5);
    assert_eq!(bench.failures(), 0, "it did not fail");
}

/// Looks at the files in `FUBAKO_THUMBS` with the thumbnailers of this system.
#[test]
#[ignore = "depends on what is installed"]
fn the_systems_thumbnailers_work_shut_in() {
    let bench = Bench::new();
    let folders = glib::system_data_dirs();
    let folders = folders.iter().map(|folder| folder.join("thumbnailers"));
    let thumbnails = Thumbnails::with(bench.path("cache"), folders);
    let samples = Location::local(std::env::var_os("FUBAKO_THUMBS").unwrap());
    let cancellable = gio::Cancellable::new();
    for entry in list::list(&samples, &cancellable).unwrap() {
        let started = std::time::Instant::now();
        let made = thumbnails.get(&entry, Size::Large, &cancellable);
        let kind = &entry.content_type;
        println!("{} {kind}: {made:?} {:?}", entry.name, started.elapsed());
    }
}
