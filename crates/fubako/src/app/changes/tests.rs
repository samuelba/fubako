use fubako_core::{Error, list};
use futures::StreamExt as _;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::{Point, window};
use tempfile::TempDir;

use super::*;
use crate::app::dragging::{Dragging, Zone};
use crate::app::files::Spot;
use crate::app::folder::Pick;
use crate::desktop::transfer::{Action, Event as Transfer};

/// A window on a temporary folder with these files, which end with a slash if they are folders.
fn app(paths: &[&str]) -> (App, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    for path in paths {
        let at = folder.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        if path.ends_with('/') {
            std::fs::create_dir_all(at).unwrap();
        } else {
            std::fs::write(at, path).unwrap();
        }
    }
    let (mut app, _) = App::new(vec![Location::local(folder.path())], &[]);
    refill(&mut app);
    (app, folder)
}

fn refill(app: &mut App) {
    let listed = list::list(app.tab().location(), &gio::Cancellable::new());
    app.tab_mut().fill(listed.unwrap());
    let _ = app.name_made();
}

#[tokio::test]
async fn files_from_several_folders_are_each_selected_in_theirs() {
    let (_, folder) = app(&["a/x", "a/other", "b/y"]);
    let at = |path| Location::local(folder.path().join(path));
    let files = [at("a/x"), at("b/y")];
    let (mut app, _) = App::new(vec![at("a"), at("b")], &files);
    for (tab, name) in ["x", "y"].into_iter().enumerate() {
        app.show_tab(tab);
        refill(&mut app);
        assert_eq!(selected(&app), [name]);
    }
}

fn select(app: &mut App, names: &[&str]) {
    let folder = &mut app.tab_mut().folder;
    folder.clear_selection();
    for name in names {
        let position = folder.position(&folder.location.join(name)).unwrap();
        folder.pick(position, Pick::Toggle);
    }
}

fn selected(app: &App) -> Vec<String> {
    let files = app.selected_files();
    files.iter().map(Location::label).collect()
}

/// Runs an operation to its end or to its next question, as the window would.
async fn follow(
    app: &mut App,
    id: jobs::Id,
    events: &mut (impl futures::Stream<Item = jobs::Event> + Unpin),
) {
    while let Some(event) = events.next().await {
        let _ = app.update(Message::Job(id, event));
        if app.question().is_some() || app.jobs.is_empty() {
            break;
        }
    }
    refill(app);
}

async fn finish(app: &mut App, request: Request, purpose: Purpose) {
    let (id, events) = app.begin(request.into(), purpose);
    follow(app, id, &mut Box::pin(events)).await;
}

fn press(app: &mut App, key: Named) {
    let physical = iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Enter);
    let _ = app.update(Message::Key(
        Key::Named(key),
        physical,
        Modifiers::empty(),
        None,
    ));
}

#[tokio::test]
async fn a_conflict_is_asked_about_and_answered() {
    let (mut app, folder) = app(&["a", "to/a"]);
    let request = Request::Copy {
        files: vec![Location::local(folder.path().join("a"))],
        into: Location::local(folder.path().join("to")),
    };
    let (id, events) = app.begin(request.into(), Purpose::Plain);
    let mut events = Box::pin(events);
    follow(&mut app, id, &mut events).await;
    assert!(app.is_blocked());
    assert!(app.dialog().is_some());
    press(&mut app, Named::Enter);
    let _ = app.command(Command::Escape);
    assert!(
        app.is_blocked(),
        "nothing is replaced by a key hit by mistake"
    );
    let _ = app.update(Message::Answer(id, Choice::KeepBoth));
    follow(&mut app, id, &mut events).await;
    assert!(app.jobs.is_empty() && !app.is_blocked());
    assert!(folder.path().join("to/a (copy)").exists());
}

#[tokio::test]
async fn escape_cancels_what_asks() {
    let (mut app, folder) = app(&["a", "b", "to/a"]);
    let files = ["a", "b"].map(|name| Location::local(folder.path().join(name)));
    let request = Request::Move {
        files: files.into(),
        into: Location::local(folder.path().join("to")),
    };
    let (id, events) = app.begin(request.into(), Purpose::Plain);
    let mut events = Box::pin(events);
    follow(&mut app, id, &mut events).await;
    press(&mut app, Named::Escape);
    assert!(!app.is_blocked() && app.jobs[0].cancelled);
    follow(&mut app, id, &mut events).await;
    assert!(app.jobs.is_empty());
    assert!(folder.path().join("b").exists());
}

