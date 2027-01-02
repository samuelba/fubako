use std::sync::Arc;

use fubako_core::Location;
use fubako_ui::icon::Icon;
use iced::Point;
use iced::keyboard::Key;
use iced::keyboard::key::Named;

use super::contents::{self, Facts, Root};
use super::parts;
use super::{Does, Entry, Event, Item, Level, Menu, Then};
use crate::app::Message;
use crate::app::folder::tests::entry;
use crate::app::keys::Command;
use crate::app::opening::Runnable;
use crate::app::programs::Program;
use crate::storage::settings::{Action, For, MenuPart};
use crate::storage::views::View;

fn item(label: &str, does: Does) -> Item {
    Item::Entry(Entry {
        icon: Some(Icon::File),
        program: None,
        label: label.to_owned(),
        command: None,
        part: None,
        keys: String::new(),
        does,
    })
}

fn sends(label: &str, command: Command) -> Item {
    item(label, Does::Send(Box::new(Message::Command(command))))
}

/// Open, a line, “Paste” that is not possible, “More” with two entries, and “Copy”.
fn menu() -> Menu {
    let more = vec![sends("Undo", Command::Undo), sends("Redo", Command::Redo)];
    let items = vec![
        sends("Open", Command::Open),
        Item::Line,
        item("Paste", Does::Nothing),
        item("More", Does::Open(more)),
        sends("Copy", Command::Copy),
    ];
    Menu::new(Point::ORIGIN, items)
}

fn press(menu: &mut Menu, named: Named) -> Then {
    menu.key(&Key::Named(named))
}

fn done(then: &Then) -> Option<Command> {
    match then {
        Then::Do(Message::Command(command)) => Some(*command),
        _ => None,
    }
}

#[test]
fn keys_pass_over_what_is_not_possible() {
    let mut menu = menu();
    let mut marks = Vec::new();
    for _ in 0..4 {
        press(&mut menu, Named::ArrowDown);
        marks.push(menu.marked.unwrap());
    }
    assert_eq!(marks, [0, 3, 4, 0]);
    press(&mut menu, Named::ArrowUp);
    assert_eq!(menu.marked, Some(4));
    press(&mut menu, Named::Home);
    assert_eq!(menu.marked, Some(0));
    assert_eq!(done(&press(&mut menu, Named::Enter)), Some(Command::Open));
}

#[test]
fn keys_go_into_a_submenu_and_back() {
    let mut menu = menu();
    press(&mut menu, Named::ArrowUp);
    press(&mut menu, Named::ArrowUp);
    press(&mut menu, Named::ArrowRight);
    assert_eq!((menu.open, menu.inner), (Some(3), Some(0)));
    press(&mut menu, Named::ArrowDown);
    assert_eq!(menu.inner, Some(1));
    press(&mut menu, Named::ArrowLeft);
    assert_eq!((menu.open, menu.inner, menu.marked), (None, None, Some(3)));
    press(&mut menu, Named::Enter);
    assert_eq!(done(&press(&mut menu, Named::Enter)), Some(Command::Undo));
    assert!(matches!(press(&mut menu, Named::Escape), Then::Stay));
    assert!(matches!(press(&mut menu, Named::Escape), Then::Close));
}

#[test]
fn letters_find_entries() {
    let mut menu = menu();
    assert_eq!(
        done(&menu.key(&Key::Character("C".into()))),
        Some(Command::Copy)
    );
    assert!(matches!(menu.key(&Key::Character("p".into())), Then::Stay));
    assert_eq!(menu.marked, Some(4), "pasting is not possible");
    let _ = menu.key(&Key::Character("m".into()));
    assert_eq!(
        done(&menu.key(&Key::Character("r".into()))),
        Some(Command::Redo)
    );
}

#[test]
fn a_submenu_stays_while_the_pointer_crosses_to_it() {
    let mut menu = menu();
    let _ = menu.update(Event::Over(Level::Menu, 3));
    assert_eq!(menu.open, Some(3));
    let Then::Wait(first) = menu.update(Event::Over(Level::Menu, 4)) else {
        panic!("it closed at once");
    };
    let _ = menu.update(Event::Over(Level::Submenu, 1));
    let _ = menu.update(Event::Stayed(first));
    assert_eq!((menu.open, menu.marked), (Some(3), Some(3)));
    let Then::Wait(second) = menu.update(Event::Over(Level::Menu, 4)) else {
        panic!("it closed at once");
    };
    let _ = menu.update(Event::Stayed(second));
    assert_eq!((menu.open, menu.marked), (None, Some(4)));
    let chosen = menu.update(Event::Pressed(Level::Menu, 4));
    assert_eq!(done(&chosen), Some(Command::Copy));
}

