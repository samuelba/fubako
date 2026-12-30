//! Draws the window with made-up folders, without a display. With `FUBAKO_PREVIEW=<folder>` the
//! pictures are written there to look at.

use fubako_core::bookmarks::Bookmark;
use fubako_core::entry::Link;
use fubako_core::ops::{Conflict, Request, Trouble};
use fubako_core::{Entry, Error, Location};
use fubako_ui::Palette;
use iced::Size;

use super::folder::Pick;
use super::folder::tests::entry;
use super::jobs::{self, Job, Purpose, Question};
use super::keys::Command;
use super::{App, Message, pathbar, sidebar, style};
use crate::storage::views::Mode;

const WINDOW: Size = Size::new(1180.0, 760.0);

fn typed(folder: &Location, name: &str, content_type: &str, size: u64) -> Entry {
    Entry {
        content_type: content_type.into(),
        size: Some(size),
        modified: Some(1_796_000_000 + i64::try_from(size % 9_000_000).unwrap()),
        ..entry(folder, name)
    }
}

/// A folder with a file of many kinds.
fn files(folder: &Location) -> Vec<Entry> {
    let mut link = entry(folder, "latest/");
    link.link = Some(Link {
        target: "projects".into(),
        broken: false,
    });
    let mut broken = entry(folder, "old backup");
    broken.link = Some(Link {
        target: "/mnt/gone".into(),
        broken: true,
    });
    broken.content_type = "inode/symlink".into();
    let mut files = vec![
        entry(folder, "projects/"),
        entry(folder, "Reisen 2026/"),
        link,
        broken,
    ];
    files.push(entry(folder, ".config/"));
    for (name, content_type, size) in [
        ("annual report.pdf", "application/pdf", 2_340_000),
        ("budget.xlsx", "application/vnd.ms-excel", 48_200),
        (
            "holiday in the mountains with everyone.jpg",
            "image/jpeg",
            6_120_000,
        ),
        ("interview.flac", "audio/flac", 88_000_000),
        (
            "letter.odt",
            "application/vnd.oasis.opendocument.text",
            21_000,
        ),
        ("main.rs", "text/rust", 4_096),
        ("notes.md", "text/markdown", 912),
        (
            "photos_from_the_garden_party_2026-08-14.tar.zst",
            "application/x-zstd-compressed-tar",
            734_000_000,
        ),
        ("setup.sh", "application/x-shellscript", 1_800),
        (
            "talk.odp",
            "application/vnd.oasis.opendocument.presentation",
            9_400_000,
        ),
        ("trailer.mkv", "video/x-matroska", 1_420_000_000),
        ("文箱.txt", "text/plain", 12),
    ] {
        files.push(typed(folder, name, content_type, size));
    }
    files
}

pub fn demo(palette: Palette) -> App {
    let documents = Location::local("/srv/documents");
    let (mut app, _) = App::new(vec![documents.clone()], Vec::new());
    app.palette = palette;
    app.theme = style::theme(palette);
    app.bookmarks = ["/srv/projects", "/srv/photos/2026"]
        .map(|path| Bookmark::new(Location::local(path)))
        .into();
    app.sections = sidebar::sections(&app.bookmarks);
    let tab = app.tab_mut();
    tab.folder.size = Size::new(WINDOW.width - sidebar::WIDTH, WINDOW.height - 80.0);
    tab.free = Some(139_000_000_000);
    tab.fill(files(&documents));
    app
}

fn render(app: &App, name: &str) {
    render_at(app, name, WINDOW);
}

fn render_at(app: &App, name: &str, size: Size) {
    let settings = iced::Settings::default();
    let mut simulator = iced_test::Simulator::with_size(settings, size, app.view());
    let snapshot = simulator.snapshot(&app.theme).expect("the window draws");
    let Ok(folder) = std::env::var("FUBAKO_PREVIEW") else {
        return;
    };
    let folder = std::path::Path::new(&folder);
    // The snapshot names its file after the renderer too, as `<name>-<renderer>.png`, and
    // compares with one that is there.
    for old in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let old_name = old.file_name().to_string_lossy().into_owned();
        if old_name.starts_with(&format!("{name}-")) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let saved = snapshot.matches_image(folder.join(name));
    assert!(saved.expect("the picture saves"));
}

#[tokio::test]
async fn the_grid_draws_in_both_schemes() {
    for (palette, name) in [(Palette::DARK, "grid-dark"), (Palette::LIGHT, "grid-light")] {
        let mut app = demo(palette);
        app.tab_mut().folder.pick(5, Pick::Only);
        render(&app, name);
    }
}

