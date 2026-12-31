//! What is done to files: copying, moving, renaming, the trash, and undoing it again.
//!
//! An operation runs on a thread of its own from start to end. Whatever needs a decision goes
//! through a [`Dialog`]. Nothing is overwritten without asking, a file being copied only gets
//! its name once it is whole, and links are never followed when something is removed.

mod copy;
mod delete;
mod drain;
mod leave;
pub mod names;
mod root;
mod trash;

use std::collections::HashMap;
use std::path::PathBuf;

use gio::prelude::*;

use crate::{Entry, Error, Location, list};
pub use copy::one_disk;
pub use trash::Item;

/// The stack an operation needs: it goes into folders as deep as [`DEEPEST`].
pub const STACK: usize = 64 << 20;
/// How many folders may be inside each other. A path on this computer cannot have more.
const DEEPEST: usize = 2100;

/// Something to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Copy {
        files: Vec<Location>,
        into: Location,
    },
    Move {
        files: Vec<Location>,
        into: Location,
    },
    /// Copies files beside themselves.
    Duplicate(Vec<Location>),
    /// Makes links to files.
    Link {
        files: Vec<Location>,
        into: Location,
    },
    Rename {
        file: Location,
        name: String,
    },
    /// Gives many files other names, which may be those that others of them had.
    RenameAll(Vec<(Location, String)>),
    CreateFolder {
        parent: Location,
        name: String,
    },
    CreateFile {
        parent: Location,
        name: String,
        template: Option<Location>,
    },
    Trash(Vec<Location>),
    /// Removes files for good.
    Delete(Vec<Location>),
    /// Takes files out of the trash, each to where it was.
    Restore(Vec<(Location, PathBuf)>),
    /// Takes a change back. What that changes can be taken back too, which redoes it.
    Revert(Change),
}

/// What an operation changed, as far as it can be taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Files that went from the first place to the second.
    Moved(Vec<(Location, Location)>),
    /// Files that were not there before.
    Made(Vec<Location>),
    Trashed(Vec<Item>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    pub change: Option<Change>,
    /// The files to select afterwards.
    pub select: Vec<Location>,
    pub cancelled: bool,
    /// Something was replaced or deleted, which cannot be taken back.
    pub lasting: bool,
    /// How many files were left as they were.
    pub skipped: usize,
    /// Why a drive did not write everything, which ended the operation. Any of the copies on it
    /// may be broken.
    pub lost: Option<Error>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// The file being worked on.
    pub name: String,
    pub files: u64,
    pub bytes: u64,
    /// The files and bytes in all, once they are counted.
    pub total: Option<(u64, u64)>,
}

/// A file is already where another is to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub source: Entry,
    pub target: Entry,
    /// Both are one file, reached by two ways, or the source is a link to the target.
    /// Replacing it by itself would lose it.
    pub same: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Choice {
    /// Puts the file in place of the other.
    Replace,
    /// Puts what is in the folder into the other.
    Merge,
    /// Gives the file another name.
    KeepBoth,
    Skip,
}

impl Conflict {
    /// What can be done about it. A folder is never replaced as a whole: that would remove
    /// files nobody was shown.
    pub fn choices(&self) -> &'static [Choice] {
        match (is_tree(&self.source), is_tree(&self.target)) {
            _ if self.same => &[Choice::KeepBoth, Choice::Skip],
            (true, true) => &[Choice::Merge, Choice::KeepBoth, Choice::Skip],
            (false, false) => &[Choice::Replace, Choice::KeepBoth, Choice::Skip],
            _ => &[Choice::KeepBoth, Choice::Skip],
        }
    }
}

/// `None` cancels the whole operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub choice: Option<Choice>,
    /// The same goes for every other conflict of this kind.
    pub for_all: bool,
}

/// Something did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub file: Location,
    pub error: Error,
    /// The file cannot go to the trash, but it can be deleted.
    pub untrashable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remedy {
    Retry,
    Skip,
    SkipAll,
    /// Deletes what cannot go to the trash.
    Delete,
    DeleteAll,
    Cancel,
}

