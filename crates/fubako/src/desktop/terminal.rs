//! Opening a terminal in a folder, and programs in a terminal.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::launch;

/// Which terminal to use.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Terminal {
    /// The first that is installed, that of the desktop before others.
    #[default]
    Automatic,
    Known(Known),
    /// A command line, with `{dir}` for the folder.
    Custom(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Known {
    /// Opens a tab in the one there is.
    Dropshade,
    Cosmic,
    Ptyxis,
    Gnome,
    Konsole,
    Ghostty,
    Kitty,
    Alacritty,
    Wezterm,
}

/// What can keep a terminal from opening, in words to show.
pub type Result<T> = std::result::Result<T, String>;

impl Known {
    pub const ALL: [Self; 9] = [
        Self::Dropshade,
        Self::Cosmic,
        Self::Ptyxis,
        Self::Gnome,
        Self::Konsole,
        Self::Ghostty,
        Self::Kitty,
        Self::Alacritty,
        Self::Wezterm,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dropshade => "Dropshade",
            Self::Cosmic => "COSMIC Terminal",
            Self::Ptyxis => "Ptyxis",
            Self::Gnome => "GNOME Terminal",
            Self::Konsole => "Konsole",
            Self::Ghostty => "Ghostty",
            Self::Kitty => "Kitty",
            Self::Alacritty => "Alacritty",
            Self::Wezterm => "WezTerm",
        }
    }

    fn program(self) -> &'static str {
        match self {
            Self::Dropshade => "dropshade",
            Self::Cosmic => "cosmic-term",
            Self::Ptyxis => "ptyxis",
            Self::Gnome => "gnome-terminal",
            Self::Konsole => "konsole",
            Self::Ghostty => "ghostty",
            Self::Kitty => "kitty",
            Self::Alacritty => "alacritty",
            Self::Wezterm => "wezterm",
        }
    }

    pub fn is_installed(self) -> bool {
        find(self.program()).is_some()
    }

    /// The desktop it comes with, as in `XDG_CURRENT_DESKTOP`.
    fn desktop(self) -> Option<&'static str> {
        match self {
            Self::Cosmic => Some("COSMIC"),
            Self::Ptyxis | Self::Gnome => Some("GNOME"),
            Self::Konsole => Some("KDE"),
            _ => None,
        }
    }

    /// What it is told to start in `folder`.
    fn arguments(self, folder: &Path) -> Vec<OsString> {
        let joined = |option: &str| {
            let mut argument = OsString::from(option);
            argument.push(folder);
            vec![argument]
        };
        let apart = |options: &[&str]| {
            let options = options.iter().map(OsString::from);
            options.chain([folder.into()]).collect()
        };
        match self {
            Self::Dropshade => apart(&["new-tab", "--cwd"]),
            Self::Cosmic | Self::Alacritty => apart(&["--working-directory"]),
            Self::Ptyxis => {
                let mut arguments = vec!["--new-window".into()];
                arguments.extend(joined("--working-directory="));
                arguments
            }
            Self::Gnome | Self::Ghostty => joined("--working-directory="),
            Self::Konsole => apart(&["--workdir"]),
            Self::Kitty => apart(&["--directory"]),
            Self::Wezterm => apart(&["start", "--cwd"]),
        }
    }

    /// What comes before a program to run in it, if it can do that.
    fn before_program(self, folder: &Path) -> Option<Vec<OsString>> {
        let mut arguments = match self {
            // Without this the tab is gone before anyone has read what it says.
            Self::Dropshade => {
                let mut arguments = self.arguments(folder);
                arguments.extend(["--hold".into(), "--show".into()]);
                arguments
            }
            Self::Ptyxis => {
                let mut directory = OsString::from("--working-directory=");
                directory.push(folder);
                vec![directory]
            }
            Self::Cosmic => return None,
            _ => self.arguments(folder),
        };
        let separator = match self {
            Self::Konsole | Self::Ghostty | Self::Alacritty => Some("-e"),
            Self::Kitty => None,
            _ => Some("--"),
        };
        arguments.extend(separator.map(OsString::from));
        Some(arguments)
    }
}

/// The path of an installed program.
fn find(program: impl AsRef<Path>) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(&program))
        .find(|path| {
            let status = path.metadata();
            status.is_ok_and(|it| it.is_file() && it.permissions().mode() & 0o111 != 0)
        })
}

/// The installed ones, best first: Dropshade, those of this desktop, then the others.
fn installed(desktop: &str) -> impl Iterator<Item = Known> {
    let mut order = Known::ALL;
    let is_here = |known: Known| known.desktop().is_some_and(|own| desktop.contains(own));
    order.sort_by_key(|known| match known {
        Known::Dropshade => 0,
        known if is_here(*known) => 1,
        known if known.desktop().is_none() => 2,
        _ => 3,
    });
    order.into_iter().filter(|known| known.is_installed())
}

fn desktop() -> String {
    std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
}

