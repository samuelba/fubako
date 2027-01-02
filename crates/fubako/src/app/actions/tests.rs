use std::path::Path;

use fubako_core::details::Amount;
use fubako_core::launcher::{self, Launcher, Look};
use fubako_core::ops::Change;
use iced::Size;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named, Physical};

use super::super::archives::Secret;
use super::super::files::Event;
use super::super::jobs::{self, Job, Question};
use super::super::opening::{Runnable, Runs};
use super::super::preview::{demo, in_trash};
use super::*;
use crate::app::folder::tests::entry;
use crate::storage::settings::{Action, For, Packing};

fn app() -> App {
    let mut app = demo(fubako_ui::Palette::DARK);
    app.window = Size::new(1180.0, 760.0);
    app
}

fn press(app: &mut App, key: Key, modifiers: Modifiers) {
    let physical = Physical::Code(Code::KeyA);
    let _ = app.update(Message::Key(key, physical, modifiers, None));
}

fn named(app: &mut App, key: Named) {
    press(app, Key::Named(key), Modifiers::empty());
}

fn select(app: &mut App, names: &[&str]) {
    let folder = &mut app.tab_mut().folder;
    folder.clear_selection();
    for name in names {
        let place = (0..folder.len()).find(|at| folder.entry(*at).name == *name);
        folder.pick(place.unwrap(), super::super::folder::Pick::Toggle);
    }
}

fn right_click(app: &mut App, name: Option<&str>) {
    let folder = &app.tab().folder;
    let place = name.map(|name| {
        (0..folder.len())
            .find(|at| folder.entry(*at).name == name)
            .unwrap()
    });
    let event = Event::Menu(place, Point::new(300.0, 200.0));
    let id = app.tab().id;
    let _ = app.update(Message::Files(id, event));
}

#[tokio::test]
async fn programs_changed_from_the_menu_do_not_lead_to_properties() {
    let mut app = app();
    let _ = app.update(Message::EditPrograms("inode/directory".into()));
    assert!(matches!(app.prompt, Some(Prompt::Kind(_))));
    named(&mut app, Named::Escape);
    assert!(app.prompt.is_none(), "it came from no properties");
}

#[tokio::test]
async fn a_right_click_selects_the_file_it_is_for() {
    let mut app = app();
    select(&mut app, &["main.rs", "notes.md"]);
    right_click(&mut app, Some("notes.md"));
    assert_eq!(app.selected_files().len(), 2, "one of the selected");
    right_click(&mut app, Some("talk.odp"));
    assert_eq!(app.selected_files().len(), 1);
    assert!(app.menu.is_some());
    named(&mut app, Named::Escape);
    assert!(app.menu.is_none());
    assert_eq!(app.selected_files().len(), 1, "Escape was for the menu");
    right_click(&mut app, None);
    assert_eq!(app.selected_files().len(), 0);
}

#[tokio::test]
async fn keys_go_through_the_menu_and_choose() {
    let mut app = app();
    select(&mut app, &["notes.md"]);
    let id = app.tab().id;
    let _ = app.update(Message::Files(id, Event::MenuByKey(Point::ORIGIN)));
    press(&mut app, Key::Character("r".into()), Modifiers::empty());
    assert!(app.menu.is_none());
    assert!(app.renaming.is_some(), "Rename is the only one with R");
}

#[tokio::test]
async fn late_programs_are_not_for_the_next_menu() {
    let mut app = app();
    right_click(&mut app, Some("notes.md"));
    let first = app.menus;
    right_click(&mut app, Some("talk.odp"));
    let before = format!("{:?}", app.menu);
    let offer = Offer::Programs(Vec::new(), Vec::new(), None);
    let _ = app.update(Message::Offered(first, offer.clone()));
    assert_eq!(format!("{:?}", app.menu), before);
    let _ = app.update(Message::Offered(app.menus, offer));
    assert_ne!(format!("{:?}", app.menu), before);
}

