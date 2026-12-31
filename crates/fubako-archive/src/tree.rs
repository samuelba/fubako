//! The files being unpacked, in a folder of their own until all are there.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _, symlink};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use rustix::fs::{AtFlags, CWD, RenameFlags, Timespec, Timestamps};
use tempfile::TempDir;

use crate::pace::Pace;
use crate::{Error, Item, Kind, Outcome, Result, unreadable};

pub(crate) struct Tree {
    /// Removed with everything in it unless the files get their final name.
    root: TempDir,
    into: PathBuf,
    /// Links lead anywhere, so they are only made when nothing is written anymore.
    links: Vec<(PathBuf, PathBuf)>,
    same: Vec<(PathBuf, PathBuf)>,
    /// Permissions and times of folders, which writing into them would change or prevent.
    folders: Vec<(PathBuf, Option<u32>, Option<SystemTime>)>,
    skipped: usize,
}

impl Tree {
    pub fn new(into: &Path) -> Result<Self> {
        let root = tempfile::Builder::new()
            .prefix(".extracting-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(into)?;
        Ok(Self {
            root,
            into: into.to_owned(),
            links: Vec::new(),
            same: Vec::new(),
            folders: Vec::new(),
            skipped: 0,
        })
    }

    pub fn root(&self) -> &Path {
        self.root.path()
    }

    pub fn add(&mut self, item: Item, data: &mut dyn Read, pace: &Pace<'_>) -> Result<()> {
        pace.check()?;
        let Some(inside) = inside(&item.path) else {
            tracing::warn!(path = %item.path.display(), "left out, as it leads out of the folder");
            self.skipped += 1;
            return Ok(());
        };
        if inside.as_os_str().is_empty() {
            // The folder all is in, as `tar c .` has it.
            return Ok(());
        }
        pace.name(&inside);
        let path = self.root().join(&inside);
        let failed = |error: io::Error| match unreadable(error) {
            Error::Io(error) => Error::File {
                path: inside.clone(),
                error,
            },
            other => other,
        };
        if let Some(parent) = path.parent() {
            create_folders(parent).map_err(failed)?;
        }
        match item.kind {
            Kind::Folder => {
                create_folders(&path).map_err(failed)?;
                self.folders.push((path, item.mode, item.modified));
            }
            Kind::File => write(&path, item.mode, item.modified, data, pace).map_err(failed)?,
            Kind::Link(target) => self.links.push((path, target)),
            Kind::Same(target) => match crate::tree::inside(&target) {
                Some(target) => self.same.push((path, self.root().join(target))),
                None => self.skipped += 1,
            },
            Kind::Special => self.skipped += 1,
        }
        Ok(())
    }

    /// Takes links, as path in here and target, in place of what another program made of them:
    /// a link that leads elsewhere, an empty file, or nothing.
    pub fn link_later(&mut self, links: Vec<(PathBuf, PathBuf)>) -> Result<()> {
        for (path, target) in links {
            let path = self.root().join(path);
            match fs::symlink_metadata(&path) {
                Ok(made) if made.is_symlink() || (made.is_file() && made.len() == 0) => {
                    fs::remove_file(&path)?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => continue,
            }
            self.links.push((path, target));
        }
        Ok(())
    }

    /// Lets the owner into all folders another program made, or they could not be removed.
    pub fn open_folders(&self) -> Result<()> {
        let mut folders = vec![self.root().to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder)? {
                let entry = entry?;
                // This says what a link is, not where it leads.
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let mode = entry.metadata()?.permissions().mode();
                if mode & 0o700 != 0o700 {
                    let mode = Permissions::from_mode((mode & 0o777) | 0o700);
                    fs::set_permissions(entry.path(), mode)?;
                }
                folders.push(entry.path());
            }
        }
        Ok(())
    }

    /// Makes the links, and puts everything where it belongs.
    pub fn settle(mut self, stem: &OsStr, pace: &Pace<'_>) -> Result<Outcome> {
        self.link(pace)?;
        let umask = umask();
        for (path, mode, modified) in self.folders.iter().rev() {
            // Its owner can always get into a folder and remove what is in it.
            let mode = (mode.unwrap_or(0o777) & 0o777 & !umask) | 0o700;
            // A link that has the same name took its place.
            if !fs::symlink_metadata(path).is_ok_and(|it| it.is_dir()) {
                continue;
            }
            fs::set_permissions(path, Permissions::from_mode(mode))?;
            if let Some(modified) = modified {
                set_modified(path, *modified);
            }
        }
        let mut names = fs::read_dir(self.root())?;
        let first = names.next().transpose()?.ok_or(Error::Empty)?;
        let single = names.next().is_none();
        let path = if single {
            let name = first.file_name();
            let folder = first.file_type()?.is_dir();
            settle(&first.path(), &self.into, &name, folder)?
        } else {
            let mode = 0o777 & !umask;
            fs::set_permissions(self.root(), Permissions::from_mode(mode))?;
            settle(self.root(), &self.into, stem, true)?
        };
        if !single {
            // It has another name now, so there is nothing left to remove.
            let _ = self.root.keep();
        }
        Ok(Outcome {
            path,
            skipped: self.skipped,
        })
    }

    fn link(&mut self, pace: &Pace<'_>) -> Result<()> {
        // The first of a name counts, as it does when they are made.
        let mut leads: HashMap<PathBuf, PathBuf> = self.links.iter().rev().cloned().collect();
        for (path, target) in std::mem::take(&mut self.same) {
            pace.check()?;
            // It may be the same as a link, which is not there yet.
            if let Some(target) = leads.get(&target).cloned() {
                leads.entry(path.clone()).or_insert_with(|| target.clone());
                self.links.push((path, target));
                continue;
            }
            let is_file = fs::symlink_metadata(&target).is_ok_and(|it| it.is_file());
            let linked = is_file
                && !path.exists()
                && (fs::hard_link(&target, &path).is_ok() || fs::copy(&target, &path).is_ok());
            self.skipped += usize::from(!linked);
        }
        for (path, target) in std::mem::take(&mut self.links) {
            pace.check()?;
            if let Err(error) = symlink(&target, &path) {
                tracing::warn!(%error, path = %path.display(), "no link");
                self.skipped += 1;
            }
        }
        Ok(())
    }
}

/// Where `path` is within the folder everything goes to. `None` if that would lead out of it.
pub(crate) fn inside(path: &Path) -> Option<PathBuf> {
    let mut inside = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => inside.push(name),
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    Some(inside)
}

fn create_folders(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

fn write(
    path: &Path,
    mode: Option<u32>,
    modified: Option<SystemTime>,
    data: &mut dyn Read,
    pace: &Pace<'_>,
) -> io::Result<()> {
    // An archive that was added to has the newer file behind the older.
    if fs::symlink_metadata(path).is_ok_and(|it| it.is_file()) {
        fs::remove_file(path)?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode.unwrap_or(0o666) & 0o777)
        .open(path)?;
    copy(data, &mut file, pace)?;
    if let Some(modified) = modified
        && let Err(error) = file.set_modified(modified)
    {
        tracing::debug!(%error, "no time");
    }
    Ok(())
}

fn copy(data: &mut dyn Read, file: &mut File, pace: &Pace<'_>) -> io::Result<()> {
    let mut buffer = vec![0; 1 << 17];
    loop {
        // A small archive can hold much, so reading it does not notice soon enough.
        pace.check()?;
        match data.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => file.write_all(&buffer[..read])?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn set_modified(path: &Path, time: SystemTime) {
    let Ok(since) = time.duration_since(SystemTime::UNIX_EPOCH) else {
        return;
    };
    let time = Timespec {
        tv_sec: since.as_secs().try_into().unwrap_or(0),
        tv_nsec: since.subsec_nanos().into(),
    };
    let times = Timestamps {
        last_access: time,
        last_modification: time,
    };
    if let Err(error) = rustix::fs::utimensat(CWD, path, &times, AtFlags::SYMLINK_NOFOLLOW) {
        tracing::debug!(%error, "no time");
    }
}

/// The permissions new files do not get.
pub(crate) fn umask() -> u32 {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("Umask:"));
    line.and_then(|mask| u32::from_str_radix(mask.trim(), 8).ok())
        .unwrap_or(0o022)
}

/// Moves `path` into the folder `into`, under `name` or the next like it that is free.
pub(crate) fn settle(path: &Path, into: &Path, name: &OsStr, folder: bool) -> Result<PathBuf> {
    let mut number = 1;
    loop {
        let target = into.join(numbered(name, number, folder));
        match rename_new(path, &target) {
            Ok(()) => return Ok(target),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error.into()),
        }
    }
}

fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some file systems do not know how to leave others alone.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::OPNOTSUPP) => {
            // A second name for a file is never given in place of another.
            if fs::symlink_metadata(from)?.is_file() {
                match fs::hard_link(from, to) {
                    Ok(()) => return fs::remove_file(from),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(error);
                    }
                    Err(_) => {}
                }
            }
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        other => Ok(other?),
    }
}

