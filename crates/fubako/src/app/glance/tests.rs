use std::path::PathBuf;

use fubako_archive::{Item, Kind};
use fubako_ui::Palette;

use super::look::listing;
use super::*;
use crate::app::folder::Pick;
use crate::app::keys::Command;
use crate::app::preview::demo;

fn item(path: &str, kind: Kind, size: u64) -> Item {
    Item {
        path: PathBuf::from(path),
        kind,
        size,
        modified: None,
        mode: None,
    }
}

fn select(app: &mut App, position: usize) {
    app.tab_mut().folder.pick(position, Pick::Only);
    let _ = app.update(Message::Unfocused);
}

#[test]
fn an_archive_is_a_tree_with_the_folders_it_only_implies() {
    let listing = listing(vec![
        item("b.txt", Kind::File, 5),
        item("a/deep/c.txt", Kind::File, 7),
        item("a/", Kind::Folder, 0),
        item("a/b", Kind::Link("deep".into()), 0),
    ]);
    let rows: Vec<_> = listing
        .rows
        .iter()
        .map(|row| (row.depth, row.name.as_str(), row.folder))
        .collect();
    let expected = [
        (0, "a", true),
        (1, "b", false),
        (1, "deep", true),
        (2, "c.txt", false),
        (0, "b.txt", false),
    ];
    assert_eq!(rows, expected);
    assert_eq!((listing.files, listing.bytes), (3, 12));
    assert!(!listing.is_cut());
}

#[tokio::test]
async fn the_preview_follows_the_selection_and_late_answers_are_dropped() {
    let mut app = demo(Palette::DARK);
    select(&mut app, 4);
    assert!(app.glance.subject.is_none(), "it is not shown");
    let _ = app.update(Message::Command(Command::TogglePreview));
    let first = app.glance.number;
    assert!(app.glance.subject.is_some());
    select(&mut app, 5);
    assert_ne!(app.glance.number, first);
    let _ = app.update(Message::Glanced(first, Content::Nothing));
    assert!(app.glance.content.is_none());
    let _ = app.update(Message::Glanced(app.glance.number, Content::Nothing));
    assert!(app.glance.content.is_some());
    select(&mut app, 5);
    assert!(app.glance.content.is_some(), "still the same file");
    let _ = app.update(Message::Command(Command::TogglePreview));
    assert!(app.glance.subject.is_none() && app.glance.content.is_none());
}

#[tokio::test]
async fn the_preview_leaves_room_for_the_files() {
    let mut app = demo(Palette::DARK);
    app.window.width = 1000.0;
    let _ = app.update(Message::GlanceResized(600.0));
    assert_eq!(app.glance_width(1000.0), 400.0);
    let _ = app.update(Message::GlanceResized(-50.0));
    assert_eq!(app.glance_width(1000.0), 1000.0 - LEFT_FOR_FILES);
    let _ = app.update(Message::GlanceResized(990.0));
    assert_eq!(app.glance_width(1000.0), LEAST_WIDTH);
    assert_eq!(app.glance_width(400.0), LEAST_WIDTH);
}

#[tokio::test]
async fn only_links_to_the_web_are_followed() {
    let mut app = demo(Palette::DARK);
    let _ = app.update(Message::LinkFollowed("file:///etc/passwd".to_owned()));
    assert!(app.toast.is_some());
}
