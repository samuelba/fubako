//! `7z`.

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Seek};
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
use sevenz_rust2::{
    Archive, ArchiveEntry, ArchiveReader, ArchiveWriter, Error as SevenError, NtTime, Password,
    SourceReader,
};

use crate::format::{LONGEST_PATH, MEMORY};
use crate::make::text;
use crate::pace::Pace;
use crate::walk::{Content, Source};
use crate::{Error, Item, Kind, Result, Sink, check_space};

/// Files are compressed together up to this size, which makes small ones smaller. Each such
/// block has to be unpacked from its start.
const BLOCK: u64 = 256 << 20;
/// What one thread compresses at a time.
const CHUNK: u64 = 16 << 20;

const UNIX: u32 = 0x8000;
const FOLDER: u32 = 0x10;
const FILE: u32 = 0x20;
const LINK_TO: u32 = 0x400;

const FORMAT: u32 = 0o170_000;
const LINK: u32 = 0o120_000;

fn failed(error: SevenError) -> Error {
    match error {
        SevenError::Io(error, _) | SevenError::FileOpen(error, _) => error.into(),
        SevenError::PasswordRequired => Error::Password { wrong: false },
        SevenError::MaybeBadPassword(_) => Error::Password { wrong: true },
        SevenError::UnsupportedCompressionMethod(name) => Error::Unsupported(name),
        SevenError::Unsupported(what) => Error::Unsupported(what.into_owned()),
        SevenError::ExternalUnsupported => Error::Unsupported("external header".to_owned()),
        SevenError::MaxMemLimited { .. } => Error::Unsupported("needs too much memory".to_owned()),
        other => Error::Damaged(other.to_string()),
    }
}

/// Without the right password, encrypted data is merely damaged.
fn blame(error: Error, password: Option<&str>) -> Error {
    match error {
        Error::Damaged(_) | Error::Password { .. } => Error::Password {
            wrong: password.is_some(),
        },
        other => other,
    }
}

fn open<R: Read + Seek>(data: R, password: Option<&str>) -> Result<ArchiveReader<R>> {
    let key = password.map_or_else(Password::empty, Password::new);
    let memory = usize::try_from(MEMORY).unwrap_or(usize::MAX);
    ArchiveReader::new_with_memory_limit(data, key, memory).map_err(|error| {
        // The header may be encrypted too, which shows by the password being needed.
        let secret = password.is_some()
            && matches!(
                error,
                SevenError::MaybeBadPassword(_)
                    | SevenError::NextHeaderCrcMismatch
                    | SevenError::ChecksumVerificationFailed
            );
        let error = failed(error);
        if secret {
            blame(error, password)
        } else {
            error
        }
    })
}

pub(crate) fn list(data: impl Read + Seek, password: Option<&str>) -> Result<Vec<Item>> {
    let archive = open(BufReader::new(data), password)?;
    let entries = archive.archive().files.iter();
    Ok(entries.map(|entry| item(entry, PathBuf::new)).collect())
}

pub(crate) fn read(
    data: impl Read + Seek,
    password: Option<&str>,
    into: &Path,
    sink: &mut Sink<'_>,
) -> Result<()> {
    let mut archive = open(BufReader::new(data), password)?;
    let sizes = archive.archive().files.iter().map(|entry| entry.size);
    check_space(into, sizes.fold(0, u64::saturating_add))?;
    let secret = is_secret(archive.archive());
    let mut stopped = None;
    let result = archive.for_each_entries(|entry, data| {
        if entry.is_anti_item {
            return Ok(true);
        }
        let mut target = Vec::new();
        if is_link(entry) {
            data.take(LONGEST_PATH).read_to_end(&mut target)?;
        }
        let item = item(entry, || OsString::from_vec(target).into());
        sink(item, data).map_err(|error| {
            stopped = Some(error);
            SevenError::Other("stopped".into())
        })?;
        Ok(true)
    });
    let result = match stopped {
        Some(error) => Err(error),
        None => result.map_err(failed),
    };
    result.map_err(|error| {
        if secret {
            blame(error, password)
        } else {
            error
        }
    })
}

