//! Draws the window with made-up folders, without a display. With `FUBAKO_PREVIEW=<folder>` the
//! pictures are written there to look at.

use std::sync::{Mutex, MutexGuard, PoisonError};

use fubako_core::apps::Icon;
use fubako_core::bookmarks::Bookmark;
use fubako_core::content::audio::Audio;
use fubako_core::content::color::color;
use fubako_core::details::Amount;
use fubako_core::entry::Link;
use fubako_core::launcher::{self, Launcher, Look};
use fubako_core::ops::{Conflict, Request, Trouble};
use fubako_core::search::Outcome;
use fubako_core::sieve::Rule;
use fubako_core::space::Space;
use fubako_core::thumbs::Picture;
use fubako_core::{Entry, Error, Guard, Location};
use fubako_ui::art::Art;
use fubako_ui::{Palette, Scheme};
use iced::{Point, Size};

use super::changes::Confirm;
use super::folder::Pick;
use super::folder::tests::entry;
use super::glance::{self, Content};
use super::jobs::{self, Job, Purpose, Question};
use super::keys::Command;
use super::opening::Runnable;
use super::programs::{Choice, Program};
use super::prompt::{self, Prompt};
use super::tab::{self, Found};
use super::thumbs::Thumb;
use super::{App, Message, icons, menu, pathbar, sidebar};
use crate::chooser::{Ask, Extra, Filter, What};
use crate::storage::views::{Columns, Mode};

pub const WINDOW: Size = Size::new(1180.0, 760.0);