#[test]
fn a_click_is_for_the_entry_under_the_pointer() {
    let mut menu = menu();
    let _ = menu.update(Event::Over(Level::Menu, 4));
    let _ = press(&mut menu, Named::ArrowUp);
    let _ = press(&mut menu, Named::ArrowRight);
    assert_eq!((menu.open, menu.inner), (Some(3), Some(0)));
    let chosen = menu.update(Event::Pressed(Level::Menu, 4));
    assert_eq!(done(&chosen), Some(Command::Copy));
}

fn facts<'a>(here: &'a Location, actions: &'a [Action]) -> Facts<'a> {
    Facts {
        favorite: false,
        here,
        can_paste: true,
        root: Root::Possible,
        actions,
        view: View::default(),
        show_hidden: false,
        bookmarked: false,
        results: false,
        across: None,
        runs: None,
        synced: None,
        sync_page: false,
    }
}

/// Taking such a bookmark away would take the folder out of Nemo's places.
#[test]
fn places_are_no_matter_of_bookmarks() {
    let home = fubako_core::places::Place::Home.location().unwrap();
    let mut facts = facts(&home, &[]);
    facts.bookmarked = true;
    let work = Location::local("/srv/work");
    for (place, removable) in [(&home, false), (&work, true)] {
        facts.here = place;
        for items in [
            contents::for_place(place, true, None),
            contents::for_folder(&facts, true),
        ] {
            assert_eq!(labels(&items).contains(&"Remove Bookmark"), removable);
        }
    }
}

/// The labels of what is possible.
fn labels(items: &[Item]) -> Vec<&str> {
    let possible = items.iter().filter(|item| item.is_possible());
    possible
        .filter_map(|item| Some(item.entry()?.label.as_str()))
        .collect()
}

#[test]
fn entries_fit_what_was_clicked() {
    let here = Location::local("/srv");
    let facts = facts(&here, &[]);
    let (folder, file, archive) = (
        entry(&here, "photos/"),
        entry(&here, "a.txt"),
        entry(&here, "b.tar.gz"),
    );
    let of = |files: &[&fubako_core::Entry], label: &str| {
        let items = contents::for_files(files, &facts);
        labels(&items).contains(&label)
    };
    for label in [
        "Open in New Tab",
        "Open in Terminal",
        "Open as Root",
        "Add Bookmark",
    ] {
        assert!(of(&[&folder], label), "{label}");
        assert!(!of(&[&file], label), "{label}");
    }
    assert!(of(&[&archive], "Extract Here") && !of(&[&file], "Extract Here"));
    assert!(!of(&[&archive, &file], "Extract Here"));
    assert!(of(&[&file, &folder], "Compress…"));
    assert!(of(&[&file], "Rename…") && of(&[&file, &folder], "Rename…"));
}

#[test]
fn programs_can_be_run_and_scripts_edited() {
    let here = Location::local("/srv");
    let file = entry(&here, "setup.sh");
    let offered = |runs| {
        let facts = Facts {
            runs,
            ..facts(&here, &[])
        };
        let items = contents::for_files(&[&file], &facts);
        let all = labels(&items).into_iter();
        let about = ["Run", "Run in Terminal", "Open in Editor"];
        let own = all.filter(|label| about.contains(label));
        own.map(str::to_owned).collect::<Vec<_>>()
    };
    assert!(offered(None).is_empty());
    assert_eq!(offered(Some(Runnable::Program)), ["Run", "Run in Terminal"]);
    assert_eq!(
        offered(Some(Runnable::Script)),
        ["Run", "Run in Terminal", "Open in Editor"]
    );
}