#[tokio::test]
async fn files_are_pinned_unless_all_of_them_are() {
    let mut app = app();
    let mut entries = app.tab().folder.entries().to_vec();
    for entry in &mut entries {
        entry.pinned = entry.name == "notes.md";
    }
    app.tab_mut().fill(entries);
    assert_eq!(app.tab().folder.entry(0).name, "notes.md");
    let offers = |app: &App, label: &str| format!("{:?}", app.menu).contains(label);
    right_click(&mut app, Some("notes.md"));
    assert!(offers(&app, "Unpin") && !offers(&app, "Pin to Top"));
    select(&mut app, &["notes.md", "main.rs"]);
    right_click(&mut app, Some("main.rs"));
    assert!(offers(&app, "Pin to Top") && !offers(&app, "Unpin"));
}

#[tokio::test]
async fn a_folder_is_listed_again_once_files_in_it_are_pinned() {
    let mut app = app();
    let here = app.tab().location().clone();
    app.tab_mut().fill(Vec::new());
    app.tab_mut().listed_now();
    let pinned = |folder: Location| Message::Pinned(HashSet::from([folder]), Ok(()));
    let _ = app.update(pinned(Location::local("/elsewhere")));
    assert!(!app.tab().is_loading());
    let _ = app.update(pinned(here.clone()));
    assert!(app.tab().is_loading());
    assert!(app.toast.is_none());
    let _ = app.update(Message::Pinned(HashSet::new(), Err(Error::Denied)));
    assert!(app.toast.is_some());
}

#[tokio::test]
async fn the_favorites_are_a_list_of_files_from_anywhere() {
    let mut app = app();
    let here = app.tab().location().clone();
    let (notes, far) = (here.join("notes.md"), Location::local("/far/away/plan.txt"));
    let offers = |app: &App, label: &str| format!("{:?}", app.menu).contains(label);
    right_click(&mut app, Some("notes.md"));
    assert!(offers(&app, "Add to Favorites"));
    let _ = app.update(Message::Favorites(Ok(vec![notes.clone(), far.clone()])));
    right_click(&mut app, Some("notes.md"));
    assert!(offers(&app, "Remove from Favorites"));
    select(&mut app, &["notes.md", "main.rs"]);
    right_click(&mut app, Some("main.rs"));
    assert!(offers(&app, "Add to Favorites"), "not all of them are");

    let _ = app.update(Message::Go(Place::Favorites.location().unwrap()));
    assert_eq!(app.title(), "Favorites");
    app.tab_mut().fill(vec![
        entry(&here, "notes.md"),
        entry(&Location::local("/far/away"), "plan.txt"),
    ]);
    app.tab_mut().listed_now();
    right_click(&mut app, Some("plan.txt"));
    assert!(offers(&app, "Show in Its Folder") && offers(&app, "Rename"));
    assert!(!offers(&app, "Pin to Top"), "it is at the top of nothing");
    assert_eq!(app.beside(), Location::local("/far/away"));
    assert_eq!(app.selected_files(), [far]);
    named(&mut app, Named::Escape);
    let _ = app.command(Command::Paste);
    assert!(app.toast.take().is_some() && app.jobs.is_empty());

    let _ = app.update(Message::Favorites(Ok(vec![notes.clone()])));
    assert!(app.tab().is_loading(), "the list changed");
    app.tab_mut().listed_now();
    let _ = app.update(Message::Favorites(Ok(vec![notes])));
    assert!(!app.tab().is_loading());
    let _ = app.update(Message::Favorites(Err(Error::Denied)));
    assert!(app.toast.is_some());
}

#[tokio::test]
async fn only_favorites_that_moved_are_followed() {
    let mut app = app();
    let at = |path: &str| Location::local(path);
    let _ = app.update(Message::Favorites(Ok(vec![at("/a/b/c")])));
    let moved = |from: &str| Change::Moved(vec![(at(from), at("/x"))]);
    assert!(app.follow_favorites(&moved("/a/b")).is_some());
    assert!(app.follow_favorites(&moved("/a/bc")).is_none());
    assert!(
        app.follow_favorites(&Change::Made(vec![at("/a/b")]))
            .is_none()
    );
}

