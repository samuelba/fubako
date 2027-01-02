//! What the window does with what the user does.

use fubako_core::Location;
use fubako_core::sort::SortBy;
use fubako_ui::Palette;
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{Key, Modifiers};

use super::files::Event;
use super::geometry::Step;
use super::keys::Command;
use super::preview::{WINDOW, alone, demo};
use super::tab::Way;
use super::{App, Message, pathbar};
use crate::storage::settings::Typing;

fn app() -> App {
    demo(Palette::DARK)
}

fn press(app: &mut App, key: Key, text: Option<&str>) {
    let text = text.map(str::to_owned);
    let physical = Physical::Code(Code::KeyA);
    let _ = app.update(Message::Key(key, physical, Modifiers::empty(), text));
}

fn type_text(app: &mut App, text: &str) {
    for letter in text.chars() {
        let letter = letter.to_string();
        press(app, Key::Character(letter.as_str().into()), Some(&letter));
    }
}

fn files(app: &mut App, event: Event) {
    let id = app.tab().id;
    let _ = app.update(Message::Files(id, event));
}

fn selected(app: &App) -> Vec<String> {
    let selection = app.tab().folder.selection();
    selection.iter().map(|entry| entry.name.clone()).collect()
}

fn position(app: &App, name: &str) -> usize {
    let folder = &app.tab().folder;
    (0..folder.len())
        .find(|position| folder.entry(*position).name == name)
        .unwrap()
}

fn at(path: &str) -> Location {
    Location::local(path)
}

#[tokio::test]
async fn typing_can_go_to_the_file_instead() {
    let mut app = app();
    app.settings.typing = Typing::Jump;
    type_text(&mut app, "no");
    assert_eq!(selected(&app), ["notes.md"]);
    assert_eq!(
        app.tab().location(),
        &at("/srv/documents"),
        "nothing is searched"
    );
    assert_eq!(app.tab().folder.len(), 16, "all files stay in sight");
    press(&mut app, Key::Named(Named::Backspace), None);
    press(&mut app, Key::Named(Named::Backspace), None);
    assert!(app.typed.is_none());
    assert_eq!(app.tab().location(), &at("/srv/documents"));
    press(&mut app, Key::Named(Named::Backspace), None);
    assert_eq!(
        app.tab().location(),
        &at("/srv"),
        "without a name it goes up"
    );
}

#[tokio::test]
async fn arrows_go_through_the_matches() {
    let mut app = app();
    app.settings.typing = Typing::Jump;
    type_text(&mut app, "t");
    assert_eq!(selected(&app), ["talk.odp"]);
    press(&mut app, Key::Named(Named::ArrowDown), None);
    assert_eq!(selected(&app), ["trailer.mkv"]);
    press(&mut app, Key::Named(Named::ArrowUp), None);
    press(&mut app, Key::Named(Named::ArrowUp), None);
    assert_ne!(selected(&app), ["talk.odp"], "round to the last match");
    let letters = app.typed.as_ref().unwrap().letters;
    let _ = app.update(Message::TypingEnds(letters - 1));
    assert!(app.typed.is_some(), "typing went on since");
    let _ = app.update(Message::TypingEnds(letters));
    assert!(app.typed.is_none());
}

#[tokio::test]
async fn typing_shows_only_the_matches_in_this_folder() {
    let mut app = app();
    type_text(&mut app, "o");
    let folder = &app.tab().folder;
    let names = (0..folder.len()).map(|position| folder.entry(position).name.clone());
    let shown: Vec<_> = names.collect();
    let mut way = selected(&app);
    for _ in 1..shown.len() {
        press(&mut app, Key::Named(Named::ArrowRight), None);
        way.extend(selected(&app));
    }
    way.dedup();
    assert!(
        shown.len() > 2 && shown.ends_with(&way),
        "{shown:?} {way:?}"
    );
    press(&mut app, Key::Named(Named::Backspace), None);
    assert_eq!(app.tab().folder.len(), 16);
    type_text(&mut app, "pjt");
    assert_eq!(selected(&app), ["projects"], "with letters left out");
    press(&mut app, Key::Named(Named::Escape), None);
    type_text(&mut app, "pro");
    assert_eq!(app.tab().folder.len(), 1);
    press(&mut app, Key::Named(Named::Escape), None);
    assert_eq!(app.tab().folder.len(), 16);
    assert_eq!(selected(&app), ["projects"]);
}

