//! Choosing files for another program, or for another Fubako, in a window of its own.
//!
//! That window is a process of its own too, as every window of Fubako is. It reads an [`Ask`] on
//! its input, and writes the [`Answer`] to its output once files are chosen, or nothing if not.

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::process::Stdio;
use std::sync::OnceLock;

use fubako_core::Location;
use fubako_core::sieve::Rule;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, Command};

use crate::desktop::launch;

/// The argument that makes a Fubako ask.
pub const CHOOSE: &str = "--choose";
/// Where the answer of this process goes.
static ANSWERS: OnceLock<File> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Ask {
    pub what: What,
    pub title: String,
    /// What the button says that ends it.
    pub accept: Option<String>,
    /// The folder to begin in, or a file to begin at, as an address.
    pub start: Option<String>,
    pub filters: Vec<Filter>,
    /// The filter to begin with.
    pub filter: usize,
    pub extras: Vec<Extra>,
    /// The window that asks, as the compositor knows it.
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    Files {
        several: bool,
    },
    Folders {
        several: bool,
    },
    /// Where to save a file, and under which name.
    Save {
        name: String,
    },
    /// The folder to save files with these names in.
    SaveAll {
        names: Vec<Vec<u8>>,
    },
}

impl Default for What {
    fn default() -> Self {
        Self::Files { several: false }
    }
}

/// Files of some kinds, that only these are shown of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    pub name: String,
    pub rules: Vec<Rule>,
}

/// Something else the program wants to know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extra {
    pub id: String,
    pub label: String,
    /// The answers, each with its id; none for a yes or no.
    pub options: Vec<(String, String)>,
    /// The id of the answer, `true` or `false` for a yes or no.
    pub chosen: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Answer {
    /// The addresses of the files.
    pub files: Vec<String>,
    pub filter: usize,
    /// The ids of the extras, each with that of its answer.
    pub extras: Vec<(String, String)>,
}

/// Opens a window that asks; `None` when nothing was chosen. Its launch is told by `token`.
/// When nobody waits for this any more, the window closes.
pub async fn ask(ask: &Ask, token: Option<String>) -> Result<Option<Answer>, String> {
    let mut command = Command::new(launch::exe().map_err(|error| failed(&error))?);
    command.arg(CHOOSE);
    for name in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        command.env_remove(name);
    }
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    ask_with(command, ask).await
}

fn failed(error: &dyn std::fmt::Display) -> String {
    format!("The window to choose files failed: {error}")
}

/// A window that has not answered yet. It closes when nobody waits for that any more.
struct Unanswered(Option<Child>);

impl Drop for Unanswered {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0
            && let Err(error) = child.start_kill()
        {
            tracing::debug!(%error, "the window is closed already");
        }
    }
}

async fn ask_with(mut command: Command, ask: &Ask) -> Result<Option<Answer>, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| failed(&error))?;
    let pipes = (child.stdin.take(), child.stdout.take());
    let mut window = Unanswered(Some(child));
    let (Some(mut input), Some(output)) = pipes else {
        return Err(failed(&"it has no pipes"));
    };
    let words = ron::to_string(ask).map_err(|error| failed(&error))?;
    let written = input.write_all(words.as_bytes()).await;
    // It reads to the end.
    drop(input);
    written.map_err(|error| failed(&error))?;
    let mut line = String::new();
    let read = BufReader::new(output).read_line(&mut line).await;
    read.map_err(|error| failed(&error))?;
    if line.is_empty() {
        let Some(child) = &mut window.0 else {
            return Ok(None);
        };
        let ended = child.wait().await.map_err(|error| failed(&error))?;
        return if ended.success() {
            Ok(None)
        } else {
            Err(failed(&ended))
        };
    }
    // What was begun in the window is still finished there, even if this process ends first.
    if let Some(mut child) = window.0.take() {
        tokio::spawn(async move { child.wait().await });
    }
    ron::from_str(&line)
        .map(Some)
        .map_err(|error| failed(&error))
}