fn is_secret(archive: &Archive) -> bool {
    (0..archive.files.len()).any(|index| archive.is_file_encrypted(index))
}

fn mode(entry: &ArchiveEntry) -> Option<u32> {
    let known = entry.has_windows_attributes && entry.windows_attributes & UNIX != 0;
    known.then_some(entry.windows_attributes >> 16)
}

fn is_link(entry: &ArchiveEntry) -> bool {
    mode(entry).is_some_and(|mode| mode & FORMAT == LINK)
}

fn item(entry: &ArchiveEntry, target: impl FnOnce() -> PathBuf) -> Item {
    let mode = mode(entry);
    let kind = if is_link(entry) {
        Kind::Link(target())
    } else if entry.is_directory {
        Kind::Folder
    } else {
        match mode.map_or(0, |mode| mode & FORMAT) {
            0 | 0o100_000 => Kind::File,
            _ => Kind::Special,
        }
    };
    let modified = entry.has_last_modified_date.then(|| {
        let ticks = u64::from(entry.last_modified_date);
        let since = ticks.checked_sub(u64::from(NtTime::UNIX_EPOCH))?;
        SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(since.checked_mul(100)?))
    });
    Item {
        path: entry.name.clone().into(),
        kind,
        size: entry.size,
        modified: modified.flatten(),
        mode,
    }
}

pub(crate) fn write(
    out: &File,
    sources: &[Source],
    password: Option<&str>,
    pace: &Pace<'_>,
) -> Result<()> {
    let mut archive = ArchiveWriter::new(BufWriter::new(out)).map_err(failed)?;
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8));
    let threads = u32::try_from(threads).unwrap_or(1);
    let methods = password
        .map(|password| AesEncoderOptions::new(Password::new(password)).into())
        .into_iter()
        .chain([Lzma2Options::from_level_mt(5, threads, CHUNK).into()]);
    archive.set_content_methods(methods.collect());

    let mut block = Vec::new();
    let mut size = 0;
    for source in sources {
        let entry = entry(source)?;
        let content: Box<dyn Read + '_> = match &source.kind {
            Kind::Link(target) => Box::new(Cursor::new(text(target)?.as_bytes().to_vec())),
            _ if entry.has_stream => Box::new(Content::new(source, pace)),
            _ => {
                archive
                    .push_archive_entry(entry, None::<&[u8]>)
                    .map_err(failed)?;
                continue;
            }
        };
        if size > 0 && size + source.size > BLOCK {
            push(&mut archive, &mut block)?;
            size = 0;
        }
        size += source.size;
        block.push((entry, SourceReader::new(content)));
    }
    push(&mut archive, &mut block)?;
    archive.finish()?;
    Ok(())
}

type Packed<'a> = (ArchiveEntry, SourceReader<Box<dyn Read + 'a>>);

fn push(archive: &mut ArchiveWriter<BufWriter<&File>>, block: &mut Vec<Packed<'_>>) -> Result<()> {
    if block.is_empty() {
        return Ok(());
    }
    let (entries, readers) = block.drain(..).unzip();
    archive
        .push_archive_entries(entries, readers)
        .map_err(failed)?;
    Ok(())
}

fn entry(source: &Source) -> Result<ArchiveEntry> {
    let name = text(&source.name)?;
    let (format, flags) = match source.kind {
        Kind::Folder => (0o040_000, FOLDER),
        Kind::Link(_) => (LINK, LINK_TO),
        _ => (0o100_000, FILE),
    };
    let mut entry = if source.kind == Kind::Folder {
        ArchiveEntry::new_directory(name)
    } else {
        ArchiveEntry::new_file(name)
    };
    entry.has_stream = source.size > 0 || matches!(source.kind, Kind::Link(_));
    entry.has_windows_attributes = true;
    entry.windows_attributes = ((format | source.mode & 0o777) << 16) | UNIX | flags;
    if let Ok(time) = NtTime::try_from(source.modified) {
        entry.has_last_modified_date = true;
        entry.last_modified_date = time;
    }
    Ok(entry)
}
