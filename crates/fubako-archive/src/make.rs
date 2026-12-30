//! Makes archives.

use std::ffi::OsStr;
use std::fs::{File, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use crate::format::{Codec, New};
use crate::pace::{Pace, Watch};
use crate::walk::{Source, walk};
use crate::{Error, Outcome, Result, seven, tar, tree, zip};

/// What the name of a new archive ends with.
pub fn extension(kind: New) -> &'static str {
    match kind {
        New::Zip => ".zip",
        New::Seven => ".7z",
        New::Tar(None) => ".tar",
        New::Tar(Some(Codec::Gzip)) => ".tar.gz",
        New::Tar(Some(Codec::Bzip2)) => ".tar.bz2",
        New::Tar(Some(Codec::Xz)) => ".tar.xz",
        New::Tar(Some(Codec::Zstd)) => ".tar.zst",
    }
}

/// Puts `files` into a new archive in the folder `into`. It is called `stem` with the ending of
/// its kind, or the next name like it that is free, and only appears once it is whole. A `tar`
/// cannot be encrypted.
pub fn compress(
    files: &[PathBuf],
    into: &Path,
    stem: &OsStr,
    kind: New,
    password: Option<&str>,
    watch: &mut dyn Watch,
) -> Result<Outcome> {
    let password = password.filter(|password| !password.is_empty());
    if password.is_some() && matches!(kind, New::Tar(_)) {
        return Err(Error::Unsupported("tar with a password".to_owned()));
    }
    let archive = tempfile::Builder::new()
        .prefix(".compressing-")
        .tempfile_in(into)?;
    let pace = Pace::new(watch);
    let make = || {
        let found = walk(files, archive.path(), &pace)?;
        if found.sources.is_empty() {
            return Err(Error::Empty);
        }
        pace.expect(found.sources.iter().map(|source| source.size).sum());
        write(archive.as_file(), &found.sources, kind, password, &pace)?;
        Ok(found.skipped)
    };
    let skipped = pace.outcome(make())?;
    let mode = 0o666 & !tree::umask();
    archive
        .as_file()
        .set_permissions(Permissions::from_mode(mode))?;
    let mut name = stem.to_owned();
    name.push(extension(kind));
    let path = tree::settle(archive.path(), into, &name, false)?;
    // It has another name now, so there is nothing left to remove.
    let _ = archive.into_temp_path().keep();
    Ok(Outcome { path, skipped })
}

fn write(
    out: &File,
    sources: &[Source],
    kind: New,
    password: Option<&str>,
    pace: &Pace<'_>,
) -> Result<()> {
    match kind {
        New::Zip => zip::write(out, sources, password, pace),
        New::Seven => seven::write(out, sources, password, pace),
        New::Tar(codec) => tar::write(out, sources, codec, pace),
    }
}

/// The name of a file as text, for archives that know no other names.
pub(crate) fn text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::Name(path.to_string_lossy().into_owned()))
}
