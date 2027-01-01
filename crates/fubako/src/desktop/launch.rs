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
    windows(std::slice::from_ref(location))
}

/// Opens another window with a tab for each of `locations`.
pub fn windows(locations: &[Location]) -> std::io::Result<()> {
    let mut command = Command::new(exe()?);
    command.arg("--").args(locations.iter().map(Location::uri));
    spawn(command)
}

/// Starts `command` without waiting for it or giving it input, and reaps it once it ends. It gets
/// no pipes of Fubako's, which a reader would wait on, and a session of its own. Ctrl+C in the
/// terminal Fubako runs in leaves it be, and a shell it starts is not stopped for reading that
/// terminal.
pub fn spawn(command: Command) -> std::io::Result<()> {
    spawn_reading(command, Stdio::null())
}

/// As [`spawn`], with this `input`.
pub fn spawn_reading(mut command: Command, input: impl Into<Stdio>) -> std::io::Result<()> {
    command
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    in_own_session(&mut command);
    reap(command.spawn()?);
    Ok(())
}

#[allow(unsafe_code)]
fn in_own_session(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;

    // SAFETY: between fork and exec this only makes one system call, and allocates nothing.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()?;
            Ok(())
        });
    }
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

    #[test]
    fn a_program_gets_a_session_without_a_terminal() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("stat");
        let mut command = Command::new("cp");
        command.arg("/proc/self/stat").arg(&file);
        spawn(command).unwrap();

        let told = (0..500).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            std::fs::read_to_string(&file)
                .ok()
                .filter(|told| told.ends_with('\n'))
        });
        let told = told.expect("the program ran");
        let fields: Vec<&str> = told.split_whitespace().collect();
        let (process, session, terminal) = (fields[0], fields[5], fields[6]);
        assert_eq!(session, process);
        assert_eq!(terminal, "0");
    }
}
