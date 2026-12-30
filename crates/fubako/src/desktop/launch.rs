//! Starting things: Fubako itself again for another window, and files in their programs.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use fubako_core::Location;

/// What Linux appends to the running binary's path once an update replaced the file.
const REPLACED: &str = " (deleted)";

/// The binary Fubako runs from. After an update this is the new one, at the path of the old.
pub fn exe() -> std::io::Result<PathBuf> {
    std::env::current_exe().map(|path| without_replaced(&path))
}

fn without_replaced(path: &Path) -> PathBuf {
    path.to_str()
        .and_then(|path| path.strip_suffix(REPLACED))
        .map_or_else(|| path.to_owned(), PathBuf::from)
}

/// Opens another window at `location`.
pub fn window(location: &Location) -> std::io::Result<()> {
    let mut command = Command::new(exe()?);
    command.arg("--").arg(location.uri());
    spawn(command)
}

/// Opens a file in the program the desktop has for it. Blocks for as long as that takes.
pub fn open(location: &Location) -> Result<(), String> {
    gio::AppInfo::launch_default_for_uri(&location.uri(), gio::AppLaunchContext::NONE)
        .map_err(|error| error.message().to_owned())
}

/// Starts `command` without waiting for it, and reaps it once it ends. It gets no pipes of
/// Fubako's, which a reader would wait on, and a process group of its own, so that Ctrl+C in the
/// terminal Fubako runs in leaves it be.
pub fn spawn(mut command: Command) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt as _;

    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    reap(command.spawn()?);
    Ok(())
}

/// Waits for `child` in the background, so that it leaves no zombie once it ends.
fn reap(mut child: Child) {
    std::thread::spawn(move || child.wait());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_binary_is_started_from_its_path() {
        for path in [
            "/home/me/.local/bin/fubako (deleted)",
            "/home/me/.local/bin/fubako",
        ] {
            let path = without_replaced(Path::new(path));
            assert_eq!(path, Path::new("/home/me/.local/bin/fubako"));
        }
    }

    #[test]
    fn a_program_that_is_not_there_is_told() {
        assert!(spawn(Command::new("/nonexistent/program")).is_err());
        assert!(spawn(Command::new("true")).is_ok());
    }
}