fn typed(folder: &Location, name: &str, content_type: &str, size: u64) -> Entry {
    Entry {
        content_type: content_type.into(),
        size: Some(size),
        modified: Some(1_796_000_000 - i64::try_from(size % 9_000_000).unwrap()),
        created: Some(1_790_000_000 - i64::try_from(size % 9_000_000).unwrap()),
        owner: Some("ada".into()),
        group: Some("users".into()),
        mode: Some(0o644),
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
    let (app, _) = App::new(vec![documents], &[]);
    furnished(app, palette)
}

/// Fills the folder `app` shows, and what is around it.
fn furnished(mut app: App, palette: Palette) -> App {
    let documents = app.tab().location().clone();
    let light = palette == Palette::LIGHT;
    app.system_scheme = Some(if light { Scheme::Light } else { Scheme::Dark });
    app.restyle();
    app.bookmarks = ["/srv/projects", "/srv/photos/2026"]
        .map(|path| Bookmark::new(Location::local(path)))
        .into();
    app.list_places();
    let space = Space {
        total: 500_000_000_000,
        free: 139_000_000_000,
    };
    for disk in [app.home.clone(), Location::local("/")] {
        app.measured(disk, Some(space));
    }
    let tab = app.tab_mut();
    tab.folder.size = Size::new(WINDOW.width - sidebar::WIDTH, WINDOW.height - 80.0);
    tab.free = Some(139_000_000_000);
    tab.fill(files(&documents));
    app
}

/// Looks for `text` and finds a few files.
pub fn found(app: &mut App, text: &str) {
    found_by(app, Command::Search, text);
}

fn found_by(app: &mut App, search: Command, text: &str) {
    let _ = app.command(search);
    let _ = app.update(Message::SearchTyped(text.to_owned()));
    let _ = app.tab_mut().search_now();
    let here = Location::local("/srv/documents");
    let entries = vec![
        typed(&here, "report.pdf", "application/pdf", 2_340_000),
        entry(&here.join("a"), "reports/"),
        typed(&here.join("a/reports"), "report.txt", "text/plain", 912),
        typed(
            &here.join("projects/2026/spring"),
            "final report.odt",
            "application/vnd.oasis.opendocument.text",
            48_000,
        ),
    ];
    let event = (
        app.tab().generation(),
        tab::Event::Search(Found::Found(entries)),
    );
    let _ = app.update(Message::Tab(app.tab().id, event));
}

/// A made-up photo: a sky over hills.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // colors from 0 to 255
fn photo(width: u32, height: u32) -> Picture {
    let pixel = |x: u32, y: u32| {
        let (x, y) = (x as f32 / width as f32, y as f32 / height as f32);
        let hill = 0.62 + 0.12 * (x * 7.0).sin();
        if y > hill {
            [46, 92, 60, 255]
        } else {
            [(90.0 + 140.0 * y) as u8, (140.0 + 60.0 * y) as u8, 214, 255]
        }
    };
    Picture {
        width,
        height,
        pixels: (0..height)
            .flat_map(|y| (0..width).flat_map(move |x| pixel(x, y)))
            .collect(),
    }
}

fn with_pictures(palette: Palette) -> App {
    let mut app = demo(palette);
    let documents = Location::local("/srv/documents");
    for (name, width, height) in [
        ("holiday in the mountains with everyone.jpg", 256, 171),
        ("trailer.mkv", 256, 144),
        ("annual report.pdf", 181, 256),
    ] {
        let thumb = Thumb::new(photo(width, height), 256);
        app.thumbs.put(documents.join(name), thumb);
    }
    app
}

#[tokio::test]
async fn pictures_take_the_place_of_icons() {
    let mut app = with_pictures(Palette::DARK);
    let _ = app.command(Command::Zoom(1));
    render(&app, "pictures-grid");
    let mut app = with_pictures(Palette::LIGHT);
    let _ = app.command(Command::Show(Mode::List));
    render(&app, "pictures-list");
}

#[tokio::test]
async fn launchers_show_their_program_and_ask_for_trust() {
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        let folder = Location::local("/srv/applications");
        let file = |name: &str| typed(&folder, name, launcher::TYPE, 300);
        let mut files = vec![file("org.Waiting.desktop"), file("org.Plain.desktop")];
        for (name, icon) in [
            ("Wide Painter", photo(128, 72)),
            ("Calculator", photo(64, 64)),
        ] {
            let named = Icon::Named(vec![name.to_owned()]);
            let picture = icons::Picture::Pixels(Thumb::new(icon, 0));
            app.launchers.put(named.clone(), picture);
            files.push(Entry {
                folded: fubako_core::fold::fold(name),
                launcher: Some(Box::new(Launcher {
                    name: name.to_owned(),
                    icon: Some(named),
                })),
                ..file(&format!("appimagekit_{name}.desktop"))
            });
        }
        let waiting = Box::new(files[0].clone());
        app.tab_mut().fill(files);
        let names: Vec<&str> = (0..4)
            .map(|at| app.tab().folder.entry(at).title())
            .collect();
        let sorted = [
            "Calculator",
            "org.Plain.desktop",
            "org.Waiting.desktop",
            "Wide Painter",
        ];
        assert_eq!(names, sorted);
        render(&app, &format!("launchers-grid-{scheme}"));
        let _ = app.command(Command::Show(Mode::List));
        render(&app, &format!("launchers-list-{scheme}"));
        let waits = Launcher {
            name: "Waiting".to_owned(),
            icon: None,
        };
        let path = "/srv/applications/org.Waiting.desktop".into();
        let look = Look::Untrusted(waits, path, None);
        let _ = app.update(Message::Launcher(waiting, Ok(look)));
        render(&app, &format!("prompt-launch-{scheme}"));
    }
}

fn press(app: &mut App, letter: &str, modifiers: iced::keyboard::Modifiers) {
    use iced::keyboard::{Key, key};
    let physical = key::Physical::Unidentified(key::NativeCode::Unidentified);
    let key = Key::Character(letter.into());
    let _ = app.update(Message::Key(key, physical, modifiers, None));
}

fn render(app: &App, name: &str) {
    render_at(app, name, WINDOW);
}

fn render_at(app: &App, name: &str, size: Size) {
    render_after(app, name, size, &[]);
}

