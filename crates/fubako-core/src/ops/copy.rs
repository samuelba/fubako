//! Copying, moving, renaming and making files.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::Metadata;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use gio::prelude::*;
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;

use super::{Choice, Conflict, Stop, Work, drain, is_tree, names, root};
use crate::{Entry, Error, Location, list, pins};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Copy,
    Move,
}

/// Where a file ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Placed {
    /// At a place that was free, or in place of another file.
    At(Location),
    /// Its files went into a folder that was already there.
    Merged,
    /// Nowhere, or not all of it.
    Not,
}

impl Work<'_> {
    pub(super) fn copy_all(&mut self, files: &[Location], into: &Location) -> Result<(), Stop> {
        self.count(files)?;
        for file in files {
            self.place(file, into, Mode::Copy)?;
        }
        Ok(())
    }

    pub(super) fn move_all(&mut self, files: &[Location], into: &Location) -> Result<(), Stop> {
        // Within a disk files only change their names.
        if files.iter().any(|file| !one_disk(file, into)) {
            self.count(files)?;
        }
        for file in files {
            self.place(file, into, Mode::Move)?;
        }
        Ok(())
    }

    pub(super) fn duplicate_all(&mut self, files: &[Location]) -> Result<(), Stop> {
        self.count(files)?;
        for file in files {
            if let Some(folder) = file.parent() {
                self.place(file, &folder, Mode::Copy)?;
            }
        }
        Ok(())
    }

    /// Moves files back to where they were, the last one first.
    pub(super) fn move_back(&mut self, pairs: &[(Location, Location)]) -> Result<(), Stop> {
        let far = |(before, now): &(Location, Location)| {
            before
                .parent()
                .is_some_and(|folder| !one_disk(now, &folder))
        };
        if pairs.iter().any(far) {
            let files: Vec<Location> = pairs.iter().map(|(_, now)| now.clone()).collect();
            self.count(&files)?;
        }
        for (before, now) in pairs.iter().rev() {
            if !self.make_room(before)? {
                continue;
            }
            if let Placed::At(place) = self.put(now, before, Mode::Move, true)? {
                self.select.push(place);
            }
        }
        Ok(())
    }

    /// Makes the folder `file` was in again, if it was removed since. False if that fails.
    pub(super) fn make_room(&mut self, file: &Location) -> Result<bool, Stop> {
        let Some(folder) = file.path().and_then(Path::parent) else {
            return Ok(true);
        };
        let made = self.attempt(file, |_| Ok(std::fs::create_dir_all(folder)?))?;
        Ok(made.is_some())
    }

    /// Puts one of the files asked for into a folder.
    fn place(&mut self, file: &Location, into: &Location, mode: Mode) -> Result<(), Stop> {
        let name = self.attempt(file, |work| work.name_of(file))?;
        let Some(name) = name else {
            return Ok(());
        };
        let beside = file.parent().as_ref() == Some(into);
        if beside && mode == Mode::Move {
            return Ok(());
        }
        let inside = self.attempt(file, |_| {
            if !contains(file, into) {
                return Ok(());
            }
            let words = "A folder cannot go into itself";
            Err(Error::Other(words.to_owned()))
        })?;
        if inside.is_none() {
            return Ok(());
        }
        let target = if beside {
            let tree = self.entry(file).is_ok_and(|entry| is_tree(&entry));
            self.free_place(into, &name, tree)
        } else {
            into.join(&name)
        };
        match self.put(file, &target, mode, true)? {
            Placed::At(place) => self.select.push(place),
            Placed::Merged => self.select.push(target),
            Placed::Not => {}
        }
        Ok(())
    }

    /// The name a file keeps. In the trash and in lists of recent files that is not what it is
    /// called there.
    fn name_of(&self, file: &Location) -> crate::Result<OsString> {
        if matches!(file.scheme(), "trash" | "recent") {
            return Ok(self.entry(file)?.name.into());
        }
        file.file_name().ok_or(Error::NotFound)
    }

    /// The places of what is in `folder` in another. What has no possible name is left out.
    fn pairs(&mut self, inside: &[Entry], target: &Location) -> Vec<(Location, Location)> {
        let mut pairs = Vec::with_capacity(inside.len());
        for child in inside {
            match child.location.file_name() {
                Some(name) => pairs.push((child.location.clone(), target.join(name))),
                None => self.skipped += 1,
            }
        }
        pairs
    }

    /// Puts `source` to `target`, asking when something is there. `record` keeps what is made to
    /// undo it; not needed within a folder that is itself new.
    pub(super) fn put(
        &mut self,
        source: &Location,
        target: &Location,
        mode: Mode,
        record: bool,
    ) -> Result<Placed, Stop> {
        self.begin(source);
        let Some(entry) = self.attempt(source, |work| work.entry(source))? else {
            return Ok(Placed::Not);
        };
        // What is in a new folder needs no other look.
        if record && !self.guarded(source, target, mode)? {
            return Ok(Placed::Not);
        }
        let mut target = target.clone();
        let mut replace = false;
        loop {
            if !replace && let Ok(existing) = self.entry(&target) {
                let conflict = Conflict {
                    source: entry.clone(),
                    target: existing,
                    same: is_same(source, &target),
                };
                match self.settle(&conflict)? {
                    Choice::Skip => {
                        self.skipped += 1;
                        return Ok(Placed::Not);
                    }
                    Choice::Merge => return self.merge(source, &target, mode),
                    Choice::Replace => replace = true,
                    Choice::KeepBoth => {
                        let (Some(folder), Some(name)) = (target.parent(), target.file_name())
                        else {
                            return Ok(Placed::Not);
                        };
                        target = self.free_place(&folder, &name, is_tree(&entry));
                    }
                }
            }
            let put = self.attempt(source, |work| {
                match work.put_once(&entry, &target, mode, replace, record) {
                    // Something took the place just now, so that is asked about.
                    Err(Failed::Because(Error::Exists)) if !replace => Ok(None),
                    Err(Failed::Because(error)) => Err(error),
                    Err(Failed::Stopped) => Err(Error::Cancelled),
                    Ok(placed) => Ok(Some(placed)),
                }
            })?;
            match put {
                Some(Some(placed)) => return Ok(placed),
                Some(None) => {}
                None => return Ok(Placed::Not),
            }
        }
    }

    /// False if this would have the rights of root where someone else can misuse them.
    fn guarded(&mut self, source: &Location, target: &Location, mode: Mode) -> Result<bool, Stop> {
        let cancellable = self.cancellable;
        let from = source.parent().filter(|_| mode == Mode::Move);
        let folders = [target.parent(), from];
        let guarded = self.attempt(target, |_| {
            let mut folders = folders.iter().flatten();
            folders.try_for_each(|folder| root::guard(folder, cancellable))
        })?;
        Ok(guarded.is_some())
    }

    fn put_once(
        &mut self,
        entry: &Entry,
        target: &Location,
        mode: Mode,
        replace: bool,
        record: bool,
    ) -> Result<Placed, Failed> {
        let source = &entry.location;
        if mode == Mode::Move
            && !is_brought(source, target)
            && rename(source, target, replace, self.cancellable)?
        {
            self.progress.files += 1;
            self.lasting |= replace;
            if let (Some(from), Some(to)) = (source.path(), target.path()) {
                pins::follow(from, to);
            }
            if record && !replace {
                self.moved.push((source.clone(), target.clone()));
            }
            return Ok(Placed::At(target.clone()));
        }
        if mode == Mode::Move {
            self.copied = Some(Vec::new());
        }
        // From here on a move is a copy, after which the source goes.
        let whole = if is_tree(entry) {
            self.copy_tree(entry, target, record && mode == Mode::Copy)?
        } else {
            self.copy_file(entry, target, replace)?;
            self.lasting |= replace;
            if record && mode == Mode::Copy && !replace {
                self.made.push(target.clone());
            }
            true
        };
        if mode == Mode::Copy {
            return Ok(Placed::At(target.clone()));
        }
        let copied = self.copied.take().unwrap_or_default();
        // What could not be copied stays where it was, with all the rest.
        if !whole {
            return Ok(Placed::Not);
        }
        // The source is only removed once the drive has it all.
        if let Some(disk) = self.find_drain(target)
            && let Some(Some(drain)) = self.drains.get_mut(&disk)
        {
            drain.finish().map_err(|_| Stop)?;
        }
        if record && !replace {
            self.moved.push((source.clone(), target.clone()));
        }
        if source.is_trash() {
            // Its files only go whole, and nothing changes in there.
            let files = self.progress.files;
            self.delete(source)?;
            self.progress.files = files;
        } else {
            self.leave(copied, target)?;
            if let Some(path) = source.path()
                && path.symlink_metadata().is_err()
            {
                pins::forget(path);
            }
        }
        Ok(Placed::At(target.clone()))
    }

    /// Copies a folder to a free place. False if something in it was left out.
    fn copy_tree(
        &mut self,
        entry: &Entry,
        target: &Location,
        record: bool,
    ) -> Result<bool, Failed> {
        let source = &entry.location;
        create_folder(target, entry.mode.is_some(), self.cancellable)?;
        let brought = is_brought(source, target);
        if brought {
            root::set(target, "unix::mode", 0o700, self.cancellable)?;
        }
        if record {
            self.made.push(target.clone());
        }
        self.note(source, None);
        self.progress.files += 1;
        let skipped = self.skipped;
        let cancellable = self.cancellable;
        let inside = self.attempt(source, |_| list::list(source, cancellable))?;
        let pairs = self.pairs(inside.as_deref().unwrap_or_default(), target);
        self.inside(|work| {
            for (child, place) in &pairs {
                work.put(child, place, Mode::Copy, false)?;
            }
            Ok(())
        })??;
        // Last, since a folder may not allow its owner to write, and every file changes its time.
        let flags = gio::FileCopyFlags::ALL_METADATA | gio::FileCopyFlags::NOFOLLOW_SYMLINKS;
        let kept = if brought {
            root::settle(entry, target, cancellable)
        } else {
            let (from, to) = (source.file(), target.file());
            let kept = from.copy_attributes(&to, flags, Some(cancellable));
            kept.map_err(Error::from)
        };
        if let Err(error) = kept {
            tracing::debug!(%error, "a copied folder lost attributes");
        }
        Ok(inside.is_some() && self.skipped == skipped)
    }

    /// Puts what is in a folder into another that is already there.
    fn merge(&mut self, source: &Location, target: &Location, mode: Mode) -> Result<Placed, Stop> {
        let cancellable = self.cancellable;
        let Some(inside) = self.attempt(source, |_| list::list(source, cancellable))? else {
            return Ok(Placed::Not);
        };
        let pairs = self.pairs(&inside, target);
        let mut all = pairs.len() == inside.len();
        let done = self.inside(|work| {
            for (child, place) in &pairs {
                all &= work.put(child, place, mode, true)? != Placed::Not;
            }
            Ok(())
        })?;
        if let Err(error) = done {
            self.ask(source, error, false)?;
            all = false;
        }
        if mode == Mode::Move && all {
            // Only an empty folder is removed this way.
            let removed = match source {
                Location::Local(path) => std::fs::remove_dir(path).map_err(Error::from),
                Location::Remote(_) => {
                    let deleted = source.file().delete(Some(cancellable));
                    deleted.map_err(Error::from)
                }
            };
            if let Err(error) = removed {
                tracing::debug!(%error, "a merged folder stays");
            }
        }
        Ok(if all { Placed::Merged } else { Placed::Not })
    }

    fn copy_file(&mut self, entry: &Entry, target: &Location, replace: bool) -> Result<(), Failed> {
        let source = &entry.location;
        let stamp = match self.copied {
            Some(_) => Some(self.stamp(source)?),
            None => None,
        };
        // Beside the target under another name, so that half a file never looks like a whole one,
        // and what is replaced is there until then.
        let part = part_for(target, replace);
        let place = part.as_ref().unwrap_or(target);
        let mut flags = gio::FileCopyFlags::NOFOLLOW_SYMLINKS | gio::FileCopyFlags::ALL_METADATA;
        if replace && part.is_none() {
            flags |= gio::FileCopyFlags::OVERWRITE;
        }
        let before = self.progress.bytes;
        let disk = self.find_drain(target);
        let mut lost = false;
        let cancellable = self.cancellable;
        let copied = {
            let (progress, dialog) = (&mut self.progress, &mut *self.dialog);
            let mut drain = disk.and_then(|disk| self.drains.get_mut(&disk)?.as_mut());
            let mut tell = |done: i64, all: i64| {
                let bytes = before + u64::try_from(done).unwrap_or(0);
                let more = bytes.saturating_sub(progress.bytes);
                progress.bytes = bytes;
                if let Some(drain) = &mut drain {
                    // A large file is on the drive before it gets its name.
                    let last = done == all && bytes - before >= drain::LEAST;
                    match drain.add(more, last) {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(_) => {
                            lost = true;
                            cancellable.cancel();
                            return;
                        }
                    }
                }
                dialog.progress(progress);
            };
            if is_brought(source, target) {
                let old = replace.then_some(target);
                root::bring(entry, place, old, cancellable, &mut tell)
            } else {
                let (from, to) = (source.file(), place.file());
                from.copy(&to, flags, Some(cancellable), Some(&mut tell))
                    .map_err(Error::from)
            }
        };
        let copied = if lost { Err(Error::Cancelled) } else { copied };
        let finished = copied.and_then(|()| match &part {
            Some(part) if rename(part, target, replace, self.cancellable)? => Ok(()),
            Some(_) => Err(Error::Other("The copy cannot get its name".to_owned())),
            None => Ok(()),
        });
        if let Err(error) = finished {
            self.progress.bytes = before;
            // What was there before the copy is not touched.
            if let Some(part) = &part {
                let _ = part.file().delete(gio::Cancellable::NONE);
            } else if !replace && error != Error::Exists {
                let _ = target.file().delete(gio::Cancellable::NONE);
            }
            return Err(error.into());
        }
        self.progress.files += 1;
        if stamp.is_some() {
            self.note(source, stamp);
        }
        Ok(())
    }

    /// Waits until other operations are done, and counts what is to be copied, for the progress.
    fn count(&mut self, files: &[Location]) -> Result<(), Stop> {
        self.dialog.wait_turn(self.cancellable);
        self.check()?;
        let mut total = (0, 0);
        for file in files {
            self.begin(file);
            count(file, self.cancellable, &mut total);
            self.check()?;
        }
        self.progress.total = Some(total);
        Ok(())
    }

    pub(super) fn link_all(&mut self, files: &[Location], into: &Location) -> Result<(), Stop> {
        for file in files {
            let linked = self.attempt(file, |work| {
                let (Some(path), Some(name)) = (file.path(), file.file_name()) else {
                    let words = "Only files on this computer can have links";
                    return Err(Error::Other(words.to_owned()));
                };
                let Some(folder) = into.path() else {
                    return Err(Error::Other("There cannot be links there".to_owned()));
                };
                let mut link = folder.join(&name);
                if link.symlink_metadata().is_ok() {
                    let mut name = OsString::from("Link to ");
                    name.push(path.file_name().unwrap_or_default());
                    link = folder.join(&name);
                    if link.symlink_metadata().is_ok() {
                        let other = work.free_place(into, &name, path.is_dir());
                        link = other.path().map_or(link, Path::to_owned);
                    }
                }
                std::os::unix::fs::symlink(path, &link)?;
                Ok(Location::Local(link))
            })?;
            if let Some(link) = linked {
                self.made.push(link.clone());
                self.select.push(link);
            }
        }
        Ok(())
    }

    pub(super) fn rename(&mut self, file: &Location, name: &str) -> Result<(), Stop> {
        let Some(folder) = file.parent() else {
            return Ok(());
        };
        let target = folder.join(name);
        if target == *file {
            return Ok(());
        }
        let renamed = self.attempt(file, |work| {
            if let Some(objection) = names::objection(name) {
                return Err(Error::Other(objection.to_owned()));
            }
            if let (Some(from), Some(to)) = (file.path(), target.path()) {
                rename_local(from, to, false)?;
                pins::follow(from, to);
                return Ok(target.clone());
            }
            let renamed = file.file().set_display_name(name, Some(work.cancellable))?;
            Ok(Location::of_file(&renamed))
        })?;
        if let Some(target) = renamed {
            self.moved.push((file.clone(), target.clone()));
            self.select.push(target);
        }
        Ok(())
    }

    /// Renames files so that each name is free by the time it is needed.
    pub(super) fn rename_all(&mut self, files: Vec<(Location, String)>) -> Result<(), Stop> {
        self.progress.total = Some((files.len() as u64, 0));
        let places: HashMap<Location, usize> = files
            .iter()
            .enumerate()
            .map(|(index, (file, _))| (file.clone(), index))
            .collect();
        let in_the_way = |(file, name): &(Location, String)| {
            let target = file.parent()?.join(name);
            places.get(&target).copied()
        };
        let next: Vec<Option<usize>> = files.iter().map(in_the_way).collect();
        let mut files: Vec<Option<(Location, String)>> = files.into_iter().map(Some).collect();
        for first in 0..files.len() {
            // Each file here waits for the one after it to make way.
            let mut waiting = Vec::new();
            let mut waits = HashSet::new();
            let mut at = Some(first);
            let mut circle = false;
            while let Some(index) = at.filter(|index| files[*index].is_some()) {
                if !waits.insert(index) {
                    // One that only waits for itself can go ahead.
                    circle = waiting.last() != Some(&index);
                    break;
                }
                waiting.push(index);
                at = next[index];
            }
            let mut chain: Vec<(Location, String)> = waiting
                .into_iter()
                .rev()
                .filter_map(|index| files[index].take())
                .collect();
            if circle {
                self.rename_circle(chain)?;
                continue;
            }
            for (file, name) in chain.drain(..) {
                self.begin(&file);
                self.rename(&file, &name)?;
                self.progress.files += 1;
            }
        }
        Ok(())
    }

    /// Renames files of which each takes the name of the one before it, and the first that of the
    /// last. That is done for all of them or for none, as one has to be put aside meanwhile.
    fn rename_circle(&mut self, mut circle: Vec<(Location, String)>) -> Result<(), Stop> {
        let before = self.moved.len();
        let Some((last, _)) = circle.last_mut() else {
            return Ok(());
        };
        let Some(aside) = self.step_aside(last)? else {
            return Ok(());
        };
        *last = aside.clone();
        for (file, name) in circle {
            self.begin(&file);
            let already = self.moved.len();
            let renamed = self.rename(&file, &name);
            if self.moved.len() == already {
                self.take_back(before);
                renamed?;
                break;
            }
            self.progress.files += 1;
        }
        self.select.retain(|file| *file != aside);
        Ok(())
    }

    /// Gives files their old names again, except the first so many that were moved. Neither
    /// questions nor a cancellation come between.
    fn take_back(&mut self, first: usize) {
        while self.moved.len() > first {
            let Some((old, new)) = self.moved.pop() else {
                return;
            };
            let back = match (new.path(), old.path(), old.file_name()) {
                (Some(from), Some(to), _) => {
                    rename_local(from, to, false).map(|_| pins::follow(from, to))
                }
                (_, _, Some(name)) => new
                    .file()
                    .set_display_name(&name.to_string_lossy(), gio::Cancellable::NONE)
                    .map(drop)
                    .map_err(Error::from),
                _ => return,
            };
            if let Err(error) = back {
                tracing::warn!(%error, file = %new.display(), "a file kept its new name");
                self.moved.push((old, new));
                return;
            }
            self.select.retain(|file| *file != new);
        }
    }

    /// Gives `file` a name nobody waits for, and tells where it is now.
    fn step_aside(&mut self, file: &Location) -> Result<Option<Location>, Stop> {
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return Ok(None);
        };
        // Should the program end before it has its new name, this one tells what it is.
        let start: String = name.to_string_lossy().chars().take(40).collect();
        let free = (1..1000)
            .map(|number| format!("Being renamed {number} {start}"))
            .find(|name| !self.exists(&folder.join(name)));
        let Some(name) = free else {
            return Ok(None);
        };
        let before = self.moved.len();
        self.rename(file, &name)?;
        let moved = self.moved.get(before);
        Ok(moved.map(|(_, place)| place.clone()))
    }

    pub(super) fn create_folder(&mut self, parent: &Location, name: &str) -> Result<(), Stop> {
        let target = parent.join(name);
        let cancellable = self.cancellable;
        self.create(target, name, |target| {
            create_folder(target, false, cancellable)
        })
    }

    pub(super) fn create_file(
        &mut self,
        parent: &Location,
        name: &str,
        template: Option<&Location>,
    ) -> Result<(), Stop> {
        let target = parent.join(name);
        let cancellable = self.cancellable;
        self.create(target, name, |target| {
            let file = target.file();
            if let Some(template) = template {
                let flags = gio::FileCopyFlags::TARGET_DEFAULT_PERMS;
                template
                    .file()
                    .copy(&file, flags, Some(cancellable), None)?;
            } else {
                let stream = file.create(gio::FileCreateFlags::NONE, Some(cancellable))?;
                stream.close(Some(cancellable))?;
            }
            Ok(())
        })
    }

    fn create(
        &mut self,
        target: Location,
        name: &str,
        make: impl Fn(&Location) -> crate::Result<()>,
    ) -> Result<(), Stop> {
        let made = self.attempt(&target, |_| match names::objection(name) {
            Some(objection) => Err(Error::Other(objection.to_owned())),
            None => make(&target),
        })?;
        if made.is_some() {
            self.made.push(target.clone());
            self.select.push(target);
        }
        Ok(())
    }
}

