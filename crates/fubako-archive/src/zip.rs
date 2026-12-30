//! `zip`.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, Write as _};
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use jiff::civil;
use jiff::tz::TimeZone;
use zip::read::ZipFile;
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{AesMode, DateTime, ExtraField, System, ZipArchive, ZipReadOptions, ZipWriter};

use crate::format::LONGEST_PATH;
use crate::make::text;
use crate::pace::Pace;
use crate::walk::{Content, Source};
use crate::{Error, Item, Kind, Result, Sink, check_space};

/// Files of this size need longer fields. A bit below 4 GiB, as they may grow when compressed.
const LARGE: u64 = 0xF000_0000;

const FORMAT: u32 = 0o170_000;
const LINK: u32 = 0o120_000;

fn failed(error: ZipError) -> Error {
    match error {
        ZipError::Io(error) => error.into(),
        ZipError::InvalidPassword => Error::Password { wrong: true },
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => {
            Error::Password { wrong: false }
        }
        ZipError::UnsupportedArchive(what) => Error::Unsupported(what.to_owned()),
        ZipError::CompressionMethodNotSupported(number) => {
            Error::Unsupported(format!("compression {number}"))
        }
        other => Error::Damaged(other.to_string()),
    }
}

pub(crate) fn list(data: impl Read + Seek) -> Result<Vec<Item>> {
    let mut archive = ZipArchive::new(BufReader::new(data)).map_err(failed)?;
    let mut items = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let file = archive.by_index_raw(index).map_err(failed)?;
        // Where a link leads may be encrypted, and is not needed for a list.
        let kind = kind(&file).unwrap_or_else(|| Kind::Link(PathBuf::new()));
        items.push(item(&file, kind));
    }
    Ok(items)
}

pub(crate) fn read(
    data: impl Read + Seek,
    password: Option<&str>,
    into: &Path,
    sink: &mut Sink<'_>,
) -> Result<()> {
    let mut archive = ZipArchive::new(BufReader::new(data)).map_err(failed)?;
    let size = archive.decompressed_size().unwrap_or(0);
    check_space(into, u64::try_from(size).unwrap_or(u64::MAX))?;
    for index in 0..archive.len() {
        let options = ZipReadOptions::new().password(password.map(str::as_bytes));
        let mut file = archive
            .by_index_with_options(index, options)
            .map_err(failed)?;
        let encrypted = file.encrypted();
        let kind = if let Some(kind) = kind(&file) {
            kind
        } else {
            let mut target = Vec::new();
            file.by_ref().take(LONGEST_PATH).read_to_end(&mut target)?;
            Kind::Link(OsString::from_vec(target).into())
        };
        let item = item(&file, kind);
        sink(item, &mut file).map_err(|error| match error {
            // The old encryption takes one wrong password of 256 for right.
            Error::Damaged(_) if encrypted => Error::Password { wrong: true },
            other => other,
        })?;
    }
    Ok(())
}

/// `None` is a link, which leads to what is in the file.
fn kind<R: Read>(file: &ZipFile<'_, R>) -> Option<Kind> {
    match file.unix_mode().map_or(0, |mode| mode & FORMAT) {
        LINK => None,
        _ if file.is_dir() => Some(Kind::Folder),
        // A regular file, or nothing is told.
        0 | 0o100_000 => Some(Kind::File),
        0o040_000 => Some(Kind::Folder),
        _ => Some(Kind::Special),
    }
}

fn item<R: Read>(file: &ZipFile<'_, R>, kind: Kind) -> Item {
    Item {
        path: path(file),
        kind,
        size: file.size(),
        modified: modified(file),
        // Without a system of its own the mode is made up from other flags.
        mode: file
            .unix_mode()
            .filter(|_| matches!(file.system(), System::Unix | System::OsDarwin)),
    }
}

fn path<R: Read>(file: &ZipFile<'_, R>) -> PathBuf {
    let raw = file.name_raw();
    // Many programs write UTF-8 without saying so.
    let name = match std::str::from_utf8(raw) {
        Ok(name) => name.to_owned(),
        Err(_) => match file.name() {
            Ok(name) => name.into_owned(),
            Err(_) => return OsString::from_vec(raw.to_vec()).into(),
        },
    };
    let windows = matches!(
        file.system(),
        System::Dos | System::WindowsNTFS | System::VFAT
    );
    // Some old programs for Windows separate folders their own way.
    if windows && !name.contains('/') {
        return name.replace('\\', "/").into();
    }
    name.into()
}

fn modified<R: Read>(file: &ZipFile<'_, R>) -> Option<SystemTime> {
    let exact = file.extra_data_fields().find_map(|field| match field {
        ExtraField::ExtendedTimestamp(times) => times.mod_time(),
        _ => None,
    });
    if let Some(seconds) = exact {
        // It is signed in truth, but nothing is that old.
        return SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds.into()));
    }
    let time = file.last_modified()?;
    let small = |number: u8| i8::try_from(number).ok();
    let time = civil::DateTime::new(
        i16::try_from(time.year()).ok()?,
        small(time.month())?,
        small(time.day())?,
        small(time.hour())?,
        small(time.minute())?,
        small(time.second())?,
        0,
    );
    let zoned = time.ok()?.to_zoned(TimeZone::system()).ok()?;
    Some(zoned.timestamp().into())
}

pub(crate) fn write(
    out: &File,
    sources: &[Source],
    password: Option<&str>,
    pace: &Pace<'_>,
) -> Result<()> {
    let mut zip = ZipWriter::new(BufWriter::new(out));
    for source in sources {
        let name = text(&source.name)?;
        let options = SimpleFileOptions::default()
            .system(System::Unix)
            .unix_permissions(source.mode & 0o777)
            .large_file(source.size >= LARGE)
            .last_modified_time(local(source.modified).unwrap_or_default());
        let since = source.modified.duration_since(SystemTime::UNIX_EPOCH);
        let seconds = since.ok().and_then(|it| u32::try_from(it.as_secs()).ok());
        let options = match password {
            Some(password) if source.kind != Kind::Folder => {
                options.with_aes_encryption(AesMode::Aes256, password)
            }
            _ => options,
        };
        let options = options
            .with_extended_timestamp(seconds, None, None)
            .map_err(failed)?;
        match &source.kind {
            Kind::Folder => zip.add_directory(name, options).map_err(failed)?,
            Kind::Link(target) => {
                let target = text(target)?;
                zip.add_symlink(name, target, options).map_err(failed)?;
            }
            _ => {
                zip.start_file(name, options).map_err(failed)?;
                io::copy(&mut Content::new(source, pace), &mut zip)?;
            }
        }
    }
    zip.finish().map_err(failed)?.flush()?;
    Ok(())
}

/// The time as a clock on the wall shows it, which is all this format knew at first.
fn local(time: SystemTime) -> Option<DateTime> {
    let time = jiff::Timestamp::try_from(time).ok()?;
    let time = time.to_zoned(TimeZone::system());
    let small = |number: i8| u8::try_from(number).ok();
    DateTime::from_date_and_time(
        u16::try_from(time.year()).ok()?,
        small(time.month())?,
        small(time.day())?,
        small(time.hour())?,
        small(time.minute())?,
        small(time.second())?,
    )
    .ok()
}