#[tokio::test]
async fn compressing_asks_for_a_name_first() {
    let mut app = app();
    select(&mut app, &["notes.md"]);
    let _ = app.command(Command::Compress);
    let number = app.prompts;
    let tell = |app: &mut App, event| {
        let _ = app.update(Message::Prompt(number, event));
    };
    let name = |app: &App| match &app.prompt {
        Some(Prompt::Compress(compress)) => compress.name.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(name(&app), "notes");
    tell(&mut app, prompt::Event::Name("a/b".to_owned()));
    tell(&mut app, prompt::Event::Submit);
    assert!(app.prompt.is_some(), "no file is called that");
    assert!(app.jobs.is_empty());
    tell(&mut app, prompt::Event::Name("mine".to_owned()));
    tell(&mut app, prompt::Event::Packing(Packing::TarZst));
    let compress = match app.prompt.take() {
        Some(Prompt::Compress(compress)) => compress,
        other => panic!("{other:?}"),
    };
    let pack = compress.into_pack();
    assert_eq!((pack.stem.as_str(), pack.password), ("mine", None));
}

#[tokio::test]
async fn escape_closes_a_prompt_and_nothing_else() {
    let mut app = app();
    select(&mut app, &["notes.md"]);
    let _ = app.command(Command::Properties);
    assert!(app.is_blocked());
    let number = app.prompts;
    let amount = Amount {
        bytes: 912,
        ..Amount::default()
    };
    let event = prompt::Event::Measured(amount, true);
    let _ = app.update(Message::Prompt(number, event));
    named(&mut app, Named::F5);
    let _ = app.update(Message::PathKey(Key::Named(Named::Escape)));
    assert!(app.prompt.is_none());
    assert_eq!(app.selected_files().len(), 1);
}

#[tokio::test]
async fn a_program_is_only_run_after_asking() {
    let mut app = app();
    select(&mut app, &["setup.sh"]);
    let entry = Box::new(app.tab().folder.selection()[0].clone());
    for runs in [Runs::Never, Runs::AtOnce] {
        let _ = app.update(Message::CanRun(entry.clone(), runs));
        assert!(app.prompt.is_none());
    }
    let _ = app.update(Message::CanRun(entry, Runs::Asked));
    assert!(matches!(app.prompt, Some(Prompt::Run(_))));
    named(&mut app, Named::Enter);
    assert!(app.prompt.is_some(), "Enter may be hit by mistake");
}

#[tokio::test]
async fn a_program_told_to_run_asks_only_where_it_is_not_trusted() {
    let mut app = app();
    select(&mut app, &["setup.sh"]);
    let entry = Box::new(app.tab().folder.selection()[0].clone());
    for in_terminal in [false, true] {
        let _ = app.update(Message::Run(entry.clone(), Runs::AtOnce, in_terminal));
        assert!(app.prompt.is_none() && app.toast.is_none());
    }
    let _ = app.update(Message::Run(entry.clone(), Runs::Never, false));
    assert!(app.prompt.is_none() && app.toast.is_some());
    let _ = app.update(Message::Run(entry, Runs::Asked, false));
    assert!(matches!(app.prompt, Some(Prompt::Run(_))));
}

/// Marks the selected file as a program.
fn mark(app: &mut App, name: &str) {
    let files = (0..app.tab().folder.len()).map(|at| {
        let file = app.tab().folder.entry(at).clone();
        let mode = if file.name == name { 0o755 } else { 0o644 };
        Entry {
            mode: Some(mode),
            ..file
        }
    });
    let files = files.collect();
    app.tab_mut().fill(files);
    select(app, &[name]);
}

#[tokio::test]
async fn the_menu_of_a_script_opens_once_it_is_known_to_be_one() {
    let mut app = app();
    mark(&mut app, "setup.sh");
    let _ = app.open_menu(Point::ORIGIN, false);
    assert!(app.menu.is_none(), "it has to be read");
    let number = app.menus;
    let ready = |app: &App, number, runs| {
        let files = app.selected_files().into_iter().collect();
        Message::MenuReady(number, Point::ORIGIN, false, files, runs)
    };
    let script = ready(&app, number, Some(Runnable::Script));
    let _ = app.update(script.clone());
    let items = format!("{:?}", app.menu.take().unwrap().items());
    assert!(items.contains("Run in Terminal") && items.contains("Open in Editor"));
    let _ = app.update(script);
    assert!(app.menu.is_none(), "another menu was opened since");

    let _ = app.open_menu(Point::ORIGIN, false);
    let late = ready(&app, app.menus, None);
    select(&mut app, &["notes.md"]);
    let _ = app.update(late);
    assert!(app.menu.is_none(), "other files are selected");

    let _ = app.open_menu(Point::ORIGIN, false);
    let items = format!("{:?}", app.menu.take().unwrap().items());
    assert!(!items.contains("Run in Terminal"));
}

#[tokio::test]
async fn selected_files_go_to_the_folder_chosen() {
    let mut app = app();
    let into = tempfile::tempdir().unwrap();
    let folder = Location::local(into.path());
    let files = vec![Location::local("/srv/documents/notes.md")];
    let chosen = |moving, folder| Message::SendInto(files.clone(), moving, folder);
    let _ = app.update(chosen(true, Ok(None)));
    assert!(app.jobs.is_empty(), "it was cancelled");
    let _ = app.update(chosen(true, Err("No window".into())));
    assert!(app.jobs.is_empty() && app.toast.is_some());
    let _ = app.update(chosen(false, Ok(Some(folder.clone()))));
    assert!(app.jobs[0].title.starts_with("Copying"), "{:?}", app.jobs);
    let _ = app.update(chosen(true, Ok(Some(folder))));
    assert!(app.jobs[1].title.starts_with("Moving"), "{:?}", app.jobs);
}

#[tokio::test]
async fn opening_a_launcher_asks_unless_it_is_trusted() {
    let mut app = app();
    select(&mut app, &["setup.sh"]);
    let entry = Box::new(Entry {
        content_type: launcher::TYPE.into(),
        ..app.tab().folder.selection()[0].clone()
    });
    for look in [Look::Trusted, Look::Other] {
        let _ = app.update(Message::Launcher(entry.clone(), Ok(look)));
        assert!(app.prompt.is_none());
    }
    for answer in [prompt::Event::Show, prompt::Event::Launch] {
        let paint = Launcher {
            name: "Paint".to_owned(),
            icon: None,
        };
        let look = Look::Untrusted(paint, "/srv/paint.desktop".into(), None);
        let _ = app.update(Message::Launcher(entry.clone(), Ok(look)));
        named(&mut app, Named::Enter);
        assert!(matches!(app.prompt, Some(Prompt::Launch(_))));
        let _ = app.update(Message::Prompt(app.prompts, answer));
        assert!(app.prompt.is_none());
    }
    let _ = app.update(Message::Launcher(entry, Err(Error::Denied)));
    assert!(app.toast.is_some());
}

#[tokio::test]
async fn an_archive_waits_for_its_password() {
    let mut app = app();
    app.jobs.push(Job::new(
        7,
        &Request::Trash(Vec::new()).into(),
        Purpose::Archive,
    ));
    let (reply, answer) = jobs::Reply::channel();
    let asked = jobs::Event::Password(Location::local("/srv/a.zip"), false, reply);
    app.confirm = Some(Confirm::Delete(Vec::new()));
    let _ = app.update(Message::Job(7, asked));
    assert_eq!(app.locked(), None, "another dialog is before it");
    let _ = app.update(Message::Dismissed);
    let locked = app.locked().map(|(who, _)| who);
    assert_eq!(locked, Some(super::super::Asking::Job(7)));
    named(&mut app, Named::Enter);
    assert!(app.question().is_some(), "nothing was typed yet");
    let _ = app.update(Message::PasswordTyped(7, Secret("open".to_owned())));
    let _ = app.update(Message::PasswordShown(7, true));
    let Some((_, Question::Password { shown, .. })) = app.question() else {
        panic!("the question is gone");
    };
    assert!(shown);
    named(&mut app, Named::Enter);
    assert_eq!(answer.try_recv().unwrap(), Some(Secret("open".to_owned())));
    assert!(app.question().is_none());
}

#[tokio::test]
async fn only_folders_of_this_computer_open_as_root() {
    assert_eq!(
        root_for(&Location::from_uri("smb://nas/a").unwrap()),
        Root::Never
    );
    assert_eq!(
        root_for(&Location::from_uri("admin:///etc").unwrap()),
        Root::Never
    );
    assert_ne!(root_for(&Location::local("/etc")), Root::Never);
}

#[tokio::test]
async fn emptying_the_trash_asks_first() {
    let mut app = app();
    let listed = |app: &App, files: &[Location]| {
        let asked = (app.tab().id, app.tab().location().clone());
        Message::TrashListed(app.prompts, asked, Ok(files.to_vec()))
    };
    let _ = app.command(Command::EmptyTrash);
    let _ = app.update(listed(&app, &[]));
    assert!(app.confirm.is_none());
    let files = vec![Location::from_uri("trash:///a").unwrap()];
    let late = listed(&app, &files);
    let _ = app.update(late.clone());
    assert_eq!(app.confirm, Some(Confirm::Delete(files)));
    let _ = app.update(Message::Dismissed);
    assert!(app.confirm.is_none() && app.jobs.is_empty());

    let close = Confirm::Close(iced::window::Id::unique());
    app.confirm = Some(close.clone());
    let _ = app.update(late.clone());
    assert_eq!(app.confirm, Some(close), "another question is open");
    app.confirm = None;
    let _ = app.go(Location::local("/srv"), Way::To);
    let _ = app.update(late);
    assert!(app.confirm.is_none(), "the user has gone on");
}

#[tokio::test]
async fn files_in_the_trash_can_go_to_another_folder() {
    let mut app = in_trash(fubako_ui::Palette::DARK);
    let _ = app.command(Command::RestoreTo);
    assert!(app.jobs.is_empty(), "nothing is selected");

    app.tab_mut().folder.select_all();
    let files = app.trashed_files();
    let names: Vec<_> = files.iter().map(|(_, from)| from.file_name()).collect();
    assert!(names.contains(&Some("letter.txt".as_ref())), "{names:?}");
    let _ = app.update(Message::RestoreInto(files.clone(), Ok(None)));
    assert!(app.jobs.is_empty(), "it was cancelled");
    let _ = app.update(Message::RestoreInto(files.clone(), Err("No window".into())));
    assert!(app.jobs.is_empty() && app.toast.is_some());

    let into = tempfile::tempdir().unwrap();
    let folder = Location::local(into.path());
    let _ = app.update(Message::RestoreInto(files, Ok(Some(folder))));
    assert!(app.jobs[0].title.starts_with("Restoring"));
}

#[test]
fn restored_files_get_their_old_names() {
    let file = Location::from_uri("trash:///a.2.txt").unwrap();
    let files = vec![(file.clone(), "/srv/old/a.txt".into())];
    let moved = super::moved_into(files, Path::new("/srv/new"));
    assert_eq!(moved, [(file, "/srv/new/a.txt".into())]);
}

#[tokio::test]
async fn a_menu_closes_when_its_folder_is_left() {
    let mut app = app();
    right_click(&mut app, Some("notes.md"));
    let _ = app.update(Message::Command(Command::Up));
    assert!(app.menu.is_none());
    let mut app = self::app();
    let _ = app.open_tab_behind(Location::local("/srv"));
    right_click(&mut app, Some("notes.md"));
    let _ = app.update(Message::Command(Command::NextTab));
    assert!(app.menu.is_none());
}

#[tokio::test]
async fn a_menu_is_only_for_the_files_it_was_opened_for() {
    let mut app = app();
    right_click(&mut app, Some("notes.md"));
    // As when a file that was just copied gets selected.
    select(&mut app, &["talk.odp"]);
    let trash = Then::Do(Message::Command(Command::Trash));
    let _ = app.after_menu(trash);
    assert!(app.menu.is_none() && app.jobs.is_empty());
    assert!(app.toast.is_some());
    right_click(&mut app, Some("talk.odp"));
    let _ = app.after_menu(Then::Do(Message::Command(Command::Rename)));
    assert!(app.renaming.is_some());
}

#[tokio::test]
async fn shortcuts_are_no_letters_of_the_menu() {
    let mut app = app();
    right_click(&mut app, Some("notes.md"));
    press(&mut app, Key::Character("r".into()), Modifiers::CTRL);
    assert!(app.menu.is_some() && app.renaming.is_none());
    press(&mut app, Key::Character("r".into()), Modifiers::empty());
    assert!(app.renaming.is_some());
    let id = app.tab().id;
    let _ = app.update(Message::Files(id, Event::MenuByKey(Point::ORIGIN)));
    assert!(app.menu.is_none() && app.renaming.is_some());
}

#[tokio::test]
async fn a_filter_shows_as_long_as_it_is_on() {
    let mut app = app();
    let _ = app.type_name("notes".to_owned());
    right_click(&mut app, Some("notes.md"));
    named(&mut app, Named::Escape);
    assert!(app.menu.is_none() && app.typed.is_some());
    named(&mut app, Named::Escape);
    assert!(app.typed.is_none());
    assert_eq!(app.tab().folder.len(), 16);
}

#[tokio::test]
async fn commands_are_for_the_files_a_list_points_to() {
    let mut app = app();
    let recent = Location::from_uri("recent:///").unwrap();
    let real = Location::local("/srv/documents/a.txt");
    let mut listed = entry(&recent, "12345");
    listed.target = Some(real.clone());
    let _ = app.go(recent, Way::To);
    app.tab_mut().fill(vec![listed]);
    app.tab_mut().folder.select_all();
    assert_eq!(app.meant(), [real]);
}

#[tokio::test]
async fn what_root_did_is_only_undone_as_root() {
    let mut app = app();
    let made = Change::Made(vec![Location::from_uri("admin:///etc/a").unwrap()]);
    app.history.record(Some(made), false, Purpose::Plain);
    let _ = app.command(Command::Undo);
    assert!(app.jobs.is_empty() && app.toast.is_some());
    let _ = app.go(Location::from_uri("admin:///etc").unwrap(), Way::To);
    let _ = app.command(Command::Undo);
    assert_eq!(app.jobs.len(), 1);
    let file = Location::from_uri("admin:///etc/a").unwrap();
    assert_eq!(App::deletion(&[file]), "Delete “a” as root for good?");
}

#[tokio::test]
async fn new_files_get_a_free_name() {
    let mut app = app();
    assert_eq!(app.free_name("notes.md"), "notes 2.md");
    assert_eq!(app.free_name("other.md"), "other.md");
    assert_eq!(app.free_name("projects"), "projects 2");
    let _ = app.update(Message::NewFile(None));
    assert_eq!(app.jobs.len(), 1);
}

#[tokio::test]
async fn the_users_own_actions_show_for_what_they_are_for() {
    let mut app = app();
    app.settings.actions = vec![Action {
        name: "Shrink".to_owned(),
        command: "true {files}".to_owned(),
        shown_for: For::Files,
        endings: vec!["jpg".to_owned()],
    }];
    right_click(&mut app, Some("holiday in the mountains with everyone.jpg"));
    assert!(format!("{:?}", app.menu).contains("Shrink"));
    right_click(&mut app, Some("notes.md"));
    assert!(!format!("{:?}", app.menu).contains("Shrink"));
}

#[tokio::test]
async fn a_place_in_the_sidebar_has_a_menu_where_it_was_clicked() {
    let mut app = app();
    let place = Location::local(Path::new("/srv/projects"));
    let _ = app.update(Message::PlaceMenu(place));
    let at = Point::new(80.0, 300.0);
    let _ = app.update(Message::PlaceMenuAt(at));
    let menu = app.menu.as_ref().unwrap();
    assert_eq!(menu.at, at);
    assert!(format!("{menu:?}").contains("Remove Bookmark"));
}

#[tokio::test]
async fn the_main_menu_opens_under_its_button_and_by_key() {
    let mut app = app();
    app.window = Size::new(900.0, 600.0);
    let _ = app.update(Message::MainMenu);
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.at.x > 880.0 && menu.at.y > pathbar::HEIGHT);
    let _ = app.update(Message::Menu(menu::Event::Dismissed));
    assert!(app.menu.is_none());
    let _ = app.command(Command::Menu);
    named(&mut app, Named::F10);
    assert!(app.menu.is_none(), "the same key closes it");
}

