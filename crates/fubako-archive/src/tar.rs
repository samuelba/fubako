//! `tar`, by itself or compressed.

use std::cell::Cell;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write as _};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use tar::{Archive, Builder, EntryType, Header};

use crate::format::{Codec, Encoder};
use crate::pace::Pace;
use crate::walk::{Content, Source};
use crate::{Error, Item, Kind, Result, Sink, unreadable};

pub(crate) fn read(data: impl Read, codec: Option<Codec>, sink: &mut Sink<'_>) -> Result<()> {
    let data: Box<dyn Read + '_> = match codec {
        Some(codec) => codec.reader(data)?,
        None => Box::new(io::BufReader::new(data)),
    };
    let left = Cell::new(MOST_BETWEEN);
    let mut archive = Archive::new(Limited { data, left: &left });
    for entry in archive.entries().map_err(unreadable)? {
        let mut entry = entry.map_err(unreadable)?;
        let header = entry.header();
        // What is left of its data is read on the way to the next.
        let stored = match header.entry_type() {
            EntryType::GNUSparse => header.entry_size()?,
            _ => entry.size(),
        };
        left.set(stored.saturating_add(MOST_BETWEEN));
        let leads = || -> Result<PathBuf> {
            let target = entry.link_name()?;
            let target = target.ok_or_else(|| Error::Damaged("a link to nowhere".to_owned()))?;
            Ok(target.into_owned())
        };
        let kind = match header.entry_type() {
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => Kind::File,
            EntryType::Directory => Kind::Folder,
            EntryType::Symlink => Kind::Link(leads()?),
            EntryType::Link => Kind::Same(leads()?),
            EntryType::XGlobalHeader => continue,
            _ => Kind::Special,
        };
        let modified = header.mtime().ok();
        let item = Item {
            path: entry.path()?.into_owned(),
            kind,
            size: entry.size(),
            modified: modified.and_then(|seconds| {
                SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
            }),
            mode: header.mode().ok(),
        };
        sink(item, &mut entry)?;
    }
    Ok(())
}

/// The most that may be between the data of two files: names, which are held in memory.
const MOST_BETWEEN: u64 = 1 << 20;

/// Reads no more than is `left`, so that a small archive cannot fill the memory with a name.
struct Limited<'a, R> {
    data: R,
    left: &'a Cell<u64>,
}

impl<R: Read> Read for Limited<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.data.read(buffer)?;
        let left = self.left.get().checked_sub(read as u64);
        self.left.set(left.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "a name in it has no end")
        })?);
        Ok(read)
    }
}

pub(crate) fn write(
    out: &File,
    sources: &[Source],
    codec: Option<Codec>,
    pace: &Pace<'_>,
) -> Result<()> {
    let out = BufWriter::new(out);
    let encoder = match codec {
        Some(codec) => codec.writer(out)?,
        None => Encoder::Plain(out),
    };
    let mut builder = Builder::new(encoder);
    for source in sources {
        let mut header = Header::new_gnu();
        header.set_mode(source.mode);
        let since = source.modified.duration_since(SystemTime::UNIX_EPOCH);
        header.set_mtime(since.map_or(0, |since| since.as_secs()));
        header.set_size(source.size);
        match &source.kind {
            Kind::Folder => {
                header.set_entry_type(EntryType::Directory);
                builder.append_data(&mut header, source.name.join(""), io::empty())?;
            }
            Kind::Link(target) => {
                header.set_entry_type(EntryType::Symlink);
                builder.append_link(&mut header, &source.name, target)?;
            }
            _ => {
                header.set_entry_type(EntryType::Regular);
                let content = Content::new(source, pace);
                builder.append_data(&mut header, &source.name, content)?;
            }
        }
    }
    builder.into_inner()?.finish()?.flush()?;
    Ok(())
}
