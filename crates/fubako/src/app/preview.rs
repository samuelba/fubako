//! Draws the window with made-up folders, without a display. With `FUBAKO_PREVIEW=<folder>` the
//! pictures are written there to look at.

use fubako_core::bookmarks::Bookmark;
use fubako_core::entry::Link;
use fubako_core::ops::{Conflict, Request, Trouble};
use fubako_core::{Entry, Error, Location};
use fubako_ui::Palette;
use iced::{Point, Size};

use super::folder::Pick;
use super::folder::tests::entry;
use super::jobs::{self, Job, Purpose, Question};
use super::keys::Command;
use super::prompt::{self, Prompt};
use super::{App, Message, menu, pathbar, sidebar, style};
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
        .push(Job::new(app.next_job, &request.into(), Purpose::Plain));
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

fn open_menu(app: &mut App, position: Option<usize>, at: Point) {
    let event = super::files::Event::Menu(position, at);
    let id = app.tab().id;
    let _ = app.update(Message::Files(id, event));
}

#[tokio::test]
async fn menus_draw_in_both_schemes() {
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        open_menu(&mut app, Some(0), Point::new(420.0, 160.0));
        render(&app, &format!("menu-folder-{scheme}"));
        open_menu(&mut app, Some(9), Point::new(1100.0, 700.0));
        let _ = app.update(Message::Menu(menu::Event::Over(menu::Level::Menu, 1)));
        render(&app, &format!("menu-file-{scheme}"));
        open_menu(&mut app, None, Point::new(700.0, 500.0));
        render(&app, &format!("menu-background-{scheme}"));
    }
    let mut app = demo(Palette::DARK);
    app.tab_mut().folder.resize(Size::new(560.0, 320.0));
    open_menu(&mut app, Some(0), Point::new(200.0, 160.0));
    render_at(&app, "menu-small", super::MIN_SIZE);
}

#[tokio::test]
async fn prompts_draw_in_both_schemes() {
    use fubako_core::apps::App as Program;
    use fubako_core::details::{Amount, Details};
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        app.tab_mut().folder.pick(5, Pick::Only);
        let entry = app.tab().folder.selection()[0].clone();
        let _ = app.command(Command::Compress);
        render(&app, &format!("prompt-compress-{scheme}"));

        let _ = app.command(Command::OpenWith);
        let programs = ["Archive Manager", "Calculator", "Files", "Text Editor"];
        let programs = programs.map(|name| Program {
            id: name.to_owned(),
            name: name.to_owned(),
            icon: None,
        });
        let event = prompt::Event::Programs(programs.into());
        let _ = app.update(Message::Prompt(app.prompts, event));
        render(&app, &format!("prompt-open-with-{scheme}"));

        app.show_prompt(Prompt::Run(Box::new(entry.clone())));
        render(&app, &format!("prompt-run-{scheme}"));

        app.prompt = None;
        let _ = app.command(Command::Properties);
        let details = Details {
            owner: Some("root".to_owned()),
            group: Some("users".to_owned()),
            mode: Some(0o644),
            created: Some(1_790_000_000),
            accessed: Some(1_795_000_000),
            may_change: true,
            ..Details::default()
        };
        let amount = Amount {
            files: 1,
            bytes: 48_200,
            ..Amount::default()
        };
        for event in [
            prompt::Event::Entry(Ok(Box::new(entry))),
            prompt::Event::Details(Ok(details)),
            prompt::Event::Measured(amount, true),
        ] {
            let _ = app.update(Message::Prompt(app.prompts, event));
        }
        render(&app, &format!("prompt-properties-{scheme}"));
        render_at(&app, &format!("prompt-small-{scheme}"), super::MIN_SIZE);
        app.prompt = None;

        let id = job(&mut app, "/srv");
        let (reply, _answer) = jobs::Reply::channel();
        let archive = Location::local("/srv/documents/photos.zip");
        let _ = app.update(Message::Job(
            id,
            jobs::Event::Password(archive, true, reply),
        ));
        render(&app, &format!("password-{scheme}"));
    }
}

#[tokio::test]
async fn a_folder_open_as_root_warns() {
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        let etc = Location::from_uri("admin:///etc").unwrap();
        let _ = app.open_tab(etc.clone());
        app.tab_mut().fill(files(&etc));
        render(&app, &format!("root-{scheme}"));
    }
}