#[tokio::test]
async fn nothing_is_made_among_files_found() {
    let mut app = app();
    super::super::preview::found(&mut app, "report");
    let _ = app.update(Message::MainMenu);
    let offer = Offer::Templates(Vec::new());
    let _ = app.update(Message::Offered(app.menus, offer));
    let items = app.menu.as_ref().unwrap().items();
    let possible = |label: &str| {
        let is_so = |item: &Item| {
            matches!(item, Item::Entry(entry) if entry.label == label
            && !matches!(entry.does, menu::Does::Nothing))
        };
        items.iter().any(is_so)
    };
    for label in ["New Folder", contents::NEW_FILE, "Paste", "Undo"] {
        assert!(!possible(label), "{label}");
    }
    for label in ["Reload", "Search Everywhere", "Settings"] {
        assert!(possible(label), "{label}");
    }
}

#[test]
fn a_bookmark_moves_before_another_or_to_the_end() {
    let at = |path: &str| Location::local(path);
    let order = || ["/a", "/b", "/c"].map(at).into_iter();
    for (moved, before, after) in [
        ("/a", Some("/c"), ["/b", "/a", "/c"]),
        ("/c", Some("/a"), ["/c", "/a", "/b"]),
        ("/a", None, ["/b", "/c", "/a"]),
        ("/a", Some("/gone"), ["/b", "/c", "/a"]),
    ] {
        let found = super::reordered(order(), &at(moved), before.map(at).as_ref());
        assert_eq!(found, after.map(at), "{moved} {before:?}");
    }
}