#[tokio::test]
async fn changes_are_undone_and_done_again() {
    let (mut app, folder) = app(&["a"]);
    let there = |name: &str| folder.path().join(name).exists();
    let file = Location::local(folder.path().join("a"));
    for name in ["b", "c"] {
        let file = if name == "b" {
            file.clone()
        } else {
            Location::local(folder.path().join("b"))
        };
        let name = name.to_owned();
        finish(&mut app, Request::Rename { file, name }, Purpose::Plain).await;
    }
    assert!(there("c"));
    let back = app.history.undo.pop().unwrap();
    finish(&mut app, Request::Revert(back.unwrap()), Purpose::Undo).await;
    assert!(there("b"));
    assert_eq!((app.history.undo.len(), app.history.redo.len()), (1, 1));
    let again = app.history.redo.pop().unwrap();
    finish(&mut app, Request::Revert(again), Purpose::Redo).await;
    assert!(there("c"));
    assert_eq!((app.history.undo.len(), app.history.redo.len()), (2, 0));
    assert_eq!(app.toast.as_ref().unwrap().text, "Done again");
    app.history.undo.clear();
    let _ = app.command(Command::Undo);
    assert!(app.jobs.is_empty());
    assert_eq!(app.toast.as_ref().unwrap().text, "There is nothing to undo");
}

#[tokio::test]
async fn a_new_change_takes_back_the_offer_to_redo() {
    let (mut app, folder) = app(&["a"]);
    let _ = app.toast_with("Undone".to_owned(), Some(("Redo", Command::Redo)));
    let parent = Location::local(folder.path());
    let name = "b".to_owned();
    finish(
        &mut app,
        Request::CreateFolder { parent, name },
        Purpose::Create,
    )
    .await;
    assert!(app.toast.is_none());
}

#[tokio::test]
async fn cut_files_fade_until_they_are_pasted() {
    let (mut app, folder) = app(&["a", "b", "to/"]);
    select(&mut app, &["a"]);
    let _ = app.command(Command::Cut);
    let file = Location::local(folder.path().join("a"));
    assert!(app.cut.contains(&file));
    let (into, copied) = (
        Location::local(folder.path().join("to")),
        app.copied.clone(),
    );
    let _ = app.pasted(into.clone(), copied.clone());
    assert_eq!(app.jobs[0].purpose, Purpose::PasteCut);
    let id = app.jobs[0].id;
    let done = Done {
        select: vec![into.join("a")],
        ..Done::default()
    };
    let _ = app.update(Message::Job(id, jobs::Event::Done(done)));
    assert!(app.cut.is_empty() && app.copied.is_none());

    select(&mut app, &["b"]);
    let _ = app.command(Command::Copy);
    assert!(app.cut.is_empty());
    let trash = Location::from_uri("trash:///").unwrap();
    let _ = app.pasted(trash, app.copied.clone());
    assert!(app.jobs.is_empty(), "the trash takes no copies");
    let _ = app.pasted(into, None);
    let said = &app.toast.as_ref().unwrap().text;
    assert_eq!(said, "There are no files on the clipboard");
}

#[tokio::test]
async fn a_drive_that_fails_is_told_and_keeps_the_cut_files() {
    let (mut app, folder) = app(&["a", "to/"]);
    select(&mut app, &["a"]);
    let _ = app.command(Command::Cut);
    let into = Location::local(folder.path().join("to"));
    let _ = app.pasted(into, app.copied.clone());
    let id = app.jobs[0].id;
    let _ = app.update(Message::CancelJob(id));
    let done = Done {
        cancelled: true,
        lost: Some(Error::Other("gone".to_owned())),
        ..Done::default()
    };
    let _ = app.update(Message::Job(id, jobs::Event::Done(done)));
    let said = &app.toast.as_ref().unwrap().text;
    assert_eq!(
        said,
        "The drive failed, and copies on it may be broken: gone"
    );
    assert!(app.copied.is_some());
}

#[tokio::test]
async fn a_new_folder_is_named_at_once() {
    let (mut app, folder) = app(&["New folder/"]);
    let parent = Location::local(folder.path());
    let _ = app.command(Command::NewFolder);
    assert_eq!(app.jobs[0].title, "Making “New folder 2”");
    app.jobs.clear();
    let name = "Fresh".to_owned();
    finish(
        &mut app,
        Request::CreateFolder { parent, name },
        Purpose::Create,
    )
    .await;
    assert_eq!(selected(&app), ["Fresh"]);
    let renaming = app.renaming.as_ref().unwrap();
    assert_eq!(renaming.text, "Fresh");
    let _ = app.update(Message::NameEdited("New folder".to_owned()));
    let _ = app.update(Message::NameDone);
    assert!(app.renaming.as_ref().unwrap().error.is_some());
    assert!(app.jobs.is_empty(), "the name is taken");
    let _ = app.update(Message::NameEdited("Mine".to_owned()));
    let _ = app.update(Message::NameDone);
    assert!(app.renaming.is_none());
    assert_eq!(app.jobs[0].title, "Renaming “Fresh”");
}

