//! Dialogs the user opens, in which something is filled in or looked at.

pub mod compress;
pub mod connect;
pub mod kind;
pub mod launch;
pub mod open_with;
pub mod properties;
pub mod rename;
mod run;

use std::sync::Arc;

use fubako_core::details::{Amount, Details};
use fubako_core::ops::Request;
use fubako_core::{Entry, Error, Location};
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::operation;
use iced::{Element, Task};

use super::archives::Secret;
use super::programs::{Choice, Program};
use super::settings::{self, Panel};
use super::tab::Way;
use super::{App, Message};
use crate::storage::settings::Packing;
use compress::Compress;
use connect::Connect;
use launch::Launch;
use open_with::OpenWith;
use properties::Properties;
use rename::Rename;

#[derive(Debug)]
pub enum Prompt {
    Compress(Compress),
    OpenWith(OpenWith),
    /// What to do with a file that can be run.
    Run(Box<Entry>),
    /// Whether to trust a launcher.
    Launch(Box<Launch>),
    Properties(Box<Properties>),
    /// The programs for a kind of file.
    Kind(kind::Programs),
    Rename(Box<Rename>),
    Connect(Connect),
    Settings(Box<Panel>),
}

#[derive(Debug, Clone)]
pub enum Event {
    Name(String),
    Packing(Packing),
    Password(Secret),
    ShowPassword(bool),
    Programs(Vec<Program>),
    Search(String),
    Pick(usize),
    PickProgram(String),
    /// The programs for a kind of file after this many changes, and what went wrong with the last.
    Choice(u64, Choice, Option<String>),
    Change(kind::Change),
    /// The program files of this kind are opened in.
    Usual(Option<Program>),
    /// Asks for another.
    ChangeUsual,
    /// Works out the checksum.
    Sum,
    /// How many bytes were read for it.
    Summed(u64),
    SumDone(Result<String, Error>),
    CopySum,
    Always(bool),
    Run {
        in_terminal: bool,
    },
    /// Trusts the launcher and starts its program.
    Launch,
    /// Opens the file that could be run in its program instead.
    Show,
    Entry(Result<Box<Entry>, Error>),
    Details(Result<Details, Error>),
    /// How much there is so far, and whether that is all.
    Measured(Amount, bool),
    /// Sets permission bits, or takes them away.
    Mode(u32, bool),
    Rename(rename::Edit),
    Address(String),
    /// Strikes a server from the list of those used before.
    Forget(usize),
    Setting(settings::Edit),
    Submit,
}

impl App {
    /// An event of the prompt with this number; those of earlier ones are dropped.
    pub(super) fn prompt_event(&mut self, number: u64, event: Event) -> Task<Message> {
        if number != self.prompts {
            return Task::none();
        }
        let Some(prompt) = &mut self.prompt else {
            return Task::none();
        };
        match (prompt, event) {
            (Prompt::Compress(_), Event::Submit) => return self.pack(),
            (Prompt::Compress(compress), event) => compress.update(event),
            (Prompt::OpenWith(_), Event::Submit) => return self.open_with_chosen(),
            (Prompt::OpenWith(open), event) => {
                let task = open.update(event);
                return task.map(move |event| Message::Prompt(number, event));
            }
            (Prompt::Run(_), Event::Run { in_terminal }) => return self.run_file(in_terminal),
            (Prompt::Run(entry), Event::Show) => {
                let file = entry.destination().clone();
                self.prompt = None;
                return self.open_file(file);
            }
            (Prompt::Launch(launch), Event::Show) => {
                let file = launch.entry.destination().clone();
                self.prompt = None;
                return self.open_file(file);
            }
            (Prompt::Launch(_), Event::Launch) => return self.trust_and_launch(),
            (Prompt::Properties(_), Event::Submit) => self.prompt = None,
            (Prompt::Properties(properties), Event::ChangeUsual) => {
                let Some((kind, files)) = properties.of_kind() else {
                    return Task::none();
                };
                return self.show_programs(kind, files);
            }
            (Prompt::Kind(_), Event::Submit) => return self.leave_prompt(),
            (Prompt::Kind(programs), event) => {
                let task = programs.update(event);
                return task.map(move |event| Message::Prompt(number, event));
            }
            (Prompt::Properties(properties), Event::CopySum) => {
                let sum = properties.copy_sum();
                return sum.map_or_else(Task::none, |sum| self.copy_text(sum));
            }
            (Prompt::Properties(properties), event) => {
                let task = properties.update(event);
                return task.map(move |event| Message::Prompt(number, event));
            }
            (Prompt::Rename(_), Event::Submit) => return self.rename_all(),
            (Prompt::Rename(rename), Event::Rename(edit)) => {
                let mode = match &edit {
                    rename::Edit::Mode(mode) => Some(*mode),
                    _ => None,
                };
                rename.update(edit);
                if let Some(mode) = mode {
                    return operation::focus(rename::field(mode));
                }
            }
            (Prompt::Connect(connect), event) => {
                let target = connect.update(event, &mut self.settings);
                return self.go_to_server(target);
            }
            (Prompt::Settings(_), Event::Setting(edit)) => return self.change_setting(edit),
            (Prompt::Settings(panel), Event::Submit) if panel.is_editing() => {
                return self.change_setting(settings::Edit::ActionDone);
            }
            (Prompt::Run(_) | Prompt::Launch(_) | Prompt::Rename(_) | Prompt::Settings(_), _) => {}
        }
        Task::none()
    }

