//! The icons of `AppImages`: programs with all their files in a squashfs image at their end.

use std::fs::File;
use std::io::{BufReader, Read as _, Seek as _};
use std::path::{Component, Path, PathBuf};

use backhand::{FilesystemReader, InnerNode};

use super::{Picture, draw};

/// The kind of those with squashfs. The first ones, which hold an ISO image, are long gone.
pub const TYPE: &str = "application/vnd.appimage";
/// What a program for Linux starts with.
const ELF: [u8; 4] = *b"\x7fELF";
const ICON: &str = "/.DirIcon";
const MOST_LINKS: usize = 8;
/// The largest icon that is read, in bytes.
const MOST_ICON: u64 = 16 << 20;

/// Whether `file` is a program, and not a drawing. It is read from its start again after this.
pub fn is_program(file: &mut File) -> std::io::Result<bool> {
    let mut start = Vec::new();
    file.take(ELF.len() as u64).read_to_end(&mut start)?;
    file.rewind()?;
    Ok(start == ELF)
}

/// The icon in the `AppImage` `file`. One that is made for it can take any amount of memory or
/// time, so this is only for [`super::apart`].
pub fn icon(mut file: File, side: u32) -> Result<Picture, String> {
    let mut header = [0; 64];
    file.read_exact(&mut header)
        .map_err(|error| error.to_string())?;
    let start = end_of_program(&header).ok_or("the program has no end")?;
    let files = FilesystemReader::from_reader_with_offset(BufReader::new(file), start)
        .map_err(|error| error.to_string())?;
    let bytes = read_icon(&files)?;
    draw::decode(&bytes, side).or_else(|_| draw::drawing(&*bytes, side))
}

/// Where the program itself ends, which is after its table of sections.
fn end_of_program(header: &[u8; 64]) -> Option<u64> {
    let short = |at: usize| u64::from(u16::from_le_bytes([header[at], header[at + 1]]));
    let (table, size, count) = match header[4] {
        1 => {
            let table = header[32..36].try_into().ok()?;
            (u64::from(u32::from_le_bytes(table)), short(46), short(48))
        }
        2 => {
            let table = header[40..48].try_into().ok()?;
            (u64::from_le_bytes(table), short(58), short(60))
        }
        _ => return None,
    };
    table.checked_add(size * count)
}

fn read_icon(files: &FilesystemReader<'_>) -> Result<Vec<u8>, String> {
    let mut path = PathBuf::from(ICON);
    for _ in 0..MOST_LINKS {
        let node = files.files().find(|node| node.fullpath == path);
        match node.map(|node| &node.inner) {
            Some(InnerNode::File(file)) => {
                let mut bytes = Vec::new();
                let reader = files.file(file).reader();
                reader
                    .take(MOST_ICON)
                    .read_to_end(&mut bytes)
                    .map_err(|error| error.to_string())?;
                return Ok(bytes);
            }
            Some(InnerNode::Symlink(link)) => path = follow(&path, &link.link),
            _ => break,
        }
    }
    Err("it has no icon".to_owned())
}

/// Where a link at `path` leads, which is never out of the image.
fn follow(path: &Path, link: &Path) -> PathBuf {
    let mut target = path.parent().unwrap_or(path).to_owned();
    for part in link.components() {
        match part {
            Component::RootDir => target = PathBuf::from("/"),
            Component::ParentDir => {
                target.pop();
            }
            Component::Normal(name) => target.push(name),
            Component::CurDir | Component::Prefix(_) => {}
        }
    }
    target
}
