//! Which kinds of archives there are, and how they are told apart by their names.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufReader, Read, Write};
use std::num::NonZero;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};

use bzip2::read::MultiBzDecoder;
use bzip2::write::BzEncoder;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use lzma_rust2::{XzOptions, XzReader, XzWriter};

/// The most memory unpacking may take, in KiB. The strongest setting of `xz` needs 65 MiB.
pub(crate) const MEMORY: u32 = 2 * 1024 * 1024;

/// The longest path a link may lead to, as the system has it.
pub(crate) const LONGEST_PATH: u64 = 4096;

/// How a stream is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    Gzip,
    Bzip2,
    Xz,
    Zstd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Zip,
    Seven,
    Tar(Option<Codec>),
    /// One compressed file.
    Single(Codec),
    /// Read by an installed program.
    Foreign,
}

/// What can be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum New {
    Zip,
    Seven,
    Tar(Option<Codec>),
}

const ENDINGS: &[(&str, Format)] = &[
    // The longer ones first, so that `.tar.gz` is not taken for `.gz`.
    (".tar.gz", Format::Tar(Some(Codec::Gzip))),
    (".tar.bz2", Format::Tar(Some(Codec::Bzip2))),
    (".tar.xz", Format::Tar(Some(Codec::Xz))),
    (".tar.zst", Format::Tar(Some(Codec::Zstd))),
    (".tgz", Format::Tar(Some(Codec::Gzip))),
    (".tbz", Format::Tar(Some(Codec::Bzip2))),
    (".tbz2", Format::Tar(Some(Codec::Bzip2))),
    (".txz", Format::Tar(Some(Codec::Xz))),
    (".tzst", Format::Tar(Some(Codec::Zstd))),
    (".tar", Format::Tar(None)),
    (".zip", Format::Zip),
    (".jar", Format::Zip),
    (".apk", Format::Zip),
    (".cbz", Format::Zip),
    (".7z", Format::Seven),
    (".cb7", Format::Seven),
    (".gz", Format::Single(Codec::Gzip)),
    (".bz2", Format::Single(Codec::Bzip2)),
    (".xz", Format::Single(Codec::Xz)),
    (".zst", Format::Single(Codec::Zstd)),
    (".rar", Format::Foreign),
    (".cbr", Format::Foreign),
    (".iso", Format::Foreign),
    (".cab", Format::Foreign),
    (".deb", Format::Foreign),
    (".rpm", Format::Foreign),
    (".dmg", Format::Foreign),
    (".arj", Format::Foreign),
    (".lzh", Format::Foreign),
    (".lha", Format::Foreign),
    (".cpio", Format::Foreign),
    (".wim", Format::Foreign),
];

impl Format {
    /// The kind of archive a file with this name is.
    pub fn of(name: &OsStr) -> Option<Self> {
        ending(name).map(|(_, format)| format)
    }
}

fn ending(name: &OsStr) -> Option<(usize, Format)> {
    let name = name.as_bytes();
    ENDINGS.iter().find_map(|(ending, format)| {
        let length = name.len().checked_sub(ending.len())?;
        let fits = length > 0 && name[length..].eq_ignore_ascii_case(ending.as_bytes());
        fits.then_some((length, *format))
    })
}

/// The name of an archive without what tells its kind.
pub fn stem(name: &OsStr) -> OsString {
    let length = ending(name).map_or(name.len(), |(length, _)| length);
    OsString::from_vec(name.as_bytes()[..length].to_vec())
}

impl Codec {
    pub(crate) fn reader<'a>(self, data: impl Read + 'a) -> io::Result<Box<dyn Read + 'a>> {
        let data = BufReader::with_capacity(1 << 17, data);
        Ok(match self {
            Self::Gzip => Box::new(MultiGzDecoder::new(data)),
            Self::Bzip2 => Box::new(MultiBzDecoder::new(data)),
            Self::Xz => Box::new(XzReader::new_mem_limit(data, true, MEMORY)),
            Self::Zstd => {
                let mut decoder = zstd::Decoder::with_buffer(data)?;
                // Also what `zstd --long=31` made.
                decoder.window_log_max(31)?;
                Box::new(decoder)
            }
        })
    }

    pub(crate) fn writer<W: Write>(self, out: W) -> io::Result<Encoder<W>> {
        Ok(match self {
            Self::Gzip => Encoder::Gzip(GzEncoder::new(out, flate2::Compression::default())),
            Self::Bzip2 => Encoder::Bzip2(BzEncoder::new(out, bzip2::Compression::default())),
            Self::Xz => Encoder::Xz(Box::new(XzWriter::new(out, XzOptions::with_preset(6))?)),
            Self::Zstd => {
                let mut encoder = zstd::Encoder::new(out, zstd::DEFAULT_COMPRESSION_LEVEL)?;
                let threads = std::thread::available_parallelism().map_or(1, NonZero::get);
                encoder.multithread(u32::try_from(threads.min(8)).unwrap_or(1))?;
                Encoder::Zstd(encoder)
            }
        })
    }
}

/// Compresses what is written to it. It has to be finished.
pub(crate) enum Encoder<W: Write> {
    Plain(W),
    Gzip(GzEncoder<W>),
    Bzip2(BzEncoder<W>),
    Xz(Box<XzWriter<W>>),
    Zstd(zstd::Encoder<'static, W>),
}

impl<W: Write> Encoder<W> {
    pub fn finish(self) -> io::Result<W> {
        match self {
            Self::Plain(out) => Ok(out),
            Self::Gzip(encoder) => encoder.finish(),
            Self::Bzip2(encoder) => encoder.finish(),
            Self::Xz(encoder) => encoder.finish(),
            Self::Zstd(encoder) => encoder.finish(),
        }
    }

    fn inner(&mut self) -> &mut dyn Write {
        match self {
            Self::Plain(out) => out,
            Self::Gzip(encoder) => encoder,
            Self::Bzip2(encoder) => encoder,
            Self::Xz(encoder) => encoder,
            Self::Zstd(encoder) => encoder,
        }
    }
}

impl<W: Write> Write for Encoder<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.inner().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner().flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_the_kind() {
        let of = |name: &str| Format::of(OsStr::new(name));
        assert_eq!(of("a.zip"), Some(Format::Zip));
        assert_eq!(of("a.TAR.GZ"), Some(Format::Tar(Some(Codec::Gzip))));
        assert_eq!(of("a.txt.gz"), Some(Format::Single(Codec::Gzip)));
        assert_eq!(of("a.rar"), Some(Format::Foreign));
        assert_eq!(of("a.txt"), None);
        assert_eq!(of(".zip"), None, "a hidden file, not an archive");
        assert_eq!(of("zip"), None);
    }

    #[test]
    fn a_stem_loses_the_whole_ending() {
        let stem = |name: &str| stem(OsStr::new(name)).into_string().unwrap();
        assert_eq!(stem("photos 2026.tar.zst"), "photos 2026");
        assert_eq!(stem("notes.txt.xz"), "notes.txt");
        assert_eq!(stem("v1.2.zip"), "v1.2");
        assert_eq!(stem("other"), "other");
    }
}
