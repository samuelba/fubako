//! With settings of its own, which `scripts/test-pins.sh` starts.

use std::sync::Arc;

use fubako_core::places::Place;
use fubako_core::{Location, favorites, list, search};
use futures::StreamExt as _;
use futures::executor::block_on;

#[test]
#[ignore = "needs scripts/test-pins.sh"]
fn favorites_are_kept_told_and_listed() {
    let folder = tempfile::tempdir().unwrap();
    let place = |name: &str| Location::local(folder.path().join(name));
    std::fs::create_dir(folder.path().join("photos")).unwrap();
    for name in ["notes.txt", "photos/beach.jpg"] {
        std::fs::write(folder.path().join(name), "").unwrap();
    }
    let mut told = favorites::watch();
    let mut next = || block_on(told.next()).unwrap();
    assert!(next().is_empty());
    // A file is watched from another thread, which takes a moment to begin.
    std::thread::sleep(std::time::Duration::from_millis(500));

    let (notes, photos) = (place("notes.txt"), place("photos"));
    let files: [(Location, Arc<str>); 2] = [
        (notes.clone(), "text/plain".into()),
        (photos.clone(), "inode/directory".into()),
    ];
    let both = vec![notes.clone(), photos.clone()];
    assert_eq!(favorites::add(&files), Ok(both.clone()));
    assert_eq!(next(), both);

    let here = Place::Favorites.location().unwrap();
    let none = gio::Cancellable::new();
    assert!(list::entry(&here, &none).unwrap().is_folder());
    let listed = list::list(&here, &none).unwrap();
    let places: Vec<_> = listed.into_iter().map(|entry| entry.location).collect();
    assert_eq!(places, both);

    let query = search::Query::new("beach", false).unwrap();
    let mut found = Vec::new();
    search::search(&[here], &query, &none, |entries| found.extend(entries)).unwrap();
    assert_eq!(found.len(), 1, "what is in them is found too");

    let elsewhere = place("pictures");
    std::fs::rename(folder.path().join("photos"), folder.path().join("pictures")).unwrap();
    let followed = favorites::follow(&[(photos, elsewhere.clone())]);
    assert_eq!(followed, Ok(vec![notes.clone(), elsewhere.clone()]));
    assert_eq!(favorites::remove(&[notes]), Ok(vec![elsewhere]));
}
