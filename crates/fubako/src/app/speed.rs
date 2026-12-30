//! How long the window takes with very large folders. Only on request, as the times depend on the
//! computer:
//!
//! `cargo test --release -p fubako -- --ignored --nocapture large_folders`

use std::time::{Duration, Instant};

use fubako_core::{Location, list};
use fubako_ui::Palette;
use iced_test::Simulator;

use super::keys::Command;

use super::App;
use super::preview::{WINDOW, demo};
use crate::storage::views::Mode;

/// The median of a few runs.
fn time(app: &mut App, mut run: impl FnMut(&mut App)) -> Duration {
    let mut times: Vec<Duration> = (0..9)
        .map(|_| {
            let start = Instant::now();
            run(app);
            start.elapsed()
        })
        .collect();
    times.sort();
    times[times.len() / 2]
}

/// Builds the window and lays it out, as before every frame.
fn frame(app: &App) {
    let _ = Simulator::with_size(iced::Settings::default(), WINDOW, app.view());
}

#[tokio::test]
#[ignore = "it measures"]
async fn large_folders() {
    for count in [100, 10_000, 50_000] {
        let folder = tempfile::tempdir().unwrap();
        for index in 0..count {
            let ending = ["jpg", "txt", "rs", "pdf"][index % 4];
            let name = format!("File {} of many.{ending}", index * 7919 % count);
            std::fs::write(folder.path().join(name), "").unwrap();
        }
        let place = Location::local(folder.path());
        let files = list::list(&place, &gio::Cancellable::new()).unwrap();
        let mut app = demo(Palette::DARK);
        app.tab_mut().folder.fill(files.clone());
        for mode in [Mode::Grid, Mode::List] {
            let _ = app.command(Command::Show(mode));
            let middle = app.tab().folder.geometry().furthest() / 2.0;
            app.tab_mut().folder.scroll_to(middle);
            println!(
                "{count:>6} {mode:?} frame:      {:?}",
                time(&mut app, |app| frame(app))
            );
        }
        let fill = time(&mut app, |app| app.tab_mut().folder.fill(files.clone()));
        println!("{count:>6} listed again:    {fill:?}");
        let all = time(&mut app, |app| drop(app.command(Command::SelectAll)));
        println!("{count:>6} select all:      {all:?}");
        println!(
            "{count:>6} frame, all:      {:?}",
            time(&mut app, |app| frame(app))
        );
        let typed = time(&mut app, |app| {
            app.end_typing();
            let _ = app.type_name("9".to_owned());
        });
        println!("{count:>6} type a letter:   {typed:?}");
        println!(
            "{count:>6} frame, typing:   {:?}",
            time(&mut app, |app| frame(app))
        );
    }
}