#[tokio::test]
async fn a_place_is_not_bookmarked_as_well() {
    let mut app = app();
    let home = fubako_core::places::Place::Home.location().unwrap();
    let _ = app.update(Message::Bookmark(home));
    let said = app.toast.as_ref().map(|toast| toast.text.as_str());
    assert_eq!(said, Some("“Home” is in the sidebar anyway"));
}

#[tokio::test]
async fn a_folder_of_the_path_has_a_menu_of_its_own() {
    let mut app = app();
    select(&mut app, &["notes.md"]);
    let srv = Location::local("/srv");
    let menu = |app: &mut App, folder: Location| {
        let _ = app.update(Message::StepMenu(folder));
        format!("{:?}", app.menu.take().unwrap().items())
    };
    let above = menu(&mut app, srv.clone());
    for label in [
        "Open in New Tab",
        "Open in Other Pane",
        "Paste into Folder",
        "Add Bookmark",
    ] {
        assert!(above.contains(label), "{label}");
    }
    let trash = menu(&mut app, Location::from_uri("trash:///").unwrap());
    assert!(trash.contains("Empty Trash") && !trash.contains("Properties"));

    let _ = app.update(Message::At(srv.clone(), Command::Properties));
    let shown = format!("{:?}", app.prompt);
    assert!(shown.contains("Properties") && !shown.contains("notes.md"));
}

