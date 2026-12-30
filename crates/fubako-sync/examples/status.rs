//! Tells how the synced folders of this user are, and how long the answers took. Only reads.

use std::time::Instant;

use fubako_sync::{Asked, News, Provider, Syncthing};
use futures::StreamExt as _;

#[tokio::main]
async fn main() {
    let syncthing = Syncthing::default();
    let mut news = syncthing.news();
    let start = Instant::now();
    let Some(News::Folders(folders)) = news.next().await else {
        return;
    };
    println!("{} folders after {:?}", folders.len(), start.elapsed());
    for (number, folder) in folders.iter().enumerate() {
        let entries = std::fs::read_dir(&folder.path)
            .into_iter()
            .flatten()
            .flatten();
        let files: Vec<Asked> = entries
            .filter_map(|entry| {
                Some(Asked {
                    place: entry.file_name().into_string().ok()?,
                    is_folder: entry.file_type().is_ok_and(|kind| kind.is_dir()),
                    ..Asked::default()
                })
            })
            .collect();
        let start = Instant::now();
        let statuses = syncthing.statuses(folder.id.clone(), files).await;
        let mut counts = std::collections::BTreeMap::new();
        for status in statuses {
            *counts
                .entry(status.map_or("failed", |it| it.map_or("none", fubako_sync::Status::label)))
                .or_insert(0) += 1;
        }
        let (status, took) = (folder.status, start.elapsed());
        println!("{number}: {status:?}, {counts:?} after {took:?}");
    }
}