    pub(super) fn show_prompt(&mut self, prompt: Prompt) -> u64 {
        self.prompts += 1;
        self.prompt = Some(prompt);
        self.prompts
    }

    /// Shows the programs for a kind of file, to go back to the properties of `files` if any.
    pub(super) fn show_programs(&mut self, kind: Arc<str>, files: Vec<Location>) -> Task<Message> {
        let (programs, look) = kind::Programs::new(kind, files, self.thumbs.scale);
        let number = self.show_prompt(Prompt::Kind(programs));
        let look = look.map(move |event| Message::Prompt(number, event));
        Task::batch([look, operation::focus(open_with::search_field())])
    }

    /// Closes the prompt, or goes back to the one it came from.
    pub(super) fn leave_prompt(&mut self) -> Task<Message> {
        match self.prompt.take() {
            Some(Prompt::Kind(programs)) if !programs.files.is_empty() => {
                self.show_properties(programs.files)
            }
            _ => Task::none(),
        }
    }

    /// A key no field in the prompt has taken.
    pub(super) fn prompt_key(&mut self, key: &Key) -> Task<Message> {
        match key {
            Key::Named(Named::Escape) => {
                let editing = match &mut self.prompt {
                    Some(Prompt::Settings(panel)) => panel.stop_editing(),
                    _ => false,
                };
                if !editing {
                    return self.leave_prompt();
                }
            }
            Key::Named(Named::Enter) => return self.prompt_event(self.prompts, Event::Submit),
            Key::Named(Named::ArrowDown | Named::ArrowUp) => {
                if let Some(Prompt::OpenWith(open)) = &mut self.prompt {
                    let by = if *key == Key::Named(Named::ArrowUp) {
                        -1
                    } else {
                        1
                    };
                    return open.step(by);
                }
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn prompt_view<'a>(&'a self, prompt: &'a Prompt) -> Element<'a, Message> {
        let number = self.prompts;
        let send = move |event| Message::Prompt(number, event);
        match prompt {
            Prompt::Compress(compress) => compress.view(self.palette, send),
            Prompt::OpenWith(open) => open.view(self.palette, send),
            Prompt::Run(entry) => run::view(entry, self.palette, send),
            Prompt::Launch(launch) => launch.view(self.palette, send),
            Prompt::Properties(properties) => properties.view(self, send),
            Prompt::Kind(programs) => programs.view(self.palette, send),
            Prompt::Rename(rename) => rename.view(self.palette, send),
            Prompt::Connect(connect) => connect.view(&self.settings.servers, self.palette, send),
            Prompt::Settings(panel) => {
                self.settings_view(panel, move |edit| send(Event::Setting(edit)))
            }
        }
    }

    fn go_to_server(&mut self, target: Option<Location>) -> Task<Message> {
        let Some(server) = target else {
            return Task::none();
        };
        self.prompt = None;
        self.go(server, Way::To)
    }

    fn rename_all(&mut self) -> Task<Message> {
        let Some(Prompt::Rename(rename)) = self.prompt.take_if(|prompt| match prompt {
            Prompt::Rename(rename) => rename.is_ready(),
            _ => false,
        }) else {
            return Task::none();
        };
        let request = Request::RenameAll(rename.renames());
        self.start(request, super::jobs::Purpose::Plain)
    }

    fn pack(&mut self) -> Task<Message> {
        let Some(Prompt::Compress(compress)) = self.prompt.take_if(|prompt| match prompt {
            Prompt::Compress(compress) => compress.objection().is_none(),
            _ => false,
        }) else {
            return Task::none();
        };
        let packing = compress.packing;
        self.settings.change(|settings| settings.packing = packing);
        let work = super::jobs::Work::Pack(compress.into_pack());
        self.start(work, super::jobs::Purpose::Archive)
    }

    fn open_with_chosen(&mut self) -> Task<Message> {
        let Some(Prompt::OpenWith(open)) = self.prompt.take_if(|prompt| match prompt {
            Prompt::OpenWith(open) => open.chosen().is_some(),
            _ => false,
        }) else {
            return Task::none();
        };
        let Some(program) = open.chosen().cloned() else {
            return Task::none();
        };
        let kind = open.kind.clone().filter(|_| open.always);
        self.open_in(program.id, program.name, open.files, kind)
    }

    fn run_file(&mut self, in_terminal: bool) -> Task<Message> {
        let Some(Prompt::Run(entry)) = self.prompt.take() else {
            return Task::none();
        };
        self.start_program(entry.destination(), in_terminal)
    }

    fn trust_and_launch(&mut self) -> Task<Message> {
        let Some(Prompt::Launch(launch)) = self.prompt.take() else {
            return Task::none();
        };
        let Launch { file, identity, .. } = *launch;
        self.start_launcher(file, Some(identity))
    }

    /// The files a command is for: the selected ones, or the folder itself.
    pub(super) fn meant(&self) -> Vec<Location> {
        let selection = self.tab().folder.selection();
        if selection.is_empty() {
            return vec![self.tab().location().clone()];
        }
        selection
            .into_iter()
            .map(|entry| entry.destination().clone())
            .collect()
    }
}