#[tokio::test]
async fn a_click_beside_the_name_takes_it_and_escape_does_not() {
    let (mut app, _folder) = app(&["a.txt", "b"]);
    select(&mut app, &["a.txt"]);
    let _ = app.command(Command::Rename);
    let _ = app.update(Message::NameEdited("c.txt".to_owned()));
    let _ = app.update(Message::PathKey(Key::Named(Named::Escape)));
    assert!(app.renaming.is_none() && app.jobs.is_empty());

    let _ = app.command(Command::Rename);
    let _ = app.update(Message::NameEdited("c.txt".to_owned()));
    let id = app.tab().id;
    let click = crate::app::files::Event::Pressed(None, Modifiers::empty());
    let _ = app.update(Message::Files(id, click));
    assert!(app.renaming.is_none());
    assert_eq!(app.jobs[0].title, "Renaming “a.txt”");
}

#[tokio::test]
async fn a_click_on_the_name_of_the_selected_file_renames_it() {
    let (mut app, _folder) = app(&["a.txt", "b"]);
    select(&mut app, &["a.txt"]);
    let file = app.selected_files()[0].clone();
    let position = app.tab().folder.position(&file).unwrap();
    let id = app.tab().id;
    let click = |position| Message::Files(id, crate::app::files::Event::NameClicked(position));
    let _ = app.update(click(1 - position));
    assert!(app.renaming.is_none(), "another is selected by now");
    let _ = app.update(click(position));
    assert_eq!(app.renaming.as_ref().unwrap().old, "a.txt");

    app.renaming = None;
    let _ = app.command(Command::Delete);
    let _ = app.update(click(position));
    assert!(app.renaming.is_none(), "a question is open");
}

#[tokio::test]
async fn deleting_for_good_asks_first() {
    let (mut app, folder) = app(&["a"]);
    select(&mut app, &["a"]);
    let _ = app.command(Command::Delete);
    assert_eq!(app.jobs.len(), 0);
    press(&mut app, Named::Escape);
    assert!(app.confirm.is_none() && folder.path().join("a").exists());
    let _ = app.command(Command::Delete);
    let _ = app.update(Message::Confirmed);
    assert_eq!(app.jobs[0].title, "Deleting “a”");
}

#[tokio::test]
async fn a_busy_window_asks_before_it_closes() {
    let (mut app, _folder) = app(&["a"]);
    let request = Request::Trash(Vec::new());
    app.jobs.push(Job::new(7, &request.into(), Purpose::Plain));
    let window = window::Id::unique();
    let _ = app.update(Message::CloseRequested(window));
    assert_eq!(app.confirm, Some(Confirm::Close(window)));
    let _ = app.update(Message::Dismissed);
    assert!(app.closing.is_none());
    let _ = app.update(Message::CloseRequested(window));
    let _ = app.update(Message::Confirmed);
    assert!(app.jobs[0].cancelled);
    assert_eq!(
        app.closing,
        Some(window),
        "it closes once the operation ended"
    );
    let _ = app.update(Message::Job(7, jobs::Event::Lost));
    assert!(app.jobs.is_empty());
}

#[tokio::test]
async fn a_drop_goes_into_the_folder_it_is_over() {
    let (mut app, folder) = app(&["sub/", "a"]);
    let id = app.tab().id;
    let sub = app
        .tab()
        .folder
        .position(&Location::local(folder.path().join("sub")));
    let from = tempfile::tempdir().unwrap();
    std::fs::write(from.path().join("x"), "").unwrap();
    let files = vec![Location::local(from.path().join("x"))];

    let _ = app.update(Message::Transfer(Transfer::Over(Point::new(300.0, 200.0))));
    let _ = app.update(Message::Transfer(Transfer::Held(files.clone())));
    let over = |spot| Message::Files(id, crate::app::files::Event::Over(spot));
    let _ = app.update(over(Some(Spot::File(sub.unwrap()))));
    let zone = app.drag.as_ref().unwrap().zone();
    assert_eq!(zone, Some(Zone::Files(id, Spot::File(sub.unwrap()))));
    // Coming to the sidebar is told before leaving the files.
    let place = Location::local(from.path());
    let _ = app.update(Message::DraggedOver(Zone::Side(0, 0), Some(place)));
    let _ = app.update(over(None));
    let drag = app.drag.as_ref().unwrap();
    assert_eq!(drag.zone(), None, "the file is there already");
    let above = Location::local("/srv");
    let _ = app.update(Message::DraggedOver(Zone::Crumb(1), Some(above.clone())));
    let drag = app.drag.as_ref().unwrap();
    assert_eq!(
        (drag.zone(), drag.goes_to()),
        (Some(Zone::Crumb(1)), Some(above))
    );
    let _ = app.update(Message::DraggedOver(Zone::Crumb(1), None));
    let _ = app.update(over(Some(Spot::File(1 - sub.unwrap()))));
    let zone = app.drag.as_ref().unwrap().zone();
    assert_eq!(
        zone,
        Some(Zone::Files(id, Spot::Folder)),
        "files hold no files"
    );

    let _ = app.update(Message::Transfer(Transfer::Dropped {
        files,
        action: Action::Copy,
        at: Point::new(300.0, 200.0),
        own: false,
    }));
    let _ = app.update(Message::Transfer(Transfer::Ended(None)));
    assert!(app.jobs.is_empty(), "where it went is not settled yet");
    let _ = app.update(Message::DropSettled);
    assert!(app.drag.is_none());
    assert!(app.jobs[0].title.starts_with("Copying “x” to"));
}