/// Who decides while an operation runs.
pub trait Dialog {
    /// Called often: for every file, and many times for large ones.
    fn progress(&mut self, progress: &Progress);
    fn conflict(&mut self, conflict: &Conflict) -> Answer;
    fn trouble(&mut self, trouble: &Trouble) -> Remedy;
    /// Much data is about to be copied: blocks until other operations are done with theirs, or
    /// until this one is cancelled.
    fn wait_turn(&mut self, _cancellable: &gio::Cancellable) {}
}

/// The operation was cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stop;

/// Does what `request` says. Blocks until it is done; `cancellable` ends it from another thread.
/// The thread it runs on needs a stack of [`STACK`] bytes.
pub fn run(request: Request, dialog: &mut dyn Dialog, cancellable: &gio::Cancellable) -> Done {
    let mut work = Work::new(dialog, cancellable);
    let cancelled = work.carry_out(request).is_err();
    let lost = work.finish();
    let change = if !work.trashed.is_empty() {
        Some(Change::Trashed(work.trashed))
    } else if !work.moved.is_empty() {
        Some(Change::Moved(work.moved))
    } else if !work.made.is_empty() {
        Some(Change::Made(work.made))
    } else {
        None
    };
    Done {
        change,
        select: work.select,
        cancelled: cancelled || lost.is_some(),
        lasting: work.lasting,
        skipped: work.skipped,
        lost,
    }
}

/// True for a folder itself, and not for a link to one.
fn is_tree(entry: &Entry) -> bool {
    entry.is_folder() && entry.link.is_none()
}

struct Work<'a> {
    dialog: &'a mut dyn Dialog,
    cancellable: &'a gio::Cancellable,
    progress: Progress,
    /// The answers given for all conflicts, by whether the source and the target are folders.
    choices: HashMap<(bool, bool), Choice>,
    skip_all: bool,
    delete_all: bool,
    made: Vec<Location>,
    moved: Vec<(Location, Location)>,
    trashed: Vec<Item>,
    select: Vec<Location>,
    /// What was copied so far, while that is part of a move.
    copied: Option<Vec<leave::Copied>>,
    drains: drain::Drains,
    /// How many folders deep the work is.
    depth: usize,
    lasting: bool,
    skipped: usize,
}

impl<'a> Work<'a> {
    fn new(dialog: &'a mut dyn Dialog, cancellable: &'a gio::Cancellable) -> Self {
        Self {
            dialog,
            cancellable,
            progress: Progress::default(),
            choices: HashMap::new(),
            skip_all: false,
            delete_all: false,
            made: Vec::new(),
            moved: Vec::new(),
            trashed: Vec::new(),
            select: Vec::new(),
            copied: None,
            drains: drain::Drains::new(),
            depth: 0,
            lasting: false,
            skipped: 0,
        }
    }

    fn carry_out(&mut self, request: Request) -> Result<(), Stop> {
        match request {
            Request::Copy { files, into } => self.copy_all(&files, &into),
            Request::Move { files, into } => self.move_all(&files, &into),
            Request::Duplicate(files) => self.duplicate_all(&files),
            Request::Link { files, into } => self.link_all(&files, &into),
            Request::Rename { file, name } => self.rename(&file, &name),
            Request::RenameAll(files) => self.rename_all(files),
            Request::CreateFolder { parent, name } => self.create_folder(&parent, &name),
            Request::CreateFile {
                parent,
                name,
                template,
            } => self.create_file(&parent, &name, template.as_ref()),
            Request::Trash(files) | Request::Revert(Change::Made(files)) => self.trash_all(&files),
            Request::Delete(files) => {
                self.lasting = true;
                self.delete_all(&files)
            }
            Request::Restore(files) => self.restore_all(files),
            Request::Revert(Change::Moved(pairs)) => self.move_back(&pairs),
            Request::Revert(Change::Trashed(items)) => self.take_out(items),
        }
    }