#[test]
fn files_can_go_to_any_folder() {
    let here = Location::local("/srv");
    let (file, folder) = (entry(&here, "a.txt"), entry(&here, "b/"));
    let facts = facts(&here, &[]);
    let items = contents::for_files(&[&file, &folder], &facts);
    for label in ["Copy to…", "Move to…"] {
        assert!(labels(&items).contains(&label), "{label}");
    }
    let pointer = fubako_core::Entry {
        target: Some(Location::local("/home/a.txt")),
        ..file
    };
    let items = contents::for_files(&[&pointer], &facts);
    assert!(labels(&items).contains(&"Copy to…"));
    assert!(!labels(&items).contains(&"Move to…"), "it is elsewhere");
}

/// The labels, with `-` for lines.
fn outline(items: &[Item]) -> Vec<&str> {
    let label = |item: &Item| item.entry().map(|entry| entry.label.clone());
    assert!(items.iter().all(|item| label(item).as_deref() != Some("-")));
    items
        .iter()
        .map(|item| item.entry().map_or("-", |entry| entry.label.as_str()))
        .collect()
}

#[test]
fn what_is_hidden_is_left_out_with_its_lines() {
    let here = Location::local("/srv");
    let (file, folder) = (entry(&here, "a.txt"), entry(&here, "b/"));
    let action = Action {
        name: "Duplicate".to_owned(),
        command: "true {files}".to_owned(),
        ..Action::default()
    };
    let own = [action];
    let mut facts = facts(&here, &own);
    facts.runs = Some(Runnable::Script);
    facts.across = Some(true);
    let all = MenuPart::ALL.into();
    let bare = |items| parts::without(items, &all);
    assert_eq!(
        outline(&bare(contents::for_files(&[&file], &facts))),
        [
            "Open",
            "-",
            "Cut",
            "Copy",
            "-",
            "Rename…",
            "-",
            "Duplicate",
            "-",
            "Move to Trash",
            "Properties",
        ],
        "an own entry stays, whatever its name"
    );
    facts.actions = &[];
    facts.can_paste = false;
    assert_eq!(
        outline(&bare(contents::for_step(&here, &facts))),
        ["Open", "-", "Paste into Folder", "-", "Properties"]
    );
    assert_eq!(
        outline(&bare(contents::for_place(&here, true, None))),
        ["Open", "-", "Remove Bookmark"],
        "it can be removed only there"
    );
    facts.root = Root::Missing;
    let items = bare(contents::for_folder(&facts, true));
    assert_eq!(
        outline(&items),
        [
            "New Folder",
            "New File",
            "-",
            "Paste",
            "Select All",
            "-",
            "Properties"
        ]
    );
    let items = contents::for_files(&[&folder], &facts);
    let same = parts::without(items.clone(), &[].into());
    assert_eq!(outline(&same), outline(&items));
}

#[test]
fn what_undoes_something_is_never_hidden() {
    let here = Location::local("/srv");
    let mut folder = entry(&here, "b/");
    folder.pinned = true;
    let facts = Facts {
        favorite: true,
        bookmarked: true,
        ..facts(&here, &[])
    };
    let items = contents::for_files(&[&folder], &facts);
    let items = parts::without(items, &MenuPart::ALL.into());
    for label in ["Unpin", "Remove from Favorites", "Remove Bookmark"] {
        assert!(labels(&items).contains(&label), "{label}");
    }
}

#[test]
fn every_part_is_in_a_menu() {
    use crate::app::sync::{Spot, Synced, tests::folder as synced};
    let here = Location::local("/srv");
    let (spot, srv) = (
        Spot {
            folder: "srv".to_owned(),
            place: String::new(),
        },
        synced("srv", std::path::Path::new("/srv")),
    );
    let facts = Facts {
        runs: Some(Runnable::Script),
        across: Some(true),
        synced: Some(Synced {
            folder: &srv,
            spot: &spot,
        }),
        ..facts(&here, &[])
    };
    let folder = entry(&here, "b/");
    let menus = [
        contents::for_files(&[&folder], &facts),
        contents::for_folder(&facts, false),
    ];
    let entries = menus.iter().flatten().filter_map(Item::entry);
    let found: std::collections::BTreeSet<_> = entries.filter_map(|entry| entry.part).collect();
    assert!(found.iter().eq(&MenuPart::ALL), "{found:?}");
}