/// Why one try did not work.
enum Failed {
    Because(Error),
    /// The operation was cancelled further down.
    Stopped,
}

impl From<Error> for Failed {
    fn from(error: Error) -> Self {
        Self::Because(error)
    }
}

impl From<Stop> for Failed {
    fn from(_: Stop) -> Self {
        Self::Stopped
    }
}

/// True if `folder` is `file` or in it, by whichever path.
fn contains(file: &Location, folder: &Location) -> bool {
    if folder.is_within(file) {
        return true;
    }
    let (Some(file), Some(folder)) = (file.path(), folder.path()) else {
        return false;
    };
    // A link to a folder is copied as a link, which holds nothing.
    if file.is_symlink() {
        return false;
    }
    match (file.canonicalize(), folder.canonicalize()) {
        (Ok(file), Ok(folder)) => folder.starts_with(file),
        _ => false,
    }
}

/// Where a file is until it is whole. `None` if it has to be written in place: phones cannot
/// rename, and on a server it is only worth it when there is something to lose.
fn part_for(target: &Location, replace: bool) -> Option<Location> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    const RENAMING: &[&str] = &["admin", "dav", "davs", "ftp", "ftps", "nfs", "sftp", "smb"];
    let renames = replace && RENAMING.contains(&target.scheme());
    if !target.is_local() && !renames {
        return None;
    }
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!(".fubako-{}-{number}.part", std::process::id());
    Some(target.parent()?.join(name))
}