impl Terminal {
    /// Opens it in `folder`, with a `token` to come to the front.
    pub fn open(&self, folder: &Path, token: Option<&str>) -> Result<()> {
        let (program, arguments) = match self {
            Self::Automatic => {
                let known = installed(&desktop()).next();
                let known = known.ok_or("no terminal was found")?;
                (known.program().into(), known.arguments(folder))
            }
            Self::Known(known) => (known.program().into(), known.arguments(folder)),
            Self::Custom(line) => {
                let files = Words { folder, files: &[] };
                files.fill(line)?
            }
        };
        start(&program, arguments, folder, token)
    }

    /// Runs `program` in it. One that cannot do that leaves it to the next installed.
    pub fn run(&self, program: &Path, folder: &Path, token: Option<&str>) -> Result<()> {
        let chosen = match self {
            Self::Known(known) => Some(*known),
            _ => None,
        };
        let (known, mut arguments) = chosen
            .into_iter()
            .chain(installed(&desktop()))
            .find_map(|known| Some((known, known.before_program(folder)?)))
            .ok_or("no terminal was found")?;
        arguments.push(program.into());
        start(known.program().as_ref(), arguments, folder, token)
    }
}

/// Starts a program in `folder`. One without a path is looked up as an installed one, and never
/// in the folder: that may hold a file of the same name.
pub fn start(
    program: &std::ffi::OsStr,
    arguments: Vec<OsString>,
    folder: &Path,
    token: Option<&str>,
) -> Result<()> {
    let name = program.to_string_lossy();
    let path = Path::new(program);
    let found = if path.is_absolute() {
        path.to_owned()
    } else if path.components().count() > 1 {
        return Err(format!("“{name}” needs its whole path"));
    } else {
        find(path).ok_or_else(|| format!("“{name}” is not installed"))?
    };
    let mut command = Command::new(found);
    command.args(arguments).current_dir(folder);
    for name in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        match token {
            Some(token) => command.env(name, token),
            None => command.env_remove(name),
        };
    }
    launch::spawn(command).map_err(|error| format!("“{name}” did not start: {error}"))
}

/// What stands for the words in braces of a command line.
#[derive(Debug, Clone, Copy)]
pub struct Words<'a> {
    pub folder: &'a Path,
    pub files: &'a [PathBuf],
}

impl Words<'_> {
    /// Splits a command line into a program and its arguments, as a shell would, and then puts
    /// the paths in. No shell sees them, unless the command is one; a path must not be part of
    /// what that runs, so such a line is refused.
    pub fn fill(self, line: &str) -> Result<(OsString, Vec<OsString>)> {
        let words = glib::shell_parse_argv(line)
            .map_err(|error| format!("“{line}” is no command: {}", error.message()))?;
        if let Some(word) = words.iter().enumerate().find_map(|(index, word)| {
            let word = word.to_str()?;
            let in_code = is_code(word) || is_shell_code(&words[..index]);
            (has_path(word) && in_code).then_some(word)
        }) {
            return Err(format!(
                "“{word}” would run names of files as commands. Write “$1” there and the path \
                 after it, as in sh -c 'cat \"$1\"' sh {{file}}"
            ));
        }
        if self.files.is_empty()
            && words
                .iter()
                .any(|word| word.to_string_lossy().contains("{file}"))
        {
            return Err("it needs a selected file".to_owned());
        }
        let mut filled = Vec::new();
        for word in words {
            if word == "{files}" {
                filled.extend(self.files.iter().map(OsString::from));
            } else {
                filled.push(self.replaced(&word));
            }
        }
        let mut filled = filled.into_iter();
        let program = filled.next().ok_or("the command is empty")?;
        Ok((program, filled.collect()))
    }

    fn replaced(self, word: &std::ffi::OsStr) -> OsString {
        let Some(mut rest) = word.to_str() else {
            return word.to_owned();
        };
        let mut filled = OsString::new();
        while let Some(start) = rest.find('{') {
            let (before, from) = rest.split_at(start);
            filled.push(before);
            if let Some(after) = from.strip_prefix("{dir}") {
                filled.push(self.folder);
                rest = after;
            } else if let Some(after) = from.strip_prefix("{file}") {
                if let Some(file) = self.files.first() {
                    filled.push(file);
                }
                rest = after;
            } else {
                filled.push("{");
                rest = &from[1..];
            }
        }
        filled.push(rest);
        filled
    }
}

fn has_path(word: &str) -> bool {
    ["{dir}", "{file}", "{files}"]
        .iter()
        .any(|path| word.contains(path))
}

/// True for several words in one, as programs take them that hand them to a shell.
fn is_code(word: &str) -> bool {
    word.contains(|c: char| c.is_whitespace() || "|&;<>()$`\\\"'".contains(c))
}

