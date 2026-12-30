//! What the user does to files, and what follows once it is done.

use std::collections::HashSet;

use fubako_core::Location;
use fubako_core::ops::{Answer, Change, Choice, Done, Remedy, Request, names};
use iced::widget::{Id, operation};
use iced::{Task, window};
use unicode_segmentation::UnicodeSegmentation as _;

use super::jobs::{self, Job, Purpose, Question};
use super::keys::Command;
use super::{App, Message, Toast, format, tab};
use crate::desktop::uri_list::Copied;
use crate::work;

/// The changes that can be undone.
const MOST_CHANGES: usize = 50;
/// Files made by an operation that took longer than this are not selected: the user has gone on.
const STILL_THERE: std::time::Duration = std::time::Duration::from_secs(3);

/// Something to be sure about first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// Deletes files for good.
    Delete(Vec<Location>),
    /// Closes the window while there is work.
    Close(window::Id),
}

/// A file being given another name.
#[derive(Debug, Clone)]
pub struct Renaming {
    pub tab: tab::Id,
    pub file: Location,
    old: String,
    pub text: String,
    /// Why it cannot be called that.
    pub error: Option<String>,
}

pub fn name_field() -> Id {
    Id::new("name")
}

/// What was done and can be taken back, and what was taken back.
#[derive(Debug, Default)]
pub struct History {
    /// `None` stands for what cannot be taken back, so that nothing older is by mistake.
    undo: Vec<Option<Change>>,
    redo: Vec<Change>,
}

impl History {
    /// Takes in what an operation changed.
    fn record(&mut self, change: Option<Change>, lasting: bool, purpose: Purpose) {
        let Some(change) = change else {
            if lasting && purpose != Purpose::Undo {
                self.redo.clear();
                self.undo.push(None);
            }
            return;
        };
        match purpose {
            Purpose::Undo => self.redo.push(change),
            Purpose::Redo => self.undo.push(Some(change)),
            _ => {
                self.redo.clear();
                self.undo.push(Some(change));
            }
        }
        let surplus = self.undo.len().saturating_sub(MOST_CHANGES);
        self.undo.drain(..surplus);
    }
}

impl App {
    /// The selected files themselves, not where links or lists lead.
    pub(super) fn selected_files(&self) -> Vec<Location> {
        let selection = self.tab().folder.selection();
        selection
            .into_iter()
            .map(|entry| entry.location.clone())
            .collect()
    }

    pub(super) fn change(&mut self, command: Command) -> Task<Message> {
        let here = self.tab().location().clone();
        let files = self.selected_files();
        match command {
            Command::Paste => return self.paste(),
            Command::Undo => return self.revert(Purpose::Undo),
            Command::Redo => return self.revert(Purpose::Redo),
            Command::NewFolder => return self.new_folder(),
            Command::Rename => return self.begin_rename(),
            _ if files.is_empty() => return Task::none(),
            Command::Copy => return self.copy_files(files, false),
            Command::Cut => return self.copy_files(files, true),
            Command::MakeLink => {
                return self.start(Request::Link { files, into: here }, Purpose::Plain);
            }
            // What is in the trash can only go for good.
            Command::Trash if !here.is_trash() => {
                return self.start(Request::Trash(files), Purpose::Plain);
            }
            Command::Trash | Command::Delete => self.confirm = Some(Confirm::Delete(files)),
            _ => {}
        }
        Task::none()
    }

    /// Starts a file operation.
    pub(super) fn start(&mut self, request: Request, purpose: Purpose) -> Task<Message> {
        let (id, events) = self.begin(request, purpose);
        let shown = Task::perform(tokio::time::sleep(jobs::PATIENCE), move |()| {
            Message::JobShown(id)
        });
        Task::batch([
            Task::stream(events).map(move |event| Message::Job(id, event)),
            shown,
        ])
    }