#[tokio::test]
async fn a_slash_starts_a_path() {
    let mut app = app();
    type_text(&mut app, "/");
    assert_eq!(app.path.as_ref().unwrap().shown, "/");
    let _ = app.update(Message::PathKey(Key::Named(Named::Escape)));
    assert!(app.path.is_none());
    type_text(&mut app, "~");
    assert_eq!(app.path.as_ref().unwrap().shown, "~/");
    files(&mut app, Event::Pressed(None, Modifiers::empty()));
    assert!(app.path.is_none(), "a click on the files leaves the path");
}

#[tokio::test]
async fn a_click_beside_the_breadcrumbs_goes_on_from_the_folder() {
    let mut app = app();
    let _ = app.update(Message::PathPressed);
    let path = app.path.as_ref().unwrap();
    assert_eq!(path.shown, "/srv/documents/");
    assert_eq!(path.target, Some(at("/srv/documents")));

    let names = vec![super::folder::tests::entry(&at("/srv/documents"), "notes/")];
    let listed = pathbar::Event::Listed(at("/srv/documents"), Ok(names));
    let _ = app.update(Message::Path(listed));
    let edited = pathbar::Event::Edited("/srv/documents/n".to_owned());
    let _ = app.update(Message::Path(edited));
    assert_eq!(app.path.as_ref().unwrap().shown, "/srv/documents/notes/");

    let _ = app.go(at("/"), Way::To);
    let _ = app.update(Message::PathPressed);
    assert_eq!(app.path.as_ref().unwrap().shown, "/");
}