/// To be held by a test while it has a window: Vulkan's loader crashes when two threads load the
/// drivers at once.
pub fn alone() -> MutexGuard<'static, ()> {
    static DRAWING: Mutex<()> = Mutex::new(());
    DRAWING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Draws the window after the button went down at the first point, and the pointer to the others.
fn render_after(app: &App, name: &str, size: Size, points: &[Point]) {
    use iced::mouse::{Button, Event as Mouse};
    let _alone = alone();
    let settings = iced::Settings::default();
    let mut simulator = iced_test::Simulator::with_size(settings, size, app.view());
    for (index, position) in points.iter().copied().enumerate() {
        simulator.point_at(position);
        let event = if index == 0 {
            Mouse::ButtonPressed(Button::Left)
        } else {
            Mouse::CursorMoved { position }
        };
        let _ = simulator.simulate([iced::Event::Mouse(event)]);
    }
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
async fn the_columns_of_the_list_and_their_menu_draw() {
    use fubako_core::sort::SortBy;
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        app.window = WINDOW;
        let _ = app.command(Command::Show(Mode::List));
        let columns = [
            SortBy::Owner,
            SortBy::Group,
            SortBy::Permissions,
            SortBy::Octal,
        ];
        let columns = columns
            .into_iter()
            .fold(Columns::default(), Columns::toggled);
        let _ = app.update(Message::ShowColumns(columns));
        render(&app, &format!("list-columns-{scheme}"));
        let _ = app.update(Message::HeaderMenu(Point::new(620.0, 64.0)));
        render(&app, &format!("menu-header-{scheme}"));
    }
}

/// The trash with two files in it.
pub fn in_trash(palette: Palette) -> App {
    let mut app = demo(palette);
    app.window = WINDOW;
    let trash = Location::from_uri("trash:///").unwrap();
    let _ = app.go(trash.clone(), super::tab::Way::To);
    let files = [("letter.txt", "letter.2.txt"), ("plan.pdf", "plan.pdf")];
    let files = files.map(|(name, called)| Entry {
        location: trash.join(called),
        trashed: Some(fubako_core::entry::Trashed {
            from: std::path::Path::new("/srv/documents").join(name),
            at: None,
        }),
        ..entry(&trash, name)
    });
    app.tab_mut().fill(files.into());
    app
}

#[tokio::test]
async fn the_trash_has_a_banner() {
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = in_trash(palette);
        render(&app, &format!("trash-{scheme}"));
        app.tab_mut().folder.select_all();
        render(&app, &format!("trash-selected-{scheme}"));
        let _ = app.command(Command::TogglePanes);
        for width in [1180.0, 640.0, 420.0] {
            let size = Size::new(width, 480.0);
            render_at(&app, &format!("trash-panes-{width}-{scheme}"), size);
        }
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
    app.settings.complete_files = true;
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
async fn renaming_many_files_draws() {
    use super::prompt::rename::{Edit, Mode as Way};
    let edit = |app: &mut App, edit| {
        let event = prompt::Event::Rename(edit);
        let _ = app.update(Message::Prompt(app.prompts, event));
    };
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        app.tab_mut().folder.pick(3, Pick::Only);
        app.tab_mut().folder.pick(9, Pick::Range);
        let _ = app.command(Command::Rename);
        edit(&mut app, Edit::Find("e".to_owned()));
        edit(&mut app, Edit::With("E".to_owned()));
        render(&app, &format!("rename-replace-{scheme}"));
        edit(&mut app, Edit::Mode(Way::Pattern));
        edit(&mut app, Edit::Pattern("Summer {n}".to_owned()));
        render(&app, &format!("rename-number-{scheme}"));
        edit(&mut app, Edit::Pattern("Sum/mer".to_owned()));
        render(&app, &format!("rename-wrong-{scheme}"));
    }
}

