//! Work on files that could be made to do harm, in processes of its own. What is too much for
//! such a process ends it, and not the program.

use std::fs::File;
use std::io::Read as _;
use std::os::fd::AsFd as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gio::prelude::*;
use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};

use super::{Picture, appimage, draw};

/// The program's first argument when it is to draw what comes in, as [`draw_here`] does. The size
/// and the file for the picture follow.
pub const DRAW: &str = "--draw-apart";

/// After this long a process is stuck.
const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(5);
/// The most memory it takes to draw something.
const MOST_MEMORY: u64 = 1 << 30;

/// Has another process of this program draw what is in `file`, an SVG or an `AppImage`.
pub fn drawing(file: File, side: u32, cancellable: &gio::Cancellable) -> Result<Picture, String> {
    let output = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    let mut command = this_program(side, output.path());
    command
        .stdin(file)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    run(&mut command, cancellable)?;
    read(output.path(), side).ok_or_else(|| "the drawing did not come back whole".to_owned())
}

#[cfg(not(test))]
fn this_program(side: u32, output: &Path) -> Command {
    // Still there after an update has put another file in its place.
    let mut command = Command::new("/proc/self/exe");
    command.arg(DRAW).arg(side.to_string()).arg(output);
    command
}

#[cfg(test)]
fn this_program(side: u32, output: &Path) -> Command {
    let mut command = Command::new("/proc/self/exe");
    command
        .args([
            "--exact",
            "thumbs::apart::tests::the_other_process",
            "--ignored",
        ])
        .env("FUBAKO_SIDE", side.to_string())
        .env("FUBAKO_OUTPUT", output);
    command
}

/// Draws the SVG or the icon of the `AppImage` that comes in, no larger than `side`, into the file `output`. Only for a process
/// that does nothing else, as it is given little memory and time.
pub fn draw_here(side: u32, output: &Path) -> Result<(), String> {
    limit().map_err(|error| error.to_string())?;
    let picture = draw_input(side)?;
    let mut bytes = Vec::with_capacity(picture.pixels.len() + 8);
    bytes.extend(picture.width.to_le_bytes());
    bytes.extend(picture.height.to_le_bytes());
    bytes.extend(picture.pixels);
    std::fs::write(output, bytes).map_err(|error| error.to_string())
}

fn draw_input(side: u32) -> Result<Picture, String> {
    let input = std::io::stdin().as_fd().try_clone_to_owned();
    let mut input = File::from(input.map_err(|error| error.to_string())?);
    if appimage::is_program(&mut input).map_err(|error| error.to_string())? {
        appimage::icon(input, side)
    } else {
        draw::drawing(input, side)
    }
}

fn limit() -> rustix::io::Result<()> {
    let most = |value| Rlimit {
        current: Some(value),
        maximum: Some(value),
    };
    setrlimit(Resource::Data, most(MOST_MEMORY))?;
    setrlimit(Resource::Cpu, most(PATIENCE.as_secs()))?;
    // Its end is nothing to report as a crash.
    setrlimit(Resource::Core, most(0))?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable)
}

fn read(path: &Path, side: u32) -> Option<Picture> {
    let mut bytes = Vec::new();
    let most = u64::from(side) * u64::from(side) * 4 + 8;
    let file = File::open(path).ok()?;
    file.take(most + 1).read_to_end(&mut bytes).ok()?;
    let (width, rest) = bytes.split_first_chunk()?;
    let (height, pixels) = rest.split_first_chunk()?;
    let (width, height) = (u32::from_le_bytes(*width), u32::from_le_bytes(*height));
    let whole = u64::from(width) * u64::from(height) * 4 == pixels.len() as u64;
    (whole && width.max(height) <= side).then(|| Picture {
        width,
        height,
        pixels: pixels.to_vec(),
    })
}

/// Runs `command` to its end, unless that takes too long or nobody wants the result any more.
pub fn run(command: &mut Command, cancellable: &gio::Cancellable) -> Result<(), String> {
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let started = Instant::now();
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("the process failed: {status}")),
            Ok(None) if cancellable.is_cancelled() => break "it was cancelled".to_owned(),
            Ok(None) if started.elapsed() > PATIENCE => break "it took too long".to_owned(),
            Ok(None) => std::thread::sleep(PAUSE),
            Err(error) => break error.to_string(),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(ended)
}

#[cfg(test)]
mod tests {
    use std::io::{Seek as _, Write as _};

    use super::*;

    fn draw(svg: &[u8]) -> Result<Picture, String> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(svg).unwrap();
        file.rewind().unwrap();
        drawing(file, 64, &gio::Cancellable::new())
    }

    fn svg(content: &str) -> Vec<u8> {
        let space = "http://www.w3.org/2000/svg";
        format!(r#"<svg xmlns="{space}" width="20" height="10">{content}</svg>"#).into_bytes()
    }

    /// Not a test: what [`this_program`] runs in tests.
    #[test]
    #[ignore = "run by other tests"]
    fn the_other_process() {
        let Some(side) = std::env::var_os("FUBAKO_SIDE") else {
            return;
        };
        let side = side.to_str().unwrap().parse().unwrap();
        let output = std::env::var_os("FUBAKO_OUTPUT").unwrap();
        draw_here(side, Path::new(&output)).unwrap();
    }

    #[test]
    fn drawings_come_back() {
        let made = draw(&svg(r##"<rect width="20" height="10" fill="#0f0"/>"##)).unwrap();
        assert_eq!((made.width, made.height), (64, 32));
        assert_eq!(made.pixels[..4], [0, 255, 0, 255]);
        assert!(draw(b"no drawing").is_err());
    }

    #[test]
    fn a_drawing_nested_too_deeply_is_only_left_out() {
        let deep = format!("{}{}", "<g>".repeat(100_000), "</g>".repeat(100_000));
        assert!(draw(&svg(&deep)).is_err());
    }

    #[test]
    fn a_small_file_does_not_become_a_huge_drawing() {
        let mut file = tempfile::tempfile().unwrap();
        let mut gzip = Command::new("gzip")
            .stdin(Stdio::piped())
            .stdout(file.try_clone().unwrap())
            .spawn()
            .unwrap();
        let mut input = gzip.stdin.take().unwrap();
        input.write_all(&svg("")[..60]).unwrap();
        let spaces = vec![b' '; 1 << 20];
        for _ in 0..1100 {
            input.write_all(&spaces).unwrap();
        }
        drop(input);
        assert!(gzip.wait().unwrap().success());
        assert!(file.metadata().unwrap().len() < 2 << 20);
        file.rewind().unwrap();
        assert!(drawing(file, 64, &gio::Cancellable::new()).is_err());
    }
}
