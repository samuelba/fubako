//! Opening files in their programs, and folders in tabs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fubako_core::details::Identity;
use fubako_core::launcher::{self, Look};
use fubako_core::{Entry, Error, Location, apps, thumbs};
use iced::{Task, window};

use super::prompt::Prompt;
use super::prompt::launch::Launch;
use super::tab::Way;
use super::{App, Message};
use crate::chooser::{self, Answer, Ask};
use crate::desktop::transfer::Pending;
use crate::desktop::{self, foreign, terminal};
use crate::work;

/// The most files and folders opened at once.
pub(super) const MOST_OPENED: usize = 20;
/// The kind of all text, scripts too.
const TEXT: &str = "text/plain";

/// Whether opening a file runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runs {
    Never,
    Asked,
    AtOnce,
}

/// What kind of program a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runnable {
    Program,
    /// Text, which can be edited too.
    Script,
}

impl App {
    /// The messages of files being opened and programs being started.
    pub(super) fn update_launches(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenIn(id, name, files) => return self.open_in(id, name, files, None),
            Message::OpenWindow(folder) => return self.open_window(&folder),
            Message::CanRun(entry, Runs::Asked) | Message::Run(entry, Runs::Asked, _) => {
                self.show_prompt(Prompt::Run(entry));
            }
            Message::CanRun(entry, Runs::AtOnce) => {
                return self.start_program(entry.destination(), false);
            }
            Message::CanRun(entry, Runs::Never) => {
                return self.open_file(entry.destination().clone());
            }
            Message::Run(entry, Runs::AtOnce, in_terminal) => {
                return self.start_program(entry.destination(), in_terminal);
            }
            Message::Run(entry, Runs::Never, _) => {
                return self.toast(format!("“{}” is not a program", entry.name));
            }
            Message::Launcher(entry, look) => return self.launcher_found(entry, look),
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
            && let Some(path) = desktop_file(only)
        {
            let look = look_at_launcher(Box::new((*only).clone()), path.to_owned());
            self.end_typing();
            return look;
        }
        if let [only] = selection.as_slice()
            && may_run(only)
        {
            let entry = Box::new((*only).clone());
            self.end_typing();
            return ask_how_it_runs(entry, false, Message::CanRun);
        }
        let (folders, files): (Vec<_>, Vec<_>) =
            selection.into_iter().partition(|entry| entry.is_folder());
        let folders: Vec<Location> = folders
            .into_iter()
            .map(|entry| entry.destination().clone())
            .collect();
        let files = files.into_iter();
        let mut tasks: Vec<Task<Message>> = files
            .map(|entry| match desktop_file(entry) {
                Some(path) => self.start_or_show(path.to_owned()),
                None => self.open_file(entry.destination().clone()),
            })
            .collect();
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

    /// The only file selected, if it may be a program. Launchers start by being opened, and
    /// nothing is run where files are only chosen.
    pub(super) fn program_selected(&self) -> Option<&Entry> {
        match self.tab().folder.selection().as_slice() {
            [only] if self.choosing.is_none() && desktop_file(only).is_none() => {
                may_run(only).then_some(*only)
            }
            _ => None,
        }
    }

    pub(super) fn run_selected(&self, in_terminal: bool) -> Task<Message> {
        let Some(entry) = self.program_selected() else {
            return Task::none();
        };
        ask_how_it_runs(Box::new(entry.clone()), true, move |entry, runs| {
            Message::Run(entry, runs, in_terminal)
        })
    }

    pub(super) fn edit_selected(&self) -> Task<Message> {
        match self.program_selected() {
            Some(entry) if is_text(entry) => self.open_file(entry.destination().clone()),
            _ => Task::none(),
        }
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

    fn launcher_found(&mut self, entry: Box<Entry>, look: Result<Look, Error>) -> Task<Message> {
        match look {
            Ok(Look::Trusted) => match desktop_file(&entry) {
                Some(path) => self.start_launcher(path.to_owned(), None),
                None => Task::none(),
            },
            Ok(Look::Untrusted(launcher, file, identity)) => {
                self.show_prompt(Prompt::Launch(Box::new(Launch {
                    entry,
                    launcher,
                    file,
                    identity,
                })));
                Task::none()
            }
            Ok(Look::Other) => self.open_file(entry.destination().clone()),
            Err(error) => self.toast(format!("“{}” could not be opened: {error}", entry.name)),
        }
    }

    /// Starts the program of a launcher, which is trusted from now on if it is the one of the
    /// identity given.
    pub(super) fn start_launcher(&self, file: PathBuf, trust: Option<Identity>) -> Task<Message> {
        let name = format!("“{}”", Location::local(&file).label());
        self.launch(name, move |token| {
            let trusted = trust.map_or(Ok(()), |identity| launcher::trust(&file, identity));
            let started = trusted.and_then(|()| apps::start(&file, token));
            started.map_err(|error| error.to_string())
        })
    }

    /// Starts the program of a launcher if it is trusted, and opens it as the text it is if not.
    fn start_or_show(&self, file: PathBuf) -> Task<Message> {
        let location = Location::local(&file);
        self.launch(format!("“{}”", location.label()), move |token| {
            let opened = match launcher::look(&file) {
                Ok(Look::Trusted) => apps::start(&file, token),
                _ => apps::open(&location, token),
            };
            opened.map_err(|error| error.to_string())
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

/// The path of a desktop file on this computer, which may be a launcher.
fn desktop_file(entry: &Entry) -> Option<&Path> {
    let path = entry.destination().path()?;
    (!entry.is_folder() && *entry.content_type == *launcher::TYPE).then_some(path)
}

fn look_at_launcher(entry: Box<Entry>, path: PathBuf) -> Task<Message> {
    let look = work::run(move || launcher::look(&path));
    Task::perform(look, move |look| {
        let look = look.unwrap_or_else(|| Err(Error::Other("it failed".to_owned())));
        Message::Launcher(entry.clone(), look)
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

pub(super) fn is_text(entry: &Entry) -> bool {
    gio::content_type_is_a(&entry.content_type, TEXT)
}

/// Tells how a file runs that is opened, or that the user has `told` to run.
fn ask_how_it_runs(
    entry: Box<Entry>,
    told: bool,
    tell: impl Fn(Box<Entry>, Runs) -> Message + Send + 'static,
) -> Task<Message> {
    let file = entry.destination().path().map(ToOwned::to_owned);
    let kind = Arc::clone(&entry.content_type);
    let runs = work::run(move || file.map_or(Runs::Never, |path| how_it_runs(&path, &kind, told)));
    Task::perform(runs, move |runs| {
        tell(entry.clone(), runs.unwrap_or(Runs::Never))
    })
}

/// Text is a program only if it says what runs it. An `AppImage` is nothing but a program, and is
/// not marked as one until the user does so. On some disks all files are marked as programs.
fn how_it_runs(path: &Path, content_type: &str, told: bool) -> Runs {
    if gio::content_type_is_a(content_type, TEXT) && !starts_a_script(path) {
        Runs::Never
    } else if (told || content_type == thumbs::APPIMAGE) && launcher::is_trusted(path) {
        Runs::AtOnce
    } else {
        Runs::Asked
    }
}

pub(super) fn starts_a_script(path: &Path) -> bool {
    use std::io::Read as _;
    let mut start = [0; 2];
    let read = std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut start));
    read.is_ok() && start == *b"#!"
}

#[cfg(test)]
mod tests {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn only_trusted_appimages_run_without_asking() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        for (mode, kind, runs) in [
            (0o755, thumbs::APPIMAGE, Runs::AtOnce),
            (0o644, thumbs::APPIMAGE, Runs::Asked),
            (0o755, "application/x-executable", Runs::Asked),
            (0o755, "application/x-shellscript", Runs::Asked),
            (0o755, "text/plain", Runs::Asked),
        ] {
            std::fs::set_permissions(&file, Permissions::from_mode(mode)).unwrap();
            assert_eq!(how_it_runs(&file, kind, false), runs, "{mode:o} {kind}");
            // Who chooses Run in the menu has answered already.
            let told = if mode == 0o755 {
                Runs::AtOnce
            } else {
                Runs::Asked
            };
            assert_eq!(how_it_runs(&file, kind, true), told, "{mode:o} {kind}");
        }
        std::fs::write(&file, "notes").unwrap();
        for told in [false, true] {
            assert_eq!(how_it_runs(&file, "text/plain", told), Runs::Never);
        }
    }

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