/// What clicks at one point of the window tell, one right after the other.
fn clicks(app: &mut App, at: iced::Point, count: usize) -> Vec<Vec<Message>> {
    use iced::advanced::renderer::Headless as _;
    use iced::mouse::{Button, Cursor, Event as Mouse};
    use iced_test::runtime::{UserInterface, user_interface::Cache};

    let _alone = alone();
    let made = iced::Renderer::new(iced::Font::DEFAULT, 16.0.into(), None);
    let mut renderer = iced_test::futures::futures::executor::block_on(made).unwrap();
    let mut cache = Cache::default();
    let mut told = Vec::new();
    for _ in 0..count {
        let mut messages = Vec::new();
        let mut window = UserInterface::build(app.view(), WINDOW, cache, &mut renderer);
        let events = [
            Mouse::ButtonPressed(Button::Left),
            Mouse::ButtonReleased(Button::Left),
        ];
        let _ = window.update(
            &events.map(iced::Event::Mouse),
            Cursor::Available(at),
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        cache = window.into_cache();
        for message in &messages {
            let _ = app.update(message.clone());
        }
        told.push(messages);
    }
    told
}

#[tokio::test]
async fn a_double_click_beside_the_breadcrumbs_selects_the_path() {
    let mut app = app();
    let beside = iced::Point::new(600.0, 25.0);
    let told = clicks(&mut app, beside, 3);
    assert!(matches!(told[0][..], [Message::PathPressed]), "{told:?}");
    for again in &told[1..] {
        let selects = matches!(again[..], [Message::Path(pathbar::Event::SelectAll)]);
        assert!(selects, "{told:?}");
    }
    assert_eq!(app.path.as_ref().unwrap().shown, "/srv/documents/");
}

#[tokio::test]
async fn keys_the_path_field_leaves_go_through_the_completions() {
    let mut app = app();
    let _ = app.command(Command::EditPath);
    let _ = app.update(Message::Path(pathbar::Event::Edited(
        "/srv/documents/n".to_owned(),
    )));
    let names = vec![super::folder::tests::entry(&at("/srv/documents"), "notes/")];
    let listed = pathbar::Event::Listed(at("/srv/documents"), Ok(names));
    let _ = app.update(Message::Path(listed));
    press(&mut app, Key::Named(Named::Tab), Some("\t"));
    assert_eq!(app.path.as_ref().unwrap().shown, "/srv/documents/notes/");
    assert_eq!(app.tab().folder.selected_count(), 0);
}

#[tokio::test]
async fn a_path_to_a_file_opens_its_folder() {
    let mut app = app();
    let _ = app.command(Command::EditPath);
    let _ = app.update(Message::PathDone);
    let number = app.paths_asked;
    let _ = app.update(Message::PathFound(number, at("/etc/hosts"), Ok(false)));
    assert_eq!(app.tab().location(), &at("/etc"));
    let entries = vec![
        super::folder::tests::entry(&at("/etc"), "fstab"),
        super::folder::tests::entry(&at("/etc"), "hosts"),
    ];
    app.tab_mut().fill(entries);
    assert_eq!(selected(&app), ["hosts"]);
}

#[tokio::test]
async fn a_click_on_one_of_many_keeps_them_until_it_is_let_go() {
    let mut app = app();
    let none = Modifiers::empty();
    files(&mut app, Event::Pressed(Some(3), none));
    files(&mut app, Event::Pressed(Some(5), Modifiers::SHIFT));
    assert_eq!(app.tab().folder.selected_count(), 3);
    files(&mut app, Event::Pressed(Some(4), none));
    assert_eq!(app.tab().folder.selected_count(), 3, "they may be dragged");
    files(&mut app, Event::Clicked(Some(4), none));
    assert_eq!(app.tab().folder.selected_count(), 1);
    files(&mut app, Event::Pressed(None, none));
    assert_eq!(app.tab().folder.selected_count(), 0);
}

#[tokio::test]
async fn control_takes_a_file_out_of_the_selection_once_it_is_let_go() {
    let mut app = app();
    let control = Modifiers::CTRL;
    for position in [3, 4] {
        files(&mut app, Event::Pressed(Some(position), control));
        files(&mut app, Event::Clicked(Some(position), control));
    }
    assert_eq!(app.tab().folder.selected_count(), 2);
    files(&mut app, Event::Pressed(Some(4), control));
    assert_eq!(app.tab().folder.selected_count(), 2, "they may be dragged");
    files(&mut app, Event::Unpicked(4));
    assert_eq!(app.tab().folder.selected_count(), 1);
}

#[tokio::test]
async fn folders_open_here_or_in_tabs() {
    let mut app = app();
    let projects = position(&app, "projects");
    files(&mut app, Event::MiddleClicked(projects));
    assert_eq!((app.tabs.len(), app.current), (2, 0));
    assert_eq!(app.tabs[1].location(), &at("/srv/documents/projects"));
    files(&mut app, Event::Opened(projects));
    assert_eq!(app.tab().location(), &at("/srv/documents/projects"));
    let _ = app.command(Command::Back);
    assert_eq!(app.tab().location(), &at("/srv/documents"));
    assert_eq!(
        app.tab().next(Way::Forward),
        Some(&at("/srv/documents/projects"))
    );
}

#[tokio::test]
async fn several_tabs_stand_in_the_order_they_were_opened() {
    let order =
        |app: &App| -> Vec<String> { app.tabs.iter().map(|tab| tab.location().label()).collect() };
    let (mut app, _) = App::new(["/a", "/b", "/c"].map(at).into(), &[]);
    assert_eq!(order(&app), ["a", "b", "c"]);
    for path in ["/x", "/y"] {
        let _ = app.update(Message::OpenTab(at(path)));
    }
    assert_eq!(order(&app), ["a", "x", "y", "b", "c"]);
    let _ = app.open_tab(at("/z"));
    assert_eq!(order(&app), ["a", "z", "x", "y", "b", "c"]);
    assert_eq!(app.current, 1);
}

#[tokio::test]
async fn closed_tabs_open_again() {
    let mut app = app();
    let _ = app.command(Command::NewTab);
    assert_eq!((app.tabs.len(), app.current), (2, 1));
    let _ = app.go(at("/etc"), Way::To);
    let _ = app.command(Command::CloseTab);
    assert_eq!((app.tabs.len(), app.current), (1, 0));
    let _ = app.command(Command::ReopenTab);
    assert_eq!(app.tab().location(), &at("/etc"));
    let _ = app.command(Command::NextTab);
    assert_eq!(app.current, 0);
    let first = app.tab().id;
    let _ = app.command(Command::Tab(1));
    let _ = app.update(Message::CloseTab(first));
    assert_eq!((app.current, app.tab().location()), (0, &at("/etc")));
}

#[tokio::test]
async fn a_folder_remembers_its_look_while_others_keep_theirs() {
    let mut app = app();
    let _ = app.update(Message::SortBy(SortBy::Size));
    assert_eq!(app.tab().folder.entry(3).name, "trailer.mkv");
    let _ = app.go(at("/etc"), Way::To);
    assert_eq!(app.tab().folder.view.sort.by, SortBy::Name);
    let _ = app.command(Command::Up);
    let _ = app.go(at("/srv/documents"), Way::To);
    assert_eq!(app.tab().folder.view.sort.by, SortBy::Size);
}

#[tokio::test]
async fn hidden_files_show_everywhere_at_once() {
    let mut app = app();
    let _ = app.command(Command::ToggleHidden);
    assert_eq!(app.tab().folder.len(), 17);
    let _ = app.command(Command::Step(Step::Last, false));
    assert_eq!(app.tab().folder.selected_count(), 1);
}

#[tokio::test]
async fn a_removed_folder_is_left_for_the_nearest_there_is() {
    let folder = tempfile::tempdir().unwrap();
    let inner = folder.path().join("a/b");
    std::fs::create_dir_all(&inner).unwrap();
    let mut app = app();
    let _ = app.go(Location::local(&inner), Way::To);
    app.tab_mut().fill(Vec::new());
    std::fs::remove_dir_all(folder.path().join("a")).unwrap();
    let id = app.tab().id;
    let listed = super::tab::Event::Listed(Err(fubako_core::Error::NotFound));
    let _ = app.update(Message::Tab(id, (app.tab().generation(), listed)));
    assert_eq!(app.tab().location(), &Location::local(folder.path()));
}

#[tokio::test]
async fn an_answer_about_an_abandoned_path_changes_nothing() {
    let mut app = app();
    let _ = app.command(Command::EditPath);
    let _ = app.update(Message::PathDone);
    let number = app.paths_asked;
    let edited = pathbar::Event::Edited("/srv/elsewhere".to_owned());
    let _ = app.update(Message::Path(edited));
    let _ = app.update(Message::PathFound(number, at("/slow"), Ok(true)));
    assert_eq!(app.tab().location(), &at("/srv/documents"));

    let _ = app.update(Message::PathDone);
    let number = app.paths_asked;
    let _ = app.command(Command::NewTab);
    let _ = app.command(Command::EditPath);
    let _ = app.update(Message::PathFound(number, at("/slow"), Ok(true)));
    assert_eq!(app.tab().location(), &at("/srv/documents"));
    assert!(app.path.is_some());
}

#[tokio::test]
async fn more_files_than_anyone_wants_open_are_not_opened() {
    let mut app = app();
    let folder = at("/many");
    let _ = app.go(folder.clone(), Way::To);
    let entries = (0..=super::opening::MOST_OPENED)
        .map(|index| super::folder::tests::entry(&folder, &format!("{index}/")))
        .collect();
    app.tab_mut().fill(entries);
    let _ = app.command(Command::SelectAll);
    let _ = app.command(Command::Open);
    assert_eq!(app.tabs.len(), 1);
    assert!(app.toast.is_some());
}

#[tokio::test]
async fn a_folder_lost_behind_does_not_disturb_the_typing_in_front() {
    let mut app = app();
    let _ = app.update(Message::OpenTab(at("/nonexistent/a")));
    let behind = app.tabs[1].id;
    app.tabs[1].fill(Vec::new());
    type_text(&mut app, "pro");
    let listed = super::tab::Event::Listed(Err(fubako_core::Error::NotFound));
    let numbered = (app.tabs[1].generation(), listed);
    let _ = app.update(Message::Tab(behind, numbered));
    assert_eq!(app.tabs[1].location(), &at("/"));
    assert_eq!(app.typed.as_ref().unwrap().text, "pro");
    assert_eq!(app.tab().folder.len(), 1);
}

#[tokio::test]
async fn matches_follow_a_new_order() {
    let mut app = app();
    type_text(&mut app, "t");
    let _ = app.update(Message::SortBy(SortBy::Size));
    for _ in 0..3 {
        press(&mut app, Key::Named(Named::ArrowDown), None);
        assert!(selected(&app)[0].contains('t'), "{:?}", selected(&app));
    }
}

#[tokio::test]
async fn layers_keep_their_places_when_others_come_and_go() {
    // A text field in one that moves would lose the keyboard.
    let layers = |app: &App| {
        let window = app.view();
        let tree = iced::advanced::widget::Tree::new(&window);
        tree.children[0].children.len()
    };
    let mut app = app();
    let bare = layers(&app);
    assert!(bare > 1);
    let _ = app.toast("something".to_owned());
    app.tab_mut().folder.select_all();
    let _ = app.command(Command::Compress);
    assert_eq!(layers(&app), bare);
}

#[tokio::test]
async fn the_trash_looks_as_full_as_it_is() {
    use fubako_ui::icon::Icon;
    let shown = |app: &App| {
        let mut rows = app.sections.iter().flat_map(|section| &section.items);
        rows.find(|item| item.label == "Trash").unwrap().icon
    };
    let mut app = app();
    assert_eq!(shown(&app), Icon::Trash);
    let _ = app.update(Message::TrashEmpty(true));
    assert_eq!(shown(&app), Icon::TrashEmpty);
    let _ = app.update(Message::TrashEmpty(false));
    assert_eq!(shown(&app), Icon::Trash);
}
