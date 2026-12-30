//! The thumbnailers of the system, for videos, documents and whatever else they know.
//!
//! They read files from anywhere with decoders in C, so they only run shut in: they see the
//! system's programs, the one file and a folder for the picture, and no network.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use super::{Picture, apart, draw};

/// The most memory each process of a thumbnailer gets, and the largest file it can write.
const MOST_MEMORY: u64 = 2 << 30;
const MOST_WRITTEN: u64 = 256 << 20;
/// Where things are for a thumbnailer.
const INSIDE: &str = "/tmp/fubako";

#[derive(Debug)]
pub struct Maker {
    /// The command line, with `%u`, `%i`, `%o` and `%s` in it.
    words: Vec<OsString>,
}

/// The thumbnailers by the kinds of files they are for.
#[derive(Debug, Default)]
pub struct Makers(HashMap<String, Arc<Maker>>);

impl Makers {
    /// Those described in these folders; an earlier one goes before a later.
    pub fn load(folders: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut makers = HashMap::new();
        if find("bwrap").is_none() || find("prlimit").is_none() {
            tracing::info!("without bwrap and prlimit there are only thumbnails of pictures");
            return Self(makers);
        }
        for folder in folders {
            let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
            let mut files: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
            files.retain(|path| path.extension() == Some(OsStr::new("thumbnailer")));
            files.sort_unstable();
            for (maker, kinds) in files.iter().filter_map(|path| read(path)) {
                let maker = Arc::new(maker);
                for kind in kinds {
                    makers.entry(kind).or_insert_with(|| Arc::clone(&maker));
                }
            }
        }
        Self(makers)
    }

    pub fn find(&self, content_type: &str) -> Option<&Maker> {
        self.0.get(content_type).map(AsRef::as_ref)
    }
}

/// A `.thumbnailer` file, if its program is installed.
fn read(path: &Path) -> Option<(Maker, Vec<String>)> {
    const GROUP: &str = "Thumbnailer Entry";
    let file = glib::KeyFile::new();
    file.load_from_file(path, glib::KeyFileFlags::NONE).ok()?;
    if let Ok(needed) = file.string(GROUP, "TryExec") {
        find(&*needed)?;
    }
    let line = file.string(GROUP, "Exec").ok()?;
    let mut words = glib::shell_parse_argv(&*line).ok()?;
    let program = words.first_mut()?;
    *program = find(&*program)?.into();
    let kinds = file.string(GROUP, "MimeType").ok()?;
    let kinds = kinds.split(';').filter(|kind| !kind.is_empty());
    Some((Maker { words }, kinds.map(str::to_owned).collect()))
}

/// The path of a program of the system. Others cannot be seen from where it runs.
fn find(program: impl AsRef<Path>) -> Option<PathBuf> {
    let path = Path::new("/usr/bin").join(program);
    (path.starts_with("/usr") && path.is_file()).then_some(path)
}

impl Maker {
    pub fn make(
        &self,
        path: &Path,
        side: u32,
        cancellable: &gio::Cancellable,
    ) -> Result<Picture, String> {
        if !path.metadata().is_ok_and(|status| status.is_file()) {
            return Err("it is no regular file".to_owned());
        }
        let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
        // Its name tells a thumbnailer nothing but, by its ending, what it is.
        let ending = path.extension().and_then(OsStr::to_str);
        let ending = ending.filter(|it| it.len() < 12 && it.chars().all(char::is_alphanumeric));
        let input = format!("{INSIDE}/file.{}", ending.unwrap_or("bin"));
        let output = format!("{INSIDE}/out/picture.png");
        let words = self.words.iter();
        let mut command = Command::new("/usr/bin/prlimit");
        command
            .args(["--core=0".to_owned(), format!("--data={MOST_MEMORY}")])
            .arg(format!("--fsize={MOST_WRITTEN}"))
            .arg("/usr/bin/bwrap");
        shut_in(&mut command);
        command
            .arg("--ro-bind")
            .arg(path)
            .arg(&input)
            .arg("--bind")
            .arg(folder.path())
            .arg(format!("{INSIDE}/out"))
            .arg("--")
            .args(words.map(|word| fill(word, &input, &output, side)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        apart::run(&mut command, cancellable)?;
        // What comes out is no more to be trusted than the file.
        let made = folder.path().join("picture.png");
        if made.is_symlink() {
            return Err("the thumbnailer made a link".to_owned());
        }
        draw::draw(&made, "image/png", side, cancellable)
    }
}

fn fill(word: &OsStr, input: &str, output: &str, side: u32) -> OsString {
    let Some(word) = word.to_str() else {
        return word.to_owned();
    };
    let mut filled = String::new();
    let mut letters = word.chars();
    while let Some(letter) = letters.next() {
        if letter != '%' {
            filled.push(letter);
            continue;
        }
        match letters.next() {
            Some('u') => {
                filled.push_str("file://");
                filled.push_str(input);
            }
            Some('i') => filled.push_str(input),
            Some('o') => filled.push_str(output),
            Some('s') => filled.push_str(&side.to_string()),
            Some('%') => filled.push('%'),
            _ => {}
        }
    }
    filled.into()
}

fn shut_in(command: &mut Command) {
    command
        .args(["--unshare-all", "--die-with-parent", "--new-session"])
        .args(["--clearenv", "--setenv", "PATH", "/usr/bin"])
        .args(["--setenv", "HOME", INSIDE])
        .args(["--setenv", "GIO_USE_VFS", "local"])
        .args(["--setenv", "LANG", "C.UTF-8"])
        .args(["--ro-bind", "/usr", "/usr"])
        .args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"])
        .args(["--dir", INSIDE, "--chdir", "/"]);
    for name in ["bin", "lib", "lib32", "lib64", "sbin"] {
        let path = Path::new("/").join(name);
        if let Ok(target) = path.read_link() {
            command.arg("--symlink").arg(target).arg(path);
        } else if path.is_dir() {
            command.arg("--ro-bind").arg(&path).arg(&path);
        }
    }
    for path in [
        "/etc/alternatives",
        "/etc/fonts",
        "/etc/ld.so.cache",
        "/var/cache/fontconfig",
    ] {
        command.args(["--ro-bind-try", path, path]);
    }
}