#[tokio::test]
async fn servers_and_devices_draw_in_both_schemes() {
    use super::connect::tests::{ask, connecting, login, stick};
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = connecting(palette);
        let _ = app.update(Message::Devices(vec![stick(Some("/media/stick"))]));
        let full = Space {
            total: 32_000_000_000,
            free: 900_000_000,
        };
        let _ = app.update(Message::Measured(
            Location::local("/media/stick"),
            Some(full),
        ));
        render(&app, &format!("connect-waits-{scheme}"));
        let answer = ask(&mut app, login(false));
        render(&app, &format!("connect-login-{scheme}"));
        drop(answer);
        let answer = ask(&mut app, login(true));
        render(&app, &format!("connect-wrong-{scheme}"));
        drop(answer);
        let mut app = demo(palette);
        app.settings.servers = vec!["smb://nas/photos".into(), "sftp://me@web/srv/www".into()];
        let _ = app.update(Message::ConnectTo);
        render(&app, &format!("connect-server-{scheme}"));
        app.prompt = None;
        let _ = app.go(
            Location::from_uri("smb://nas/photos").unwrap(),
            super::tab::Way::To,
        );
        app.tab_mut().folder.fail(fubako_core::Error::NotMounted);
        render(&app, &format!("connect-failed-{scheme}"));
    }
}

#[tokio::test]
async fn sync_badges_draw_in_both_schemes() {
    use super::sync::tests::syncing;
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = syncing(palette);
        app.tab_mut().folder.pick(3, Pick::Only);
        render(&app, &format!("sync-grid-{scheme}"));
        let _ = app.command(Command::Show(Mode::List));
        app.tab_mut().folder.clear_selection();
        render(&app, &format!("sync-list-{scheme}"));
        open_menu(&mut app, None, Point::new(500.0, 200.0));
        render(&app, &format!("sync-menu-{scheme}"));
    }
}

#[tokio::test]
async fn files_kept_from_the_user_have_a_badge() {
    use super::sync::tests::syncing;
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = syncing(palette);
        let mut entries = app.tab().folder.entries().to_vec();
        let guards = [Guard::ReadOnly, Guard::Closed].into_iter().cycle();
        for (entry, guard) in entries.iter_mut().zip(guards).take(12) {
            entry.guard = Some(guard);
        }
        app.tab_mut().fill(entries);
        app.tab_mut().folder.pick(3, Pick::Only);
        render(&app, &format!("guard-grid-{scheme}"));
        let _ = app.command(Command::Show(Mode::List));
        render(&app, &format!("guard-list-{scheme}"));
    }
}

#[tokio::test]
async fn pins_and_favorites_have_a_badge() {
    use super::sync::tests::syncing;
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = syncing(palette);
        let mut entries = app.tab().folder.entries().to_vec();
        for entry in entries.iter_mut().skip(1).step_by(3) {
            entry.pinned = true;
            entry.guard = Some(Guard::ReadOnly);
        }
        let favorites = entries.iter().skip(1).step_by(2);
        let favorites = favorites.map(|entry| entry.location.clone()).collect();
        app.tab_mut().fill(entries);
        let _ = app.update(Message::Favorites(Ok(favorites)));
        open_menu(&mut app, Some(0), Point::new(500.0, 200.0));
        render(&app, &format!("pins-grid-{scheme}"));
        app.menu = None;
        let _ = app.command(Command::Show(Mode::List));
        render(&app, &format!("pins-list-{scheme}"));
    }
}

#[tokio::test]
async fn the_favorites_draw() {
    use fubako_core::places::Place;
    let mut app = demo(Palette::DARK);
    let _ = app.update(Message::Go(Place::Favorites.location().unwrap()));
    app.tab_mut().fill(Vec::new());
    render(&app, "favorites-none");
    let folder = Location::local("/srv/photos/2026");
    let mut entries = files(&Location::local("/srv/documents"));
    entries.truncate(7);
    entries.extend([entry(&folder, "Summer/"), entry(&folder, "plan.txt")]);
    let all = entries.iter().map(|entry| entry.location.clone()).collect();
    app.tab_mut().fill(entries);
    let _ = app.update(Message::Favorites(Ok(all)));
    let _ = app.command(Command::Show(Mode::List));
    render(&app, "favorites-list");
}