#[test]
fn the_trash_offers_only_what_works_there() {
    let here = Location::from_uri("trash:///").unwrap();
    let mut file = entry(&here, "a.txt");
    let facts = facts(&here, &[]);
    let items = contents::for_files(&[&file], &facts);
    for label in ["Restore", "Restore To…"] {
        assert!(!labels(&items).contains(&label), "nobody knows its place");
    }
    file.trashed = Some(fubako_core::entry::Trashed {
        from: "/srv/a.txt".into(),
        at: None,
    });
    let items = contents::for_files(&[&file], &facts);
    assert_eq!(
        labels(&items),
        [
            "Restore",
            "Restore To…",
            "Cut",
            "Copy",
            "Delete Permanently…",
            "Properties"
        ]
    );
    let folder = contents::for_folder(&facts, false);
    let folder = labels(&folder);
    assert!(folder.contains(&"Empty Trash…") && !folder.contains(&"New Folder"));
}

#[test]
fn own_actions_show_where_they_fit() {
    let here = Location::local("/srv");
    let action = |name: &str, shown_for, endings: &[&str]| Action {
        name: name.to_owned(),
        command: "true {files}".to_owned(),
        shown_for,
        endings: endings.iter().map(|it| (*it).to_owned()).collect(),
    };
    let actions = [
        action("Resize", For::Files, &["PNG"]),
        action("Index", For::Folders, &[]),
        action("Sync", For::Background, &[]),
        action("Any", For::Everything, &[]),
    ];
    let facts = facts(&here, &actions);
    let shown = |items: Vec<Item>| -> Vec<String> {
        let own = ["Resize", "Index", "Sync", "Any"];
        let labels = labels(&items).into_iter();
        labels
            .filter(|label| own.contains(label))
            .map(str::to_owned)
            .collect()
    };
    let (picture, text, folder) = (
        entry(&here, "a.png"),
        entry(&here, "a.txt"),
        entry(&here, "b/"),
    );
    assert_eq!(
        shown(contents::for_files(&[&picture], &facts)),
        ["Resize", "Any"]
    );
    assert_eq!(
        shown(contents::for_files(&[&picture, &text], &facts)),
        ["Any"]
    );
    assert_eq!(
        shown(contents::for_files(&[&folder], &facts)),
        ["Index", "Any"]
    );
    assert_eq!(shown(contents::for_folder(&facts, false)), ["Sync"]);
}

#[test]
fn programs_arrive_while_the_menu_is_open() {
    let here = Location::local("/srv");
    let file = entry(&here, "a.txt");
    let items = contents::for_files(&[&file], &facts(&here, &[]));
    let mut menu = Menu::new(Point::ORIGIN, items);
    let editor = Program::named("editor");
    let programs = contents::programs(&[editor], &[file.location], None);
    menu.fill(contents::OPEN_WITH, programs);
    let _ = menu.key(&Key::Character("o".into()));
    let _ = menu.key(&Key::Character("o".into()));
    let _ = press(&mut menu, Named::ArrowRight);
    let Then::Do(Message::OpenIn(id, _, files)) = press(&mut menu, Named::Enter) else {
        panic!("{menu:?}");
    };
    assert_eq!((id.as_str(), files.len()), ("editor.desktop", 1));
}

#[test]
fn the_programs_of_one_kind_can_be_changed() {
    let changes = |kind: Option<&Arc<str>>| {
        let items = contents::programs(&[], &[], kind);
        items.iter().filter_map(Item::entry).any(|entry| {
            matches!(&entry.does, Does::Send(message)
                if matches!(&**message, Message::EditPrograms(kind) if &**kind == "inode/directory"))
        })
    };
    assert!(changes(Some(&"inode/directory".into())));
    assert!(!changes(None), "they are of several kinds");
}

#[test]
fn a_pointer_that_lies_there_does_not_mark_anything() {
    let mut menu = menu();
    menu.start();
    let _ = menu.update(Event::Over(Level::Menu, 3));
    assert_eq!(menu.marked, Some(0));
    menu.by_key = None;
    let _ = menu.update(Event::Over(Level::Menu, 3));
    assert_eq!(menu.marked, Some(3));
}