/// Reads what this process is to ask. From then on only [`tell`] writes to who asked: programs
/// started from the window would keep the output open, and could write to it.
pub fn read() -> anyhow::Result<Ask> {
    let output = rustix::io::fcntl_dupfd_cloexec(std::io::stdout(), 3)?;
    rustix::stdio::dup2_stdout(std::io::stderr())?;
    let _ = ANSWERS.set(File::from(output));
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    parse(&text)
}

fn parse<T: DeserializeOwned>(text: &str) -> anyhow::Result<T> {
    Ok(ron::from_str(text)?)
}

/// Tells who asked. RON escapes line breaks, so this is one line.
pub fn tell(answer: &Answer) {
    let Some(mut output) = ANSWERS.get() else {
        return;
    };
    let told = ron::to_string(answer)
        .map_err(std::io::Error::other)
        .and_then(|line| output.write_all(format!("{line}\n").as_bytes()));
    if let Err(error) = told {
        tracing::error!(%error, "nobody was told what was chosen");
    }
}

impl Answer {
    /// The files, as places.
    pub fn places(&self) -> Vec<Location> {
        let files = self.files.iter();
        files.filter_map(|uri| Location::from_uri(uri)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[tokio::test]
    async fn an_answer_comes_back_or_none_or_what_went_wrong() {
        let answer = Answer {
            files: vec!["file:///a%0Ab".into()],
            filter: 1,
            extras: vec![("id\n".into(), "true".into())],
        };
        let line = ron::to_string(&answer).unwrap();
        assert!(!line.contains('\n'), "{line}");
        // It ends later than it answers, and that is not waited for.
        let script = format!("cat >/dev/null; printf '%s\\n' '{line}'; exec sleep 3 2>/dev/null");
        let ask = Ask::default();
        let asked = ask_with(shell(&script), &ask);
        let asked = tokio::time::timeout(std::time::Duration::from_secs(2), asked);
        assert_eq!(asked.await.unwrap(), Ok(Some(answer)));

        let cancelled = ask_with(shell("cat >/dev/null"), &ask).await;
        assert_eq!(cancelled, Ok(None));
        for script in ["cat >/dev/null; exit 3", "cat >/dev/null; echo nonsense"] {
            assert!(ask_with(shell(script), &ask).await.is_err());
        }
    }

    /// Whether what `script` leaves behind after some time in `file` is there.
    fn is_finished(file: &std::path::Path) -> bool {
        std::thread::sleep(std::time::Duration::from_millis(600));
        file.exists()
    }

    #[test]
    fn a_window_is_left_alone_once_it_answered_and_closed_before() {
        let folder = tempfile::tempdir().unwrap();
        for (answers, finishes) in [(true, true), (false, false)] {
            let file = folder.path().join(answers.to_string());
            let line = ron::to_string(&Answer::default()).unwrap();
            let line = if answers { line } else { String::new() };
            let script = format!(
                "cat >/dev/null; printf '{line}'; {} sleep 0.3; touch '{}'",
                if answers { "echo;" } else { "" },
                file.display()
            );
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let ask = Ask::default();
            let patience = std::time::Duration::from_millis(150);
            let asked =
                async { tokio::time::timeout(patience, ask_with(shell(&script), &ask)).await };
            assert_eq!(runtime.block_on(asked).is_ok(), answers);
            drop(runtime);
            assert_eq!(is_finished(&file), finishes, "{answers}");
        }
    }

    #[tokio::test]
    async fn what_is_asked_arrives_whole() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("asked");
        let ask = Ask {
            what: What::SaveAll {
                names: vec![b"a\xff".to_vec(), "ü\n".into()],
            },
            title: "Save “all”\\".into(),
            start: Some("file:///tmp".into()),
            filters: vec![Filter {
                name: "Pictures".into(),
                rules: vec![Rule::Name("*.png".into()), Rule::Kind("image/*".into())],
            }],
            ..Ask::default()
        };
        let command = shell(&format!("cat > '{}'", path.display()));
        assert_eq!(ask_with(command, &ask).await, Ok(None));
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(parse::<Ask>(&text).unwrap(), ask);
    }
}