#[tokio::test]
async fn two_panes_draw_in_both_schemes() {
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        app.tab_mut().folder.pick(3, Pick::Only);
        let _ = app.command(Command::TogglePanes);
        let projects = Location::local("/srv/projects");
        let _ = app.go(projects.clone(), super::tab::Way::To);
        app.tab_mut().fill(files(&projects));
        let _ = app.command(Command::Show(Mode::List));
        for tab in &mut app.tabs {
            tab.folder.resize(Size::new(484.0, 620.0));
        }
        app.tab_mut().folder.pick(5, Pick::Only);
        render(&app, &format!("panes-{scheme}"));
    }
}

/// The pictures in `docs/screenshots`.
#[tokio::test]
async fn the_readme_is_illustrated() {
    use fubako_sync::Status;
    let holiday = "holiday in the mountains with everyone.jpg";
    let documents = Location::local("/srv/documents");
    let pictures = |app: &mut App| {
        for (name, width, height) in [(holiday, 256, 171), ("trailer.mkv", 256, 144)] {
            let thumb = Thumb::new(photo(width, height), 256);
            app.thumbs.put(documents.join(name), thumb);
        }
    };
    let mut states = [Status::Synced; 16];
    (states[2], states[10], states[14]) = (Status::Syncing, Status::Ignored, Status::Waiting);
    let mut app = super::sync::tests::syncing_as(Palette::DARK, &states);
    pictures(&mut app);
    let content = Content::Picture(Thumb::new(photo(640, 427), 640), Some((6000, 4003)));
    glance_at(&mut app, holiday, content);
    render(&app, "readme-window");

    let mut app = demo(Palette::LIGHT);
    pictures(&mut app);
    let _ = app.command(Command::TogglePanes);
    let projects = Location::local("/srv/projects");
    let _ = app.go(projects.clone(), super::tab::Way::To);
    app.tab_mut().fill(files(&projects));
    let _ = app.command(Command::Show(Mode::List));
    for tab in &mut app.tabs {
        tab.folder.resize(Size::new(484.0, 620.0));
    }
    open_menu(&mut app, Some(7), Point::new(760.0, 250.0));
    render(&app, "readme-panes");
}

#[tokio::test]
async fn searches_draw() {
    let mut app = demo(Palette::DARK);
    let _ = app.command(Command::Search);
    render(&app, "search-begins");
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        found(&mut app, "report");
        app.tab_mut().folder.pick(1, Pick::Only);
        render(&app, &format!("search-{scheme}"));
    }
    let mut app = demo(Palette::DARK);
    found(&mut app, "report");
    render(&app, "search-running");
    let _ = app.update(Message::SearchTyped("nowhere".to_owned()));
    let _ = app.tab_mut().search_now();
    let done = Found::Done(Ok(Outcome::default()));
    let event = (app.tab().generation(), tab::Event::Search(done));
    let _ = app.update(Message::Tab(app.tab().id, event));
    render(&app, "search-nothing");
}

#[tokio::test]
async fn a_bookmark_draws_while_it_is_dragged() {
    for (palette, name) in [(Palette::DARK, "drag-dark"), (Palette::LIGHT, "drag-light")] {
        let mut app = demo(palette);
        let paths = [
            "/srv/projects",
            "/srv/photos/2026",
            "/srv/music",
            "/srv/work",
        ];
        app.bookmarks = paths
            .map(|path| Bookmark::new(Location::local(path)))
            .into();
        app.list_places();
        let points = [(60.0, 399.0), (70.0, 420.0), (74.0, 470.0)];
        let points = points.map(|(x, y)| Point::new(x, y));
        render_after(&app, name, WINDOW, &points);
    }
}

