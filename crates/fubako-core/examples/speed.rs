//! Times listing, sorting and matching a folder: `speed FOLDER`, or one with 50 000 empty files
//! made for it.

use std::time::Instant;

use fubako_core::sort::{Sort, SortBy};
use fubako_core::{Location, jump, list};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let made = tempfile::tempdir()?;
    let folder = std::env::args().nth(1);
    let folder = folder.map_or_else(|| made.path().to_owned(), Into::into);
    if folder == made.path() {
        let extensions = ["jpg", "txt", "rs", "tar.gz", "pdf"];
        for (index, extension) in (0..50_000).zip(extensions.iter().cycle()) {
            std::fs::write(folder.join(format!("File {index}.{extension}")), "")?;
        }
    }
    let time = |what: &str, start: Instant| println!("{what:>10}: {:?}", start.elapsed());
    let start = Instant::now();
    let mut entries = list::list(&Location::local(&folder), &gio::Cancellable::new())?;
    time("listing", start);
    println!("{:>10}: {}", "entries", entries.len());
    for by in [SortBy::Name, SortBy::Modified, SortBy::Type] {
        let start = Instant::now();
        Sort::default().toggled(by).apply(&mut entries);
        time(&format!("{by:?}"), start);
    }
    let start = Instant::now();
    let found = jump::matches(entries.iter().map(|entry| entry.folded.as_str()), "49");
    time("matching", start);
    println!("{:>10}: {}", "matches", found.len());
    Ok(())
}