    /// Waits for the drives that were copied to, as they may be pulled out next. Tells why one of
    /// them did not write everything.
    fn finish(&mut self) -> Option<Error> {
        let mut lost = None;
        for mut drain in std::mem::take(&mut self.drains).into_values().flatten() {
            match drain.finish() {
                Ok(()) if self.check().is_err() => {}
                Ok(()) => self.dialog.progress(&self.progress),
                Err(error) => lost = Some(error),
            }
        }
        lost
    }

    fn check(&self) -> Result<(), Stop> {
        if self.cancellable.is_cancelled() {
            return Err(Stop);
        }
        Ok(())
    }

    /// Does something with `file`, asking what to do as long as it fails. `None` when the file
    /// is to be skipped.
    fn attempt<T>(
        &mut self,
        file: &Location,
        mut action: impl FnMut(&mut Self) -> crate::Result<T>,
    ) -> Result<Option<T>, Stop> {
        loop {
            self.check()?;
            let error = match action(self) {
                Ok(value) => return Ok(Some(value)),
                Err(Error::Cancelled) => return Err(Stop),
                Err(error) => error,
            };
            match self.ask(file, error, false)? {
                Remedy::Retry => {}
                _ => return Ok(None),
            }
        }
    }

    /// Asks what to do about an error. The answer is never `Cancel`.
    fn ask(&mut self, file: &Location, error: Error, untrashable: bool) -> Result<Remedy, Stop> {
        if untrashable && self.delete_all {
            return Ok(Remedy::Delete);
        }
        if self.skip_all {
            self.skipped += 1;
            return Ok(Remedy::Skip);
        }
        let trouble = Trouble {
            file: file.clone(),
            error,
            untrashable,
        };
        match self.dialog.trouble(&trouble) {
            Remedy::Cancel => Err(Stop),
            Remedy::Retry => Ok(Remedy::Retry),
            remedy @ (Remedy::Delete | Remedy::DeleteAll) if untrashable => {
                self.delete_all |= remedy == Remedy::DeleteAll;
                Ok(Remedy::Delete)
            }
            remedy => {
                self.skip_all |= remedy == Remedy::SkipAll;
                self.skipped += 1;
                Ok(Remedy::Skip)
            }
        }
    }

    fn settle(&mut self, conflict: &Conflict) -> Result<Choice, Stop> {
        let kind = (is_tree(&conflict.source), is_tree(&conflict.target));
        let before = self.choices.get(&kind);
        if let Some(choice) = before.filter(|choice| conflict.choices().contains(choice)) {
            return Ok(*choice);
        }
        let answer = self.dialog.conflict(conflict);
        let choice = answer.choice.ok_or(Stop)?;
        // An answer that does not fit must not do harm.
        let choice = if conflict.choices().contains(&choice) {
            choice
        } else {
            Choice::Skip
        };
        if answer.for_all && !conflict.same {
            self.choices.insert(kind, choice);
        }
        Ok(choice)
    }

    /// Does something with what is in a folder, unless that is too deep.
    fn inside<T>(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<T, Stop>,
    ) -> Result<crate::Result<T>, Stop> {
        if self.depth >= DEEPEST {
            let words = "Too many folders are inside each other";
            return Ok(Err(Error::Other(words.to_owned())));
        }
        self.depth += 1;
        let done = work(self);
        self.depth -= 1;
        done.map(Ok)
    }

    fn begin(&mut self, file: &Location) {
        self.progress.name = file.label();
        self.dialog.progress(&self.progress);
    }

    fn entry(&self, file: &Location) -> crate::Result<Entry> {
        list::entry(file, self.cancellable)
    }

    /// True if something is there, even a broken link.
    fn exists(&self, file: &Location) -> bool {
        match file {
            Location::Local(path) => path.symlink_metadata().is_ok(),
            Location::Remote(_) => file.file().query_exists(Some(self.cancellable)),
        }
    }

    /// A name like `name` that is still free in `folder`.
    fn free_place(&self, folder: &Location, name: &std::ffi::OsStr, tree: bool) -> Location {
        let taken = |name: &std::ffi::OsStr| self.exists(&folder.join(name));
        folder.join(names::another(name, tree, taken))
    }
}

#[cfg(test)]
mod tests;
