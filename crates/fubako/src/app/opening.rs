//! Opening files in their programs, and folders in tabs.

use std::sync::Arc;

use fubako_core::{Entry, Location, apps};
use iced::{Task, window};

use super::prompt::Prompt;
use super::tab::Way;
use super::{App, Message};
use crate::chooser::{self, Answer, Ask};
use crate::desktop::transfer::Pending;
use crate::desktop::{self, foreign, terminal};
use crate::work;

/// The most files and folders opened at once.
pub(super) const MOST_OPENED: usize = 20;

impl App {
    /// The messages of files being opened and programs being started.
    pub(super) fn update_launches(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenIn(id, name, files) => return self.open_in(id, name, files, None),
            Message::OpenWindow(folder) => return self.open_window(&folder),
            Message::CanRun(entry, true) => {
                self.show_prompt(Prompt::Run(entry));
            }
            Message::CanRun(entry, false) => return self.open_file(entry.destination().clone()),
            Message::Launched(name, Err(error)) => {
                return self.toast(format!("{name} could not be opened: {error}"));
            }
            _ => {}
        }
        Task::none()
    }

    /// Opens the selected files, and folders here or each in its own tab.
    pub(super) fn open_selection(&mut self, in_tabs: bool) -> Task<Message> {
        if self.choosing.is_some() {
            return self.open_chosen(in_tabs);
        }
        let selection = self.tab().folder.selection();
        if selection.len() > MOST_OPENED {
            return self.toast(format!("No more than {MOST_OPENED} files open at once"));
        }
        if let [only] = selection.as_slice()
            && may_run(only)
        {
            let entry = Box::new((*only).clone());
            self.end_typing();
            return ask_whether_it_runs(entry);
        }
        let (folders, files): (Vec<_>, Vec<_>) =
            selection.into_iter().partition(|entry| entry.is_folder());
        let folders: Vec<Location> = folders
            .into_iter()
            .map(|entry| entry.destination().clone())
            .collect();
        let files: Vec<Location> = files
            .into_iter()
            .map(|entry| entry.destination().clone())
            .collect();
        let mut tasks: Vec<Task<Message>> =
            files.into_iter().map(|file| self.open_file(file)).collect();
        self.end_typing();
        match folders.as_slice() {
            [only] if !in_tabs => tasks.push(self.go(only.clone(), Way::To)),
            _ => tasks.extend(
                folders
                    .into_iter()
                    .map(|folder| self.open_tab_behind(folder)),
            ),
        }
        Task::batch(tasks)
    }

    pub(super) fn open_window(&mut self, folder: &Location) -> Task<Message> {
        match desktop::launch::window(folder) {
            Ok(()) => Task::none(),
            Err(error) => self.toast(format!("No new window: {error}")),
        }
    }

    /// Opens a file in the program meant for it.
    pub(super) fn open_file(&self, file: Location) -> Task<Message> {
        let name = format!("“{}”", file.label());
        self.launch(name, move |token| {
            apps::open(&file, token).map_err(|error| error.to_string())
        })
    }

    /// Opens `files` in the program with this `id`, and from now on all files of a `kind` if one
    /// is given.
    pub(super) fn open_in(
        &self,
        id: String,
        name: String,
        files: Vec<Location>,
        kind: Option<Arc<str>>,
    ) -> Task<Message> {
        self.launch(name, move |token| {
            if let Some(kind) = kind {
                apps::make_default(&id, &kind).map_err(|error| error.to_string())?;
            }
            apps::open_in(&id, &files, token).map_err(|error| error.to_string())
        })
    }

    /// Runs a file, in a terminal if wanted.
    pub(super) fn start_program(&mut self, file: &Location, in_terminal: bool) -> Task<Message> {
        let name = format!("“{}”", file.label());
        let path = file.reachable_path();
        let folder = path.as_deref().and_then(std::path::Path::parent);
        let (Some(folder), Some(path)) = (folder.map(ToOwned::to_owned), path) else {
            return self.toast(format!("{name} cannot be run from there"));
        };
        let terminal = self.settings.terminal.clone();
        self.launch(name, move |token| {
            if in_terminal {
                terminal.run(&path, &folder, token)
            } else {
                terminal::start(path.as_os_str(), Vec::new(), &folder, token)
            }
        })
    }

    /// Starts something that is to come to the front, off the window's thread.
    pub(super) fn launch(
        &self,
        name: String,
        start: impl FnOnce(Option<&str>) -> Result<(), String> + Send + 'static,
    ) -> Task<Message> {
        let device = self.device.clone();
        let mut start = Some(start);
        ask_token(device).then(move |pending| {
            let (Some(start), name) = (start.take(), name.clone()) else {
                return Task::none();
            };
            let started = work::run(move || {
                let token = pending.and_then(Pending::wait);
                start(token.as_deref())
            });
            Task::perform(started, move |started| {
                let started = started.unwrap_or_else(|| Err("it failed".to_owned()));
                Message::Launched(name.clone(), started)
            })
        })
    }
}

impl App {
    /// Has files chosen in a window of its own, above this one.
    pub(super) fn ask_files(&self, ask: Ask) -> Task<Result<Option<Answer>, String>> {
        let device = self.device.clone();
        let parent = window::latest().then(|id| match id {
            Some(id) => window::run(id, foreign::export),
            None => Task::done(None),
        });
        parent.then(move |parent| {
            let ask = Ask {
                parent,
                ..ask.clone()
            };
            ask_token(device.clone()).then(move |pending| {
                let ask = ask.clone();
                Task::future(async move {
                    let token = work::run(move || pending.and_then(Pending::wait)).await;
                    chooser::ask(&ask, token.flatten()).await
                })
            })
        })
    }
}

/// Asks the compositor for a token with which a program may come to the front.
fn ask_token(mut device: Option<desktop::transfer::Device>) -> Task<Option<Pending>> {
    window::latest().then(move |window| {
        // Taken, since this stays until the program has started, and the window may close before.
        let (Some(id), Some(device)) = (window, device.take()) else {
            return Task::done(None);
        };
        window::run(id, move |window| {
            let asked = device.ask_token(window);
            asked
                .inspect_err(|error| tracing::debug!(%error, "no activation token"))
                .ok()
        })
    })
}

/// Whether a file may be a program: it is on this computer, is marked as one, and is of a kind
/// that can be.
fn may_run(entry: &Entry) -> bool {
    !entry.is_folder()
        && entry.destination().is_local()
        && entry.is_executable()
        && gio::content_type_can_be_executable(&entry.content_type)
}

/// Text is a program only if it says what runs it. On some disks all files are marked as programs.
fn ask_whether_it_runs(entry: Box<Entry>) -> Task<Message> {
    let file = entry.destination().path().map(ToOwned::to_owned);
    let is_text = gio::content_type_is_a(&entry.content_type, "text/plain");
    let runs = work::run(move || !is_text || file.is_some_and(|path| starts_a_script(&path)));
    Task::perform(runs, move |runs| {
        Message::CanRun(entry.clone(), runs.unwrap_or(false))
    })
}

fn starts_a_script(path: &std::path::Path) -> bool {
    use std::io::Read as _;
    let mut start = [0; 2];
    let read = std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut start));
    read.is_ok() && start == *b"#!"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_says_what_runs_it() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        for (text, runs) in [("#!/bin/sh\n", true), ("# notes", false), ("#", false)] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(starts_a_script(&file), runs);
        }
        assert!(!starts_a_script(&folder.path().join("missing")));
    }
}