    pub(super) fn begin(
        &mut self,
        request: Request,
        purpose: Purpose,
    ) -> (jobs::Id, impl futures::Stream<Item = jobs::Event> + use<>) {
        // It speaks of an earlier change, and may offer to undo or redo that one.
        self.toast = None;
        self.next_job += 1;
        let job = Job::new(self.next_job, &request, purpose);
        let events = job.run(request, &self.turns);
        let id = job.id;
        self.jobs.push(job);
        (id, events)
    }

    fn job(&mut self, id: jobs::Id) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    pub(super) fn job_event(&mut self, id: jobs::Id, event: jobs::Event) -> Task<Message> {
        let Some(job) = self.job(id) else {
            return Task::none();
        };
        match event {
            jobs::Event::Waiting => job.waiting = true,
            jobs::Event::Progress(progress) => job.advance(progress),
            // Nobody is asked about what is to stop; dropping the question answers it.
            jobs::Event::Conflict(..) | jobs::Event::Trouble(..) if job.cancelled => {}
            jobs::Event::Conflict(conflict, reply) => {
                job.question = Some(Question::Conflict {
                    conflict,
                    for_all: false,
                    reply,
                });
            }
            jobs::Event::Trouble(trouble, reply) => {
                job.question = Some(Question::Trouble { trouble, reply });
            }
            jobs::Event::Done(done) => return self.job_done(id, done),
            jobs::Event::Lost => {
                self.jobs.retain(|job| job.id != id);
                let toast = self.toast("The operation failed unexpectedly".to_owned());
                return Task::batch([toast, self.close_when_idle()]);
            }
        }
        Task::none()
    }

    fn job_done(&mut self, id: jobs::Id, done: Done) -> Task<Message> {
        let Some(index) = self.jobs.iter().position(|job| job.id == id) else {
            return Task::none();
        };
        let job = self.jobs.remove(index);
        let mut tasks = vec![self.close_when_idle()];
        if done.change.is_some() || done.lasting {
            // It may offer to undo what was the last change until now.
            self.toast = self.toast.take().filter(|toast| toast.action.is_none());
        }
        let said = match (&done.change, job.purpose) {
            (_, Purpose::Undo) if done.change.is_some() => Some(("Undone", Command::Redo)),
            (_, Purpose::Redo) if done.change.is_some() => Some(("Done again", Command::Undo)),
            (Some(Change::Trashed(items)), _) => {
                let files: Vec<Location> = items
                    .iter()
                    .map(|item| Location::local(&item.original))
                    .collect();
                let words = format!("{} moved to the trash", jobs::named(&files));
                tasks.push(self.toast_with(words, Some(("Undo", Command::Undo))));
                None
            }
            _ => None,
        };
        if let Some((words, command)) = said {
            let action = if command == Command::Redo {
                "Redo"
            } else {
                "Undo"
            };
            tasks.push(self.toast_with(words.to_owned(), Some((action, command))));
        }
        self.history.record(done.change, done.lasting, job.purpose);
        // Something else may have been copied since.
        let still = match &self.device {
            Some(device) => device.cut_files() == job.cut,
            None => self.copied.as_ref().is_some_and(|it| it.files == job.cut),
        };
        if job.purpose == Purpose::PasteCut && !done.cancelled && still {
            self.forget_cut();
        }
        // Servers do not tell when something changes.
        for tab in self
            .tabs
            .iter_mut()
            .filter(|tab| !tab.location().is_local())
        {
            let id = tab.id;
            tasks.push(tab.reload().map(move |event| Message::Tab(id, event)));
        }
        let here = self.tab().location().clone();
        let made = done.select.first();
        if job.started.elapsed() < STILL_THERE
            && made.is_some_and(|made| made.parent().as_ref() == Some(&here))
        {
            if job.purpose == Purpose::Create {
                self.name_next = made.cloned();
            }
            self.tab_mut().folder.await_files(done.select);
            tasks.push(self.name_made());
        }
        Task::batch(tasks)
    }

    pub(super) fn cancel_job(&mut self, id: jobs::Id) {
        if let Some(job) = self.job(id) {
            job.cancel();
        }
    }