#[tokio::test]
async fn files_held_over_a_tab_open_it() {
    let (mut app, _folder) = app(&["a"]);
    let _ = app.open_tab_behind(Location::local("/"));
    let behind = app.tabs[1].id;
    let _ = app.update(Message::HeldOverTab(behind));
    assert_eq!(app.current, 0, "nothing is dragged");
    let _ = app.update(Message::Transfer(Transfer::Over(Point::ORIGIN)));
    let _ = app.update(Message::DraggedOver(
        Zone::Tab(behind),
        Some(Location::local("/")),
    ));
    let _ = app.update(Message::HeldOverTab(behind));
    assert_eq!(app.current, 1);
}

#[tokio::test]
async fn trouble_is_told_and_can_be_skipped() {
    let (mut app, folder) = app(&["a"]);
    let gone = Location::local(folder.path().join("gone"));
    let request = Request::Copy {
        files: vec![gone, Location::local(folder.path().join("a"))],
        into: Location::local(folder.path()),
    };
    let (id, events) = app.begin(request.into(), Purpose::Plain);
    let mut events = Box::pin(events);
    follow(&mut app, id, &mut events).await;
    let Some((_, Question::Trouble { trouble, .. })) = app.question() else {
        panic!("it is not there");
    };
    assert_eq!(trouble.error, Error::NotFound);
    let _ = app.update(Message::Remedied(id, Remedy::Skip));
    follow(&mut app, id, &mut events).await;
    assert_eq!(selected(&app), ["a (copy)"]);
    assert!(matches!(events.next().await, Some(jobs::Event::Lost)));
}

#[tokio::test]
async fn what_cannot_be_undone_does_not_undo_something_older() {
    let (mut app, folder) = app(&["a", "b"]);
    let file = Location::local(folder.path().join("a"));
    let name = "c".to_owned();
    finish(&mut app, Request::Rename { file, name }, Purpose::Plain).await;
    let doomed = vec![Location::local(folder.path().join("b"))];
    finish(&mut app, Request::Delete(doomed), Purpose::Plain).await;
    assert!(app.toast.is_none(), "it offered to undo the renaming");
    let _ = app.command(Command::Undo);
    assert!(app.jobs.is_empty());
    let _ = app.command(Command::Undo);
    assert_eq!(app.jobs.len(), 1, "now the older one is meant");
}

#[tokio::test]
async fn a_finished_move_keeps_what_was_copied_since() {
    let (mut app, folder) = app(&["a", "b", "to/"]);
    let at = |name: &str| vec![Location::local(folder.path().join(name))];
    let _ = app.copy_files(at("a"), true);
    let into = Location::local(folder.path().join("to"));
    let request = Request::Move {
        files: at("a"),
        into,
    };
    let (id, events) = app.begin(request.into(), Purpose::PasteCut);
    let _ = app.copy_files(at("b"), false);
    follow(&mut app, id, &mut Box::pin(events)).await;
    assert_eq!(
        app.copied.as_ref().map(|it| it.files.clone()),
        Some(at("b"))
    );
}

#[tokio::test]
async fn a_drop_goes_where_it_is_shown_when_files_move_below_it() {
    let (mut app, folder) = app(&["m/", "z"]);
    let _ = app.update(Message::Transfer(Transfer::Over(Point::ORIGIN)));
    let files = vec![Location::local(folder.path().join("z"))];
    let _ = app.update(Message::Transfer(Transfer::Held(files)));
    let id = app.tab().id;
    let over = crate::app::files::Event::Over(Some(Spot::File(0)));
    let _ = app.update(Message::Files(id, over));
    let target = |app: &App| app.drag.as_ref().and_then(Dragging::goes_to);
    assert_eq!(target(&app), Some(Location::local(folder.path().join("m"))));
    std::fs::create_dir(folder.path().join("b")).unwrap();
    refill(&mut app);
    let _ = app.aim_again();
    assert_eq!(target(&app), Some(Location::local(folder.path().join("b"))));
}