/// `name`, `name (2)` and so on.
fn numbered(name: &OsStr, number: u64, folder: bool) -> std::ffi::OsString {
    if number == 1 {
        return name.to_owned();
    }
    let addition = format!(" ({number})");
    let path = Path::new(name);
    let format = crate::Format::of(name).map(|_| crate::format::stem(name));
    let stem = match (&format, path.file_stem()) {
        _ if folder => name,
        (Some(stem), _) => stem,
        (None, Some(stem)) => stem,
        (None, None) => name,
    };
    let mut result = stem.to_owned();
    let rest = &std::os::unix::ffi::OsStrExt::as_bytes(name)[stem.len()..];
    result.push(addition);
    result.push(<OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(rest));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_name_leads_out_of_the_folder() {
        let inside = |path: &str| super::inside(Path::new(path));
        assert_eq!(inside("a/./b"), Some("a/b".into()));
        assert_eq!(inside("/etc/passwd"), Some("etc/passwd".into()));
        assert_eq!(inside("a/../../b"), None);
        assert_eq!(inside("."), Some(PathBuf::new()));
    }

    #[test]
    fn links_are_made_whatever_another_program_left_there() {
        let folder = tempfile::tempdir().unwrap();
        let mut tree = Tree::new(folder.path()).unwrap();
        let root = tree.root().to_owned();
        fs::write(root.join("empty"), "").unwrap();
        fs::write(root.join("full"), "x").unwrap();
        symlink("elsewhere", root.join("other")).unwrap();
        let names = ["empty", "full", "other", "missing"];
        let links = names.map(|name| (name.into(), "target".into()));
        tree.link_later(links.to_vec()).unwrap();
        let mut taken: Vec<_> = tree.links.iter().map(|(path, _)| path.clone()).collect();
        taken.sort();
        assert_eq!(
            taken,
            ["empty", "missing", "other"].map(|name| root.join(name))
        );
    }

    #[test]
    fn folders_nobody_can_enter_are_opened() {
        let into = tempfile::tempdir().unwrap();
        let tree = Tree::new(into.path()).unwrap();
        let closed = tree.root().join("a/closed");
        fs::create_dir_all(closed.join("b")).unwrap();
        symlink("/", closed.join("root")).unwrap();
        fs::set_permissions(&closed, Permissions::from_mode(0o0)).unwrap();
        tree.open_folders().unwrap();
        let mode = fs::metadata(&closed).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        drop(tree);
        assert_eq!(fs::read_dir(into.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_number_goes_before_the_ending() {
        let numbered = |name: &str, folder| {
            let name = super::numbered(OsStr::new(name), 2, folder);
            name.into_string().unwrap()
        };
        assert_eq!(numbered("a.txt", false), "a (2).txt");
        assert_eq!(numbered("a.tar.gz", false), "a (2).tar.gz");
        assert_eq!(numbered("v1.2", true), "v1.2 (2)");
    }
}