#[tokio::test]
async fn the_list_draws_in_both_schemes() {
    for (palette, name) in [(Palette::DARK, "list-dark"), (Palette::LIGHT, "list-light")] {
        let mut app = demo(palette);
        let _ = app.command(Command::Show(Mode::List));
        app.tab_mut().folder.pick(5, Pick::Only);
        app.tab_mut().folder.pick(7, Pick::Range);
        render(&app, name);
    }
}

#[tokio::test]
async fn tabs_and_typing_draw() {
    let mut app = demo(Palette::DARK);
    let _ = app.open_tab_behind(Location::local("/srv/photos/2026"));
    let _ = app.open_tab_behind(Location::from_uri("trash:///").unwrap());
    let _ = app.type_name("t".to_owned());
    render(&app, "typing");
}

#[tokio::test]
async fn the_path_bar_draws_completions_and_errors() {
    let mut app = demo(Palette::DARK);
    let _ = app.edit_path(Some("/srv/documents/".to_owned()));
    let folder = Location::local("/srv/documents");
    let listed = pathbar::Event::Listed(folder.clone(), Ok(files(&folder)));
    let _ = app.update(Message::Path(listed));
    let _ = app.update(Message::Path(pathbar::Event::Edited(
        "/srv/documents/l".to_owned(),
    )));
    render(&app, "path-completions");
    let gone = Location::local("/srv/documents/lost");
    let _ = app.update(Message::PathDone);
    let number = app.paths_asked;
    let _ = app.update(Message::PathFound(number, gone, Err(Error::NotFound)));
    render(&app, "path-error");
}

#[tokio::test]
async fn folders_without_files_say_why() {
    let mut app = demo(Palette::DARK);
    app.tab_mut()
        .fill(vec![entry(&Location::local("/srv/documents"), ".hidden")]);
    render(&app, "empty");
    app.tab_mut().folder.fail(Error::Denied);
    render(&app, "denied");
}

#[tokio::test]
async fn a_small_window_still_works() {
    let mut app = demo(Palette::DARK);
    app.tab_mut().folder.resize(Size::new(560.0, 320.0));
    render_at(&app, "small", super::MIN_SIZE);
}

/// An operation that does nothing, for what is shown of it.
fn job(app: &mut App, into: &str) -> jobs::Id {
    app.next_job += 1;
    let request = Request::Copy {
        files: vec![Location::local("/srv/a"), Location::local("/srv/b")],
        into: Location::local(into),
    };
    app.jobs
        .push(Job::new(app.next_job, &request, Purpose::Plain));
    app.next_job
}

#[tokio::test]
async fn operations_and_their_questions_draw() {
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        let (first, second) = (job(&mut app, "/mnt/backup"), job(&mut app, "/mnt/usb"));
        for id in [first, second] {
            let _ = app.update(Message::JobShown(id));
        }
        let progress = fubako_core::ops::Progress {
            name: "a".to_owned(),
            files: 3,
            bytes: 1_300_000_000,
            total: Some((12, 3_100_000_000)),
        };
        let _ = app.update(Message::Job(first, jobs::Event::Progress(progress)));
        let _ = app.update(Message::Job(second, jobs::Event::Waiting));
        let _ = app.toast_with(
            "“notes.md” moved to the trash".to_owned(),
            Some(("Undo", Command::Undo)),
        );
        render(&app, &format!("jobs-{scheme}"));

        let folder = Location::local("/srv/documents");
        let conflict = Conflict {
            same: false,
            source: typed(&folder, "budget.xlsx", "application/vnd.ms-excel", 52_000),
            target: typed(&folder, "budget.xlsx", "application/vnd.ms-excel", 48_200),
        };
        let (reply, _answer) = jobs::Reply::channel();
        app.jobs[0].question = Some(Question::Conflict {
            conflict: Box::new(conflict),
            for_all: true,
            reply,
        });
        render(&app, &format!("conflict-{scheme}"));
        let (reply, _answer) = jobs::Reply::channel();
        app.jobs[0].question = Some(Question::Trouble {
            trouble: Trouble {
                file: folder.join("old backup"),
                error: Error::Denied,
                untrashable: false,
            },
            reply,
        });
        render(&app, &format!("trouble-{scheme}"));
    }
}

#[tokio::test]
async fn deleting_for_good_and_renaming_draw() {
    let mut app = demo(Palette::DARK);
    app.tab_mut().folder.pick(8, Pick::Only);
    let _ = app.command(Command::Rename);
    let _ = app.update(Message::NameEdited("notes.md".to_owned()));
    render(&app, "rename");
    let _ = app.command(Command::Show(Mode::List));
    render(&app, "rename-list");
    app.renaming = None;
    let _ = app.command(Command::Delete);
    render(&app, "delete");
}
