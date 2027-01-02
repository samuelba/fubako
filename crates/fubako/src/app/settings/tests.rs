use fubako_core::Location;
use fubako_ui::{Palette, Scheme};

use super::*;
use crate::app::folder::tests::entry;
use crate::app::keys::Command;
use crate::app::pathbar;
use crate::app::preview::demo;

fn open() -> App {
    let mut app = demo(Palette::DARK);
    let _ = app.update(Message::Command(Command::Settings));
    app
}

fn edit(app: &mut App, edit: Edit) {
    let _ = app.update(Message::Prompt(app.prompts, Event::Setting(edit)));
}

fn escape(app: &mut App) {
    let escape = iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape);
    let _ = app.dialog_key(&escape);
}

#[tokio::test]
async fn what_is_chosen_counts_at_once() {
    let mut app = open();
    edit(&mut app, Edit::Appearance(Appearance::Light));
    assert_eq!(app.palette.scheme, Scheme::Light);
    let shown = app.tab().folder.len();
    edit(&mut app, Edit::Hidden(true));
    edit(&mut app, Edit::Hidden(true));
    assert_eq!(app.tab().folder.len(), shown + 1);
    edit(&mut app, Edit::Sync(false));
    edit(&mut app, Edit::Typing(Typing::Jump));
    assert!(!app.settings.sync && app.settings.typing == Typing::Jump);
}

#[tokio::test]
async fn the_path_completes_files_once_that_is_chosen() {
    let mut app = open();
    let offered = |app: &mut App| {
        let _ = app.edit_path(Some("/srv/".to_owned()));
        let folder = Location::local("/srv");
        let names = ["docs/", "notes.txt"].map(|name| entry(&folder, name));
        let listed = pathbar::Event::Listed(folder, Ok(names.into()));
        let _ = app.update(Message::Path(listed));
        app.path.as_ref().unwrap().completions().len()
    };
    assert_eq!(offered(&mut app), 1);
    edit(&mut app, Edit::CompleteFiles(true));
    assert_eq!(offered(&mut app), 2);
}

#[tokio::test]
async fn buttons_leave_the_toolbar_and_come_back() {
    let mut app = open();
    for tool in [Tool::Terminal, Tool::Terminal, Tool::List] {
        edit(&mut app, Edit::Tool(tool, false));
    }
    assert!(
        app.settings
            .hidden_tools
            .iter()
            .eq(&[Tool::Terminal, Tool::List])
    );
    edit(&mut app, Edit::Tool(Tool::Terminal, true));
    assert!(app.settings.hidden_tools.iter().eq(&[Tool::List]));
}

#[tokio::test]
async fn entries_leave_the_context_menu_and_come_back() {
    use crate::app::menu::contents::OPEN_WITH;
    let mut app = open();
    let has = |app: &mut App| {
        app.tab_mut().folder.select_all();
        let _ = app.open_menu(iced::Point::ORIGIN, false);
        let menu = app.menu.take().unwrap();
        format!("{:?}", menu.items()).contains(OPEN_WITH)
    };
    assert!(has(&mut app));
    edit(&mut app, Edit::MenuPart(MenuPart::OpenWith, false));
    assert!(!has(&mut app));
    edit(&mut app, Edit::MenuPart(MenuPart::OpenWith, true));
    assert!(has(&mut app));
}

#[tokio::test]
async fn an_own_terminal_counts_once_its_command_works() {
    let mut app = open();
    let own = |line: &str| Terminal::Custom(line.to_owned());
    edit(&mut app, Edit::Terminal(own("")));
    assert_eq!(app.settings.terminal, Terminal::Automatic);
    for line in ["foot 'open", "sh -c 'cd {dir}'"] {
        edit(&mut app, Edit::Command(line.to_owned()));
        edit(&mut app, Edit::CommandDone);
        assert_eq!(app.settings.terminal, Terminal::Automatic, "{line}");
    }
    edit(&mut app, Edit::Command(" foot -D {dir} ".to_owned()));
    edit(&mut app, Edit::CommandDone);
    assert_eq!(app.settings.terminal, own("foot -D {dir}"));
}

#[tokio::test]
async fn actions_are_made_changed_and_removed() {
    let mut app = open();
    edit(&mut app, Edit::Action(None));
    edit(&mut app, Edit::ActionName(" Shrink ".to_owned()));
    edit(&mut app, Edit::ActionDone);
    assert!(app.settings.actions.is_empty(), "it has no command yet");
    edit(&mut app, Edit::ActionCommand("mogrify {files}".to_owned()));
    edit(&mut app, Edit::ActionFor(For::Files));
    edit(&mut app, Edit::ActionEndings("*.png, .jpg,webp".to_owned()));
    edit(&mut app, Edit::ActionDone);
    let action = Action {
        name: "Shrink".to_owned(),
        command: "mogrify {files}".to_owned(),
        shown_for: For::Files,
        endings: ["png", "jpg", "webp"].map(str::to_owned).into(),
    };
    assert_eq!(app.settings.actions, [action]);

    edit(&mut app, Edit::Action(Some(0)));
    edit(&mut app, Edit::ActionName("Smaller".to_owned()));
    escape(&mut app);
    assert_eq!(app.settings.actions[0].name, "Shrink");
    assert!(app.prompt.is_some(), "only the action is left");
    edit(&mut app, Edit::Action(Some(0)));
    edit(&mut app, Edit::ActionName("Smaller".to_owned()));
    let _ = app.update(Message::Prompt(app.prompts, Event::Submit));
    assert_eq!(app.settings.actions.len(), 1);
    assert_eq!(app.settings.actions[0].name, "Smaller");

    edit(&mut app, Edit::ActionGone(0));
    assert!(app.settings.actions.is_empty());
    escape(&mut app);
    assert!(app.prompt.is_none());
}

#[test]
fn a_command_has_to_fit_what_it_is_for() {
    assert!(objection("x {file}", For::Files).is_none());
    assert!(objection("x {file}", For::Background).is_some());
    assert!(objection("x {dir}", For::Background).is_none());
    assert!(objection(" ", For::Files).is_some());
}

#[tokio::test]
async fn the_desktop_is_asked_one_thing_at_a_time() {
    let mut app = open();
    let standing = Standing {
        installed: true,
        default: false,
        cosmic: Some(false),
        dialogs: false,
    };
    edit(&mut app, Edit::Stands(standing, None));
    edit(&mut app, Edit::Default(true));
    assert!(app.panel().unwrap().busy);
    // Opened again, it still waits for the same change.
    escape(&mut app);
    let _ = app.update(Message::Command(Command::Settings));
    assert!(app.panel().unwrap().busy);
    let failed = || Message::DesktopChanged(standing, Some("no space".to_owned()));
    let _ = app.update(failed());
    let panel = app.panel().unwrap();
    assert!(!panel.busy && panel.standing == Some(standing));
    assert_eq!(panel.error.as_deref(), Some("no space"));

    edit(&mut app, Edit::Default(true));
    escape(&mut app);
    let _ = app.update(failed());
    assert!(app.toast.is_some() && !app.changing_desktop);
}