    /// The first question that waits for an answer.
    pub(super) fn question(&self) -> Option<(&Job, &Question)> {
        self.jobs
            .iter()
            .find_map(|job| Some((job, job.question.as_ref()?)))
    }

    pub(super) fn answer(&mut self, id: jobs::Id, choice: Choice) {
        let Some(job) = self.job(id) else {
            return;
        };
        if let Some(Question::Conflict { for_all, reply, .. }) = job
            .question
            .take_if(|question| matches!(question, Question::Conflict { .. }))
        {
            reply.send(Answer {
                choice: Some(choice),
                for_all,
            });
        }
    }

    pub(super) fn answer_for_all(&mut self, id: jobs::Id, all: bool) {
        if let Some(job) = self.job(id)
            && let Some(Question::Conflict { for_all, .. }) = &mut job.question
        {
            *for_all = all;
        }
    }

    pub(super) fn remedy(&mut self, id: jobs::Id, remedy: Remedy) {
        let Some(job) = self.job(id) else {
            return;
        };
        if let Some(Question::Trouble { reply, .. }) = job
            .question
            .take_if(|question| matches!(question, Question::Trouble { .. }))
        {
            reply.send(remedy);
        }
    }

    pub(super) fn confirmed(&mut self) -> Task<Message> {
        match self.confirm.take() {
            Some(Confirm::Delete(files)) => self.start(Request::Delete(files), Purpose::Plain),
            Some(Confirm::Close(id)) => {
                self.closing = Some(id);
                for job in &mut self.jobs {
                    job.cancel();
                }
                self.close_when_idle()
            }
            None => Task::none(),
        }
    }

    /// Closes the window, once operations have ended if it is about to.
    pub(super) fn close(&mut self, id: window::Id) -> Task<Message> {
        if self.jobs.is_empty() {
            self.closing = Some(id);
            return self.close_when_idle();
        }
        if self.closing.is_none() {
            self.confirm = Some(Confirm::Close(id));
        }
        Task::none()
    }

    fn close_when_idle(&mut self) -> Task<Message> {
        let Some(id) = self.closing.filter(|_| self.jobs.is_empty()) else {
            return Task::none();
        };
        self.geometry.save();
        self.save_views()();
        self.drag = None;
        if let Some(device) = self.device.take() {
            device.close();
        }
        window::close(id)
    }

    fn revert(&mut self, purpose: Purpose) -> Task<Message> {
        // Changes are taken back one after another, the next once the last is done.
        let busy = |job: &Job| matches!(job.purpose, Purpose::Undo | Purpose::Redo);
        if self.jobs.iter().any(busy) {
            return Task::none();
        }
        let change = match purpose {
            Purpose::Undo => match self.history.undo.pop() {
                Some(change) => change.ok_or("Replacing and deleting cannot be undone"),
                None => Err("There is nothing to undo"),
            },
            _ => self
                .history
                .redo
                .pop()
                .ok_or("There is nothing to do again"),
        };
        match change {
            Ok(change) => self.start(Request::Revert(change), purpose),
            Err(words) => self.toast(words.to_owned()),
        }
    }