#[tokio::test]
async fn the_header_of_the_list_has_a_menu_for_its_columns() {
    use fubako_core::sort::SortBy;
    use iced::mouse::{Button, Event as Mouse};

    let mut app = app();
    let _ = app.command(Command::Show(crate::storage::views::Mode::List));
    // On a title and beside them, under the toolbar.
    for x in [400.0, 1176.0] {
        app.menu = None;
        let at = Point::new(x, 64.0);
        let _alone = crate::app::preview::alone();
        let settings = iced::Settings::default();
        let mut window = iced_test::Simulator::with_size(settings, app.window, app.view());
        window.point_at(at);
        let _ = window.simulate([iced::Event::Mouse(Mouse::ButtonPressed(Button::Right))]);
        let messages: Vec<_> = window.into_messages().collect();
        for message in messages {
            let _ = app.update(message);
        }
        assert_eq!(app.menu.as_ref().expect("it opens").at, at);
    }
    named(&mut app, Named::End);
    assert!(app.menu.is_some());
    press(&mut app, Key::Character("o".into()), Modifiers::empty());
    named(&mut app, Named::Enter);
    assert!(app.menu.is_none(), "it is chosen");
    let columns = |app: &App| app.tab().folder.view.columns;
    assert!(columns(&app).has(SortBy::Owner));

    let elsewhere = Location::local("/srv/projects");
    let _ = app.go(elsewhere, crate::app::tab::Way::To);
    assert!(!columns(&app).has(SortBy::Owner), "each folder has its own");
    let _ = app.command(Command::Back);
    assert!(columns(&app).has(SortBy::Owner));
    let _ = app.update(Message::ShowColumns(
        crate::storage::views::Columns::default(),
    ));
    assert!(!columns(&app).has(SortBy::Owner));
}