/// True if a shell takes the word after `words` for commands, as after `bash -lc` or `sh -c --`.
fn is_shell_code(words: &[OsString]) -> bool {
    const SHELLS: [&str; 9] = [
        "ash", "bash", "csh", "dash", "fish", "ksh", "sh", "tcsh", "zsh",
    ];
    let is_code = |word: &OsString| {
        let word = word.to_string_lossy();
        word == "--command" || !word.starts_with("--") && word.contains('c')
    };
    let is_shell = |word: &OsString| {
        let name = Path::new(word).file_name().unwrap_or_default();
        SHELLS.iter().any(|shell| name == *shell)
    };
    let is_option = |word: &OsString| word.to_string_lossy().starts_with(['-', '+']);
    // As `pipefail` in `bash -c -o pipefail`.
    let is_named = |index: usize| {
        let before = index.checked_sub(1).map(|index| &words[index]);
        before.is_some_and(|word| is_option(word) && word.to_string_lossy().ends_with(['o', 'O']))
    };
    let options = (0..words.len())
        .rev()
        .take_while(|index| is_option(&words[*index]) || is_named(*index));
    options.map(|index| &words[index]).any(is_code) && words.iter().any(is_shell)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(line: &str) -> Result<Vec<String>> {
        let files = ["/a b/$(reboot).txt", "/a b/{dir}"].map(PathBuf::from);
        let words = Words {
            folder: Path::new("/a b"),
            files: &files,
        };
        let (program, arguments) = words.fill(line)?;
        let all = std::iter::once(program).chain(arguments);
        Ok(all.map(|word| word.into_string().unwrap()).collect())
    }

    #[test]
    fn a_command_line_is_split_before_paths_go_in() {
        assert_eq!(
            fill("term --cwd={dir} -t 'my {x} title'"),
            Ok(vec![
                "term".into(),
                "--cwd=/a b".into(),
                "-t".into(),
                "my {x} title".into()
            ])
        );
        assert_eq!(
            fill("tool {files}"),
            Ok(vec![
                "tool".into(),
                "/a b/$(reboot).txt".into(),
                "/a b/{dir}".into()
            ])
        );
        assert_eq!(
            fill("tool x{file}"),
            Ok(vec!["tool".into(), "x/a b/$(reboot).txt".into()])
        );
        assert!(fill("tool 'open").is_err());
        assert!(fill("").is_err());
    }

    #[test]
    fn names_never_become_commands() {
        for line in [
            "sh -c 'cat {file}'",
            "bash -lc {file}",
            "sh -ce {file}",
            "sh -c -- {file}",
            "sh -c -e {file}",
            "bash -c -o pipefail {file}",
            "bash -c +O extglob {file}",
            "sh -o errexit -c {file}",
            "/usr/bin/env zsh -c {files}",
            "fish --command {dir}",
            "xterm -e 'vim {file}'",
            "tool \"$({file})\"",
        ] {
            let refused = fill(line).unwrap_err();
            assert!(refused.contains("$1"), "{line}: {refused}");
        }
        let safe = fill("sh -c 'cat \"$1\"' sh {file}").unwrap();
        assert_eq!(safe.last().unwrap(), "/a b/$(reboot).txt");
        assert!(fill("tar -c {files}").is_ok());
        let nothing = Words {
            folder: Path::new("/"),
            files: &[],
        };
        assert!(nothing.fill("tool {file}").is_err());
        assert!(nothing.fill("tool {dir}").is_ok());
    }

    #[test]
    fn programs_are_not_looked_for_in_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let start = |program: &str| start(program.as_ref(), Vec::new(), folder.path(), None);
        std::fs::copy("/usr/bin/true", folder.path().join("planted")).unwrap();
        assert!(start("planted").unwrap_err().contains("not installed"));
        assert!(start("./planted").unwrap_err().contains("whole path"));
        assert_eq!(start("true"), Ok(()));
    }

    #[test]
    fn every_known_terminal_is_told_the_folder() {
        let folder = Path::new("/srv/x y");
        for known in Known::ALL {
            let arguments = known.arguments(folder);
            let last = arguments.last().unwrap().to_str().unwrap();
            assert!(last.ends_with("/srv/x y"), "{known:?}: {arguments:?}");
        }
        let dropshade = Known::Dropshade.arguments(folder);
        assert_eq!(dropshade, ["new-tab", "--cwd", "/srv/x y"]);
    }

    #[test]
    fn a_missing_terminal_is_told() {
        let custom = Terminal::Custom("/nonexistent/term {dir}".to_owned());
        let error = custom.open(Path::new("/"), None).unwrap_err();
        assert!(error.contains("/nonexistent/term"), "{error}");
        let quiet = Terminal::Custom("true {dir}".to_owned());
        assert_eq!(quiet.open(Path::new("/"), None), Ok(()));
    }

    #[test]
    fn settings_name_the_terminal() {
        let text = ron::ser::to_string(&Terminal::Known(Known::Cosmic)).unwrap();
        assert_eq!(text, "Known(Cosmic)");
        let custom: Terminal = ron::from_str("Custom(\"foot -D {dir}\")").unwrap();
        assert_eq!(custom, Terminal::Custom("foot -D {dir}".to_owned()));
    }
}