    fn copy_files(&mut self, files: Vec<Location>, cut: bool) -> Task<Message> {
        let words = format!(
            "{} {}",
            jobs::named(&files),
            if cut { "cut" } else { "copied" }
        );
        let copied = Copied { files, cut };
        if let Some(device) = &self.device
            && let Err(error) = device.copy(copied.clone())
        {
            return self.toast(format!("Nothing was copied: {error}"));
        }
        self.cut = if cut {
            copied.files.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        self.copied = Some(copied);
        self.toast(words)
    }

    fn forget_cut(&mut self) {
        self.cut.clear();
        self.copied = None;
        if let Some(device) = &self.device {
            device.forget();
        }
    }

    fn paste(&mut self) -> Task<Message> {
        let into = self.tab().location().clone();
        let Some(device) = self.device.clone() else {
            return self.pasted(into, self.copied.clone());
        };
        // Another program may take its time to tell what it copied.
        Task::perform(work::run(move || device.paste()), move |copied| {
            Message::Pasted(into.clone(), copied.flatten())
        })
    }

    pub(super) fn pasted(&mut self, into: Location, copied: Option<Copied>) -> Task<Message> {
        let Some(Copied { files, cut }) = copied else {
            return self.toast("There are no files on the clipboard".to_owned());
        };
        match (into.is_trash(), cut) {
            (true, true) => self.start(Request::Trash(files), Purpose::PasteCut),
            (true, false) => self.toast("Files cannot be copied into the trash".to_owned()),
            (false, true) => self.start(Request::Move { files, into }, Purpose::PasteCut),
            (false, false) => self.start(Request::Copy { files, into }, Purpose::Plain),
        }
    }

    fn new_folder(&mut self) -> Task<Message> {
        let folder = &self.tab().folder;
        let parent = folder.location.clone();
        if parent.is_trash() {
            return Task::none();
        }
        let mut name = "New folder".to_owned();
        let mut number = 1;
        while folder.has_name(&name) {
            number += 1;
            name = format!("New folder {number}");
        }
        self.start(Request::CreateFolder { parent, name }, Purpose::Create)
    }

    /// Asks for the name of what was just made, once it is listed.
    pub(super) fn name_made(&mut self) -> Task<Message> {
        let Some(made) = &self.name_next else {
            return Task::none();
        };
        if self.tab().folder.position(made).is_none() {
            return Task::none();
        }
        self.name_next = None;
        self.begin_rename()
    }

    fn begin_rename(&mut self) -> Task<Message> {
        let tab = self.tab();
        let selection = tab.folder.selection();
        let [entry] = selection.as_slice() else {
            return Task::none();
        };
        if tab.location().is_trash() {
            return Task::none();
        }
        let stem = entry.stem().graphemes(true).count();
        self.renaming = Some(Renaming {
            tab: tab.id,
            file: entry.location.clone(),
            old: entry.name.clone(),
            text: entry.name.clone(),
            error: None,
        });
        self.tab_mut().folder.reveal_cursor();
        operation::focus(name_field()).chain(operation::select_range(name_field(), 0, stem))
    }

    pub(super) fn name_edited(&mut self, text: String) {
        let Some(renaming) = &mut self.renaming else {
            return;
        };
        let folder = &self.tabs[self.current].folder;
        let taken = text != renaming.old && folder.has_name(&text);
        renaming.error = names::objection(&text)
            .or_else(|| taken.then_some("Something with that name already exists"))
            .map(str::to_owned);
        renaming.text = text;
    }

    /// Gives the file the name typed. One that cannot be stays in the field.
    pub(super) fn finish_rename(&mut self) -> Task<Message> {
        let possible = |renaming: &mut Renaming| renaming.error.is_none();
        let Some(renaming) = self.renaming.take_if(possible) else {
            return Task::none();
        };
        if renaming.text == renaming.old {
            return Task::none();
        }
        let request = Request::Rename {
            file: renaming.file,
            name: renaming.text,
        };
        self.start(request, Purpose::Plain)
    }

    /// Goes on to something else, with the name typed so far if it is possible.
    pub(super) fn leave_rename(&mut self) -> Task<Message> {
        let task = self.finish_rename();
        self.renaming = None;
        task
    }

    pub(super) fn toast_with(
        &mut self,
        text: String,
        action: Option<(&'static str, Command)>,
    ) -> Task<Message> {
        self.toasts += 1;
        let number = self.toasts;
        self.toast = Some(Toast {
            text,
            number,
            action,
        });
        Task::perform(tokio::time::sleep(super::TOAST_ENDS), move |()| {
            Message::ToastEnds(number)
        })
    }

    /// What deleting `files` for good means, in words.
    pub(super) fn deletion(files: &[Location]) -> String {
        match files {
            [only] => format!("Delete “{}” for good?", only.label()),
            _ => format!("Delete {} for good?", format::count(files.len(), "item")),
        }
    }
}

#[cfg(test)]
mod tests;