/// True if a file of the user, or from elsewhere, comes to a place of root.
fn is_brought(source: &Location, target: &Location) -> bool {
    root::is_root(target) && !root::is_root(source)
}

/// True if both are one file, or `source` is a link to `target`.
fn is_same(source: &Location, target: &Location) -> bool {
    if source == target {
        return true;
    }
    let (Some(from), Some(to)) = (path_of(source), path_of(target)) else {
        return false;
    };
    let Ok(to) = to.symlink_metadata() else {
        return false;
    };
    let is_target = |status: std::io::Result<Metadata>| {
        status.is_ok_and(|status| (status.dev(), status.ino()) == (to.dev(), to.ino()))
    };
    is_target(from.symlink_metadata()) || is_target(from.metadata())
}

/// The path of a file on this computer, also if it is reached as its administrator.
fn path_of(file: &Location) -> Option<PathBuf> {
    match file {
        Location::Local(path) => Some(path.clone()),
        Location::Remote(uri) => {
            let path = uri.strip_prefix("admin://")?;
            let bytes = percent_encoding::percent_decode(path.as_bytes()).collect();
            Some(OsString::from_vec(bytes).into())
        }
    }
}

/// Moves a file by giving it another name. False if that is not possible, as between disks.
fn rename(
    source: &Location,
    target: &Location,
    replace: bool,
    cancellable: &gio::Cancellable,
) -> crate::Result<bool> {
    if let (Some(source), Some(target)) = (source.path(), target.path()) {
        return rename_local(source, target, replace);
    }
    let mut flags =
        gio::FileCopyFlags::NO_FALLBACK_FOR_MOVE | gio::FileCopyFlags::NOFOLLOW_SYMLINKS;
    if replace {
        flags |= gio::FileCopyFlags::OVERWRITE;
    }
    let moved = source
        .file()
        .move_(&target.file(), flags, Some(cancellable), None);
    match moved {
        Ok(()) => Ok(true),
        Err(error)
            if error.matches(gio::IOErrorEnum::NotSupported)
                || error.matches(gio::IOErrorEnum::WouldRecurse) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

fn rename_local(source: &Path, target: &Path, replace: bool) -> crate::Result<bool> {
    let flags = if replace {
        RenameFlags::empty()
    } else {
        RenameFlags::NOREPLACE
    };
    let renamed = match renameat_with(CWD, source, CWD, target, flags) {
        // Some file systems cannot promise that nothing is replaced.
        Err(Errno::INVAL | Errno::NOSYS) if !replace => {
            if target.symlink_metadata().is_ok() {
                return Err(Error::Exists);
            }
            rustix::fs::rename(source, target)
        }
        // Where case does not count, `a` is in the way of its own new name `A`.
        Err(Errno::EXIST) if is_one_file(source, target) => rustix::fs::rename(source, target),
        renamed => renamed,
    };
    match renamed {
        Ok(()) => Ok(true),
        Err(Errno::XDEV) => Ok(false),
        Err(error) => Err(std::io::Error::from(error).into()),
    }
}

/// True if both names stand for one file that has only one.
fn is_one_file(a: &Path, b: &Path) -> bool {
    match (a.symlink_metadata(), b.symlink_metadata()) {
        (Ok(a), Ok(b)) => {
            let count = if a.is_dir() { 1 } else { a.nlink() };
            count == 1 && (a.dev(), a.ino()) == (b.dev(), b.ino())
        }
        _ => false,
    }
}

/// True if a file can go into `folder` by changing its name.
pub fn one_disk(file: &Location, folder: &Location) -> bool {
    match (file.path(), folder.path()) {
        (Some(file), Some(folder)) => match (file.symlink_metadata(), folder.metadata()) {
            (Ok(file), Ok(folder)) => file.dev() == folder.dev(),
            _ => true,
        },
        // Of servers that do not tell, nothing is known.
        (None, None) => server(file).is_some_and(|it| Some(it) == server(folder)),
        _ => false,
    }
}

/// What GVfs calls the server or share a remote file is on.
fn server(file: &Location) -> Option<glib::GString> {
    const SERVER: &str = "id::filesystem";
    let flags = gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS;
    let info = file
        .file()
        .query_info(SERVER, flags, gio::Cancellable::NONE);
    info.ok()?.attribute_string(SERVER)
}

/// Makes a folder; a `private` one may only be read by its owner until it gets the permissions
/// of the folder it is a copy of.
fn create_folder(
    folder: &Location,
    private: bool,
    cancellable: &gio::Cancellable,
) -> crate::Result<()> {
    match folder {
        Location::Local(path) => {
            let mode = if private { 0o700 } else { 0o777 };
            Ok(std::fs::DirBuilder::new().mode(mode).create(path)?)
        }
        Location::Remote(_) => Ok(folder.file().make_directory(Some(cancellable))?),
    }
}

/// Adds the files in `file`, itself included, and their bytes to `total`. What cannot be read is
/// not counted; copying it will tell why.
fn count(file: &Location, cancellable: &gio::Cancellable, total: &mut (u64, u64)) {
    let mut waiting = vec![file.clone()];
    while let Some(file) = waiting.pop() {
        if cancellable.is_cancelled() {
            return;
        }
        total.0 += 1;
        match &file {
            Location::Local(path) => {
                let Ok(status) = path.symlink_metadata() else {
                    continue;
                };
                if status.is_dir() {
                    let inside = std::fs::read_dir(path).into_iter().flatten().flatten();
                    waiting.extend(inside.map(|entry| Location::Local(entry.path())));
                } else if status.is_file() {
                    total.1 += status.len();
                }
            }
            Location::Remote(_) => match list::entry(&file, cancellable) {
                Ok(entry) if is_tree(&entry) => {
                    let inside = list::list(&file, cancellable).unwrap_or_default();
                    waiting.extend(inside.into_iter().map(|entry| entry.location));
                }
                Ok(entry) => total.1 += entry.size.unwrap_or(0),
                Err(_) => {}
            },
        }
    }
}