#[test]
fn synced_files_have_a_menu_of_their_own() {
    use crate::app::sync::{Event as Sync, Spot, Synced, tests::folder};
    let here = Location::local("/srv");
    let file = entry(&here, "a.txt");
    let spot = Spot {
        folder: "srv".to_owned(),
        place: "a.txt".to_owned(),
    };
    let mut synced = folder("srv", std::path::Path::new("/srv"));
    synced.name = "A name that goes on for much longer than a menu is wide".to_owned();
    let inner = |folder: &fubako_sync::Folder| {
        let synced = Some(Synced {
            folder,
            spot: &spot,
        });
        let facts = Facts {
            synced,
            ..facts(&here, &[])
        };
        let items = contents::for_files(&[&file], &facts);
        let mut entries = items.into_iter().filter_map(|item| match item {
            Item::Entry(entry) => Some(entry),
            Item::Line => None,
        });
        let Some(Does::Open(items)) = entries.find(|it| it.label == "Syncthing").map(|it| it.does)
        else {
            panic!("no submenu");
        };
        items
    };
    let running = inner(&synced);
    assert_eq!(
        labels(&running),
        ["Look for Changes", "Pause “A name that goes on for …”"]
    );
    synced.status = Some(fubako_sync::Status::Paused);
    let paused = inner(&synced);
    assert_eq!(labels(&paused), ["Resume “A name that goes on for …”"]);
    let resume = paused.iter().filter_map(Item::entry).nth(1).unwrap();
    assert!(matches!(
        &resume.does,
        Does::Send(message) if matches!(&**message, Message::Sync(Sync::Pause(id, false)) if id == "srv")
    ));
    let none = contents::for_files(&[&file], &facts(&here, &[]));
    assert!(!labels(&none).contains(&"Syncthing"));
}

#[test]
fn the_header_offers_its_columns_and_the_usual_ones() {
    use crate::app::columns::Column;
    use crate::storage::views::Columns;
    use fubako_core::sort::SortBy;

    let entries = |chosen, shown: &[Column]| -> Vec<Entry> {
        let items = contents::for_header(chosen, shown).into_iter();
        let entries = items.filter_map(|item| match item {
            Item::Entry(entry) => Some(entry),
            Item::Line => None,
        });
        entries.collect()
    };
    let checked = |entries: &[Entry]| -> Vec<String> {
        let checked = entries.iter().filter(|it| it.icon == Some(Icon::Done));
        checked.map(|entry| entry.label.clone()).collect()
    };
    let usual = Columns::default();
    let shown = [Column::Name, Column::Size, Column::Kind, Column::Modified];
    let menu = entries(usual, &shown);
    assert_eq!(checked(&menu), ["Name", "Size", "Type", "Modified"]);
    assert!(matches!(menu[0].does, Does::Nothing), "the name stays");
    assert!(matches!(menu.last().unwrap().does, Does::Nothing));
    assert!(menu.iter().all(|entry| entry.keys.is_empty()));

    let menu = entries(usual.toggled(SortBy::Group), &shown);
    assert!(checked(&menu).contains(&"Group".to_owned()));
    let group = menu.iter().find(|entry| entry.label == "Group").unwrap();
    assert_eq!(group.keys, "no room");
    assert!(matches!(menu.last().unwrap().does, Does::Send(_)));
}

#[test]
fn a_folder_can_be_sorted_by_the_columns_it_shows() {
    use fubako_core::sort::SortBy;

    let here = Location::local("/srv");
    let mut facts = facts(&here, &[]);
    let offers = |facts: &Facts<'_>, label: &str| {
        let menu = contents::for_folder(facts, false);
        let find = |items: &[Item], label: &str| {
            let mut entries = items.iter().filter_map(Item::entry);
            entries.find(|entry| entry.label == label).cloned()
        };
        let Does::Open(orders) = find(&menu, "Sort by").unwrap().does else {
            panic!("it is a submenu");
        };
        find(&orders, label).is_some()
    };
    assert!(offers(&facts, "Modified") && !offers(&facts, "Owner"));
    facts.view.columns = facts.view.columns.toggled(SortBy::Owner);
    assert!(offers(&facts, "Owner"));
    facts.view.sort.by = SortBy::Created;
    assert!(offers(&facts, "Created"), "it is sorted by that");
}