#[tokio::test]
async fn a_tab_draws_while_it_is_dragged() {
    for (palette, name) in [(Palette::DARK, "tabs-dark"), (Palette::LIGHT, "tabs-light")] {
        let mut app = demo(palette);
        for path in ["/srv/photos/2026", "/srv/projects"] {
            let _ = app.open_tab_behind(Location::local(path));
        }
        let points = [(260.0, 66.0), (300.0, 70.0), (720.0, 80.0)];
        let points = points.map(|(x, y)| Point::new(x, y));
        render_after(&app, name, WINDOW, &points);
    }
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

/// A dialog for another program.
fn asking(palette: Palette, ask: Ask) -> App {
    let (mut app, _) = App::choosing(ask);
    let _ = app.go(Location::local("/srv/documents"), super::tab::Way::To);
    furnished(app, palette)
}

#[tokio::test]
async fn dialogs_for_other_programs_draw() {
    const SIZE: Size = Size::new(940.0, 640.0);
    let filter = |name: &str, rule: &str| Filter {
        name: name.into(),
        rules: vec![Rule::Name(rule.into())],
    };
    let extra = |label: &str, options: &[&str]| Extra {
        id: label.into(),
        label: label.into(),
        options: options
            .iter()
            .map(|it| ((*it).into(), (*it).into()))
            .collect(),
        chosen: "true".into(),
    };
    let save = Ask {
        what: What::Save {
            name: "report.pdf".into(),
        },
        title: "Save As".into(),
        filters: vec![filter("PDF documents", "*.pdf"), filter("All files", "*")],
        extras: vec![
            extra("Open when done", &[]),
            extra("Quality", &["High", "Low"]),
        ],
        ..Ask::default()
    };
    let mut app = asking(Palette::DARK, save.clone());
    render_at(&app, "save-dark", SIZE);
    render_at(&app, "save-small", super::MIN_SIZE);
    let there = Location::local("/srv/documents/annual report.pdf");
    app.confirm = Some(Confirm::Replace(there.clone(), String::new(), None));
    render_at(&app, "save-replace", SIZE);
    let end = Some("/home/me/.bashrc".to_owned());
    app.confirm = Some(Confirm::Replace(there, String::new(), end));
    render_at(&app, "save-link", SIZE);
    let names = [
        "report.pdf",
        "a rather long name of a picture.jpg",
        "c",
        "d",
        "e",
        "f",
    ];
    let all = Ask {
        what: What::SaveAll {
            names: names.map(|name| name.as_bytes().to_vec()).to_vec(),
        },
        ..Ask::default()
    };
    render_at(&asking(Palette::DARK, all), "save-all", SIZE);

    let folder = |several| Ask {
        what: What::Folders { several },
        accept: Some("_Extract".into()),
        ..Ask::default()
    };
    let mut app = asking(Palette::LIGHT, folder(false));
    render_at(&app, "folder-light", SIZE);
    app.tab_mut().folder.pick(1, Pick::Only);
    render_at(&app, "folder-picked", SIZE);
    app.tab_mut()
        .fill(vec![entry(&Location::local("/srv/documents"), "a")]);
    render_at(&app, "folder-none", SIZE);

    let mut app = asking(Palette::LIGHT, Ask::default());
    app.tab_mut().folder.pick(5, Pick::Only);
    render_at(&app, "open-light", SIZE);
    app.tab_mut().folder.pick(7, Pick::Toggle);
    render_at(&app, "open-many", SIZE);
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
        app.tab_mut().folder.pick(12, Pick::Only);
        let files = app.selected_files().into_iter().collect();
        let (at, script) = (Point::new(600.0, 60.0), Some(Runnable::Script));
        let _ = app.update(Message::MenuReady(app.menus, at, false, files, script));
        render(&app, &format!("menu-script-{scheme}"));
        open_menu(&mut app, None, Point::new(700.0, 500.0));
        render(&app, &format!("menu-background-{scheme}"));
    }
    let mut app = demo(Palette::DARK);
    let _ = app.update(Message::StepMenu(Location::local("/srv")));
    let _ = app.update(Message::PlaceMenuAt(Point::new(270.0, 30.0)));
    render(&app, "menu-path");
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        app.window = WINDOW;
        let _ = app.update(Message::MainMenu);
        let _ = app.update(Message::Menu(menu::Event::Over(menu::Level::Menu, 1)));
        render(&app, &format!("menu-main-{scheme}"));
        app.window = super::MIN_SIZE;
        let _ = app.command(Command::Menu);
        render_at(&app, &format!("menu-main-small-{scheme}"), super::MIN_SIZE);
        app.menu = None;
        found_by(&mut app, Command::SearchEverywhere, "report");
        render(&app, &format!("search-everywhere-{scheme}"));
    }
    app.menu = None;
    app.tab_mut().folder.resize(Size::new(560.0, 320.0));
    open_menu(&mut app, Some(0), Point::new(200.0, 160.0));
    render_at(&app, "menu-small", super::MIN_SIZE);
}

#[tokio::test]
async fn prompts_draw_in_both_schemes() {
    use fubako_core::details::{Amount, Details};
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        app.tab_mut().folder.pick(5, Pick::Only);
        let entry = app.tab().folder.selection()[0].clone();
        let _ = app.command(Command::Compress);
        render(&app, &format!("prompt-compress-{scheme}"));

        let _ = app.command(Command::OpenWith);
        let programs = ["Archive Manager", "Calculator", "Files", "Text Editor"];
        let programs = programs.map(Program::named);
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
        let editor = Program::named("Text Editor").drawn(Art::Text);
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        for event in [
            prompt::Event::Usual(Some(editor.clone())),
            prompt::Event::SumDone(Ok(sum.to_owned())),
        ] {
            let _ = app.update(Message::Prompt(app.prompts, event));
        }
        render(&app, &format!("prompt-properties-{scheme}"));

        let _ = app.update(Message::Prompt(app.prompts, prompt::Event::ChangeUsual));
        let choice = Choice {
            listed: vec![editor, Program::named("Viewer")],
            others: ["Archive Manager", "Calculator", "Files"]
                .map(Program::named)
                .into(),
            has_usual: true,
        };
        for event in [
            prompt::Event::Choice(0, choice, None),
            prompt::Event::PickProgram("Viewer.desktop".to_owned()),
        ] {
            let _ = app.update(Message::Prompt(app.prompts, event));
        }
        render(&app, &format!("prompt-kind-{scheme}"));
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
async fn settings_and_the_notice_of_a_release_draw() {
    use super::release::{Stage, Step};
    use super::settings::Edit;
    use crate::storage::settings::{Action, For};
    use fubako_update::Version;
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let mut app = demo(palette);
        app.settings.actions = vec![Action {
            name: "Shrink pictures".to_owned(),
            command: "mogrify -resize 50% {files}".to_owned(),
            shown_for: For::Files,
            endings: vec!["png".to_owned(), "jpg".to_owned()],
        }];
        let found = Ok(Some(Version::new(0, 2, 0)));
        let _ = app.update(Message::Release(Step::Looked { asked: true, found }));
        render(&app, &format!("release-{scheme}"));
        for (section, name) in super::settings::sections() {
            let _ = app.show_settings(section);
            let stands = Edit::Stands(super::settings::on_cosmic(), None);
            let _ = app.update(Message::Prompt(app.prompts, prompt::Event::Setting(stands)));
            render(&app, &format!("settings-{name}-{scheme}"));
            if scheme == "dark" {
                render_at(&app, &format!("settings-{name}-small"), super::MIN_SIZE);
            }
        }
        let _ = app.show_settings(super::settings::Section::Actions);
        for edit in [
            Edit::Action(Some(0)),
            Edit::ActionCommand("sh -c 'mogrify {files}'".to_owned()),
        ] {
            let _ = app.update(Message::Prompt(app.prompts, prompt::Event::Setting(edit)));
        }
        render(&app, &format!("settings-action-{scheme}"));
        let _ = app.show_settings(super::settings::Section::Shortcuts);
        let record = super::settings::record(Command::Up);
        let _ = app.update(Message::Prompt(app.prompts, prompt::Event::Setting(record)));
        press(&mut app, "t", iced::keyboard::Modifiers::CTRL);
        render(&app, &format!("settings-keys-{scheme}"));
        app.prompt = None;
        app.release.stage = Stage::Installed(Version::new(0, 2, 0));
        render_at(&app, &format!("release-small-{scheme}"), super::MIN_SIZE);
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

fn glancing(palette: Palette, name: &str, content: Content) -> App {
    let mut app = with_pictures(palette);
    glance_at(&mut app, name, content);
    app
}

fn glance_at(app: &mut App, name: &str, content: Content) {
    app.window = WINDOW;
    app.tab_mut().folder.size.width -= 320.0;
    let position = app
        .tab()
        .folder
        .position(&Location::local("/srv/documents").join(name));
    app.tab_mut().folder.pick(position.unwrap(), Pick::Only);
    let _ = app.command(Command::TogglePreview);
    let _ = app.update(Message::Glanced(app.glance_number(), Content::Nothing));
    let _ = app.update(Message::Glanced(app.glance_number(), content));
}

#[tokio::test]
async fn the_preview_draws_what_is_in_files() {
    const CODE: &str = "//! Starts the app.\n\nuse std::process::ExitCode;\n\nfn main() -> ExitCode {\n    let name = \"文箱\"; // what it is called\n    println!(\"{name} is ready after {} steps\", 42);\n    ExitCode::SUCCESS\n}\n";
    const WORDS: &str = "# Notes\n\nSome *words* with `code` and a [link](https://example.org).\n\n- one\n- two\n\n```sh\nmake install\n```\n\n> A quote.\n";
    let photo = || Thumb::new(photo(640, 427), 640);
    let archive = [
        ("photos/", 0),
        ("photos/garden/cake.jpg", 3_400_000),
        ("photos/garden/lanterns at night.jpg", 2_100_000),
        ("photos/index.html", 1_200),
        ("read me.txt", 300),
    ];
    let archive = archive.map(|(path, size)| fubako_archive::Item {
        path: path.into(),
        kind: if path.ends_with('/') {
            fubako_archive::Kind::Folder
        } else {
            fubako_archive::Kind::File
        },
        size,
        modified: None,
        mode: None,
    });
    for (palette, scheme) in [(Palette::DARK, "dark"), (Palette::LIGHT, "light")] {
        let audio = Audio {
            title: Some("A walk in the rain".to_owned()),
            artist: Some("The Fireflies".to_owned()),
            length: Some(187),
            bitrate: Some(912),
            ..Audio::default()
        };
        let amount = Amount {
            files: 1204,
            folders: 86,
            bytes: 3_200_000_000,
            closed: 0,
        };
        let contents = [
            (
                "holiday in the mountains with everyone.jpg",
                "photo",
                Content::Picture(photo(), Some((6000, 4003))),
            ),
            (
                "main.rs",
                "code",
                Content::Text {
                    pieces: color(CODE, "main.rs", scheme == "dark"),
                    whole: false,
                },
            ),
            (
                "notes.md",
                "markdown",
                Content::Markdown {
                    items: iced::widget::markdown::parse(WORDS).collect(),
                    whole: true,
                },
            ),
            (
                "interview.flac",
                "audio",
                Content::Audio(Box::new(audio), None),
            ),
            (
                "photos_from_the_garden_party_2026-08-14.tar.zst",
                "archive",
                Content::Archive(glance::listing(archive.to_vec())),
            ),
            ("projects", "folder", Content::Folder(amount, false)),
            (
                "budget.xlsx",
                "failed",
                Content::Failed("It could not be read".to_owned()),
            ),
        ];
        for (name, picture, content) in contents {
            let app = glancing(palette, name, content);
            render(&app, &format!("glance-{picture}-{scheme}"));
        }
    }
    let mut app = demo(Palette::DARK);
    app.tab_mut().folder.size.width = 440.0;
    let _ = app.command(Command::TogglePreview);
    render_at(&app, "glance-none", Size::new(760.0, 500.0));
}
