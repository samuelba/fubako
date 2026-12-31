//! Archives only other programs can read: `rar`, `iso`, `cab` and the like.
//!
//! `7z` reads most of them and `unar` reads `rar`, which many systems leave out of `7z`. They
//! unpack on their own, so what is in the archive is looked at before.

use std::collections::HashSet;
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use jiff::civil;
use jiff::tz::TimeZone;
use serde_json::Value;

use crate::pace::Pace;
use crate::tree::inside;
use crate::{Error, Item, Kind, Result, check_space};

const SEVEN: &[&str] = &["7z", "7zz"];
/// Older ones, such as p7zip, list a name with line breaks as if it were several items, so that
/// what they are about to unpack cannot be checked.
const SEVEN_SINCE: u32 = 21;
const LOOK_EVERY: Duration = Duration::from_millis(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Seven(&'static str),
    Unar,
}

fn installed(program: &str) -> bool {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&paths)
        .filter(|folder| folder.is_absolute())
        .any(|folder| folder.join(program).is_file())
}

fn is_rar(archive: &Path) -> bool {
    let extension = archive.extension().unwrap_or_default();
    ["rar", "cbr"]
        .iter()
        .any(|rar| extension.eq_ignore_ascii_case(rar))
}

/// Whether this `7z` is new enough. It tells its version first of all.
fn is_recent(program: &str) -> bool {
    let told = Command::new(program).stdin(Stdio::null()).output();
    told.is_ok_and(|told| {
        let text = String::from_utf8_lossy(&told.stdout).into_owned();
        major(&text).is_some_and(|major| major >= SEVEN_SINCE)
    })
}

/// 23 in `7-Zip (z) 23.01 (x64) : Copyright …`.
fn major(banner: &str) -> Option<u32> {
    let line = banner.lines().find(|line| line.starts_with("7-Zip"))?;
    let version = |word: &str| word.split_once('.')?.0.parse().ok();
    line.split(' ').skip(1).find_map(version)
}

/// The programs to try, the best first.
fn tools(archive: &Path, password: Option<&str>) -> Result<Vec<Tool>> {
    let usable = |program: &&&str| installed(program) && is_recent(program);
    let seven = SEVEN.iter().find(usable);
    let seven = seven.map(|program| Tool::Seven(program));
    let unar = (installed("unar") && installed("lsar")).then_some(Tool::Unar);
    let is_rar = is_rar(archive);
    // Only `7z` can be given a password without others on this computer seeing it.
    let tools: Vec<Tool> = if is_rar && password.is_none() {
        [unar, seven].into_iter().flatten().collect()
    } else {
        [seven, unar].into_iter().flatten().collect()
    };
    if tools.is_empty() {
        return Err(Error::NoTool(if is_rar { "unar" } else { "7zip" }));
    }
    Ok(tools)
}

pub(crate) fn list(archive: &Path, password: Option<&str>, pace: &Pace<'_>) -> Result<Vec<Item>> {
    first(archive, password, |tool| tool.list(archive, password, pace)).map(|(_, items)| items)
}

/// Unpacks into the empty folder `root`, and gives the links that are still to be made there.
pub(crate) fn extract(
    archive: &Path,
    root: &Path,
    password: Option<&str>,
    pace: &Pace<'_>,
) -> Result<Vec<(PathBuf, PathBuf)>> {
    let listed = first(archive, password, |tool| tool.list(archive, password, pace));
    let (tool, items) = listed?;
    check(&items)?;
    let sizes = items.iter().map(|item| item.size);
    check_space(root, sizes.fold(0, u64::saturating_add))?;
    let mut links = match tool.extract(archive, root, password, pace) {
        Err(Error::Damaged(complaint)) => refused_links(&complaint, &items)
            .ok_or_else(|| Error::Damaged(main_line(&complaint)))?,
        other => other.map(|()| Vec::new())?,
    };
    // A program may write where a link leads in its own way.
    links.extend(items.iter().filter_map(|item| match &item.kind {
        Kind::Link(target) if !target.as_os_str().is_empty() => {
            Some((inside(&item.path)?, target.clone()))
        }
        _ => None,
    }));
    Ok(links)
}

/// What the first program that knows the archive makes of it.
fn first<T>(
    archive: &Path,
    password: Option<&str>,
    run: impl Fn(Tool) -> Result<T>,
) -> Result<(Tool, T)> {
    let tools = tools(archive, password)?;
    let mut failed = None;
    for tool in &tools {
        match run(*tool) {
            Ok(result) => return Ok((*tool, result)),
            Err(Error::Damaged(complaint)) => {
                failed.get_or_insert(Error::Damaged(main_line(&complaint)));
            }
            Err(error @ Error::Unsupported(_)) => {
                failed.get_or_insert(error);
            }
            Err(error) => return Err(error),
        }
    }
    let error = failed.unwrap_or(Error::Empty);
    // Most likely the support for it is missing.
    if is_rar(archive) && !tools.contains(&Tool::Unar) {
        return Err(Error::NoTool("unar"));
    }
    Err(error)
}

/// Refuses names that lead out of the folder, also by way of a link in the archive.
fn check(items: &[Item]) -> Result<()> {
    let links: HashSet<PathBuf> = items
        .iter()
        .filter(|item| matches!(item.kind, Kind::Link(_)))
        .filter_map(|item| inside(&item.path))
        .collect();
    for item in items {
        let unsafe_ = || Error::Unsafe(item.path.display().to_string());
        let path = inside(&item.path).ok_or_else(unsafe_)?;
        if path.ancestors().skip(1).any(|above| links.contains(above)) {
            return Err(unsafe_());
        }
    }
    Ok(())
}

impl Tool {
    fn list(self, archive: &Path, password: Option<&str>, pace: &Pace<'_>) -> Result<Vec<Item>> {
        match self {
            Self::Seven(program) => {
                let mut command = seven(program, "l");
                command.args(["-slt", "-ba"]);
                command.arg("--").arg(absolute(archive)?);
                let text = run(&mut command, password, None, pace)?;
                Ok(seven_items(&text))
            }
            Self::Unar => {
                let mut command = Command::new("lsar");
                command.arg("-json");
                if let Some(password) = password {
                    command.args(["-password", password]);
                }
                let text = run(command.arg(absolute(archive)?), None, None, pace)?;
                unar_items(&text, password)
            }
        }
    }

    fn extract(
        self,
        archive: &Path,
        root: &Path,
        password: Option<&str>,
        pace: &Pace<'_>,
    ) -> Result<()> {
        match self {
            Self::Seven(program) => {
                let mut command = seven(program, "x");
                // It would take a `*` in the path of the folder for the name of the archive.
                command.current_dir(root);
                command.args(["-y", "-bso0", "-bsp1", "-o."]);
                let size = std::fs::metadata(archive)?.len();
                pace.expect(size);
                command.arg("--").arg(absolute(archive)?);
                run(&mut command, password, Some(size), pace)?;
            }
            Self::Unar => {
                let mut command = Command::new("unar");
                command.args(["-quiet", "-no-directory", "-force-overwrite"]);
                command.arg("-output-directory").arg(root);
                // The only way it takes one. Others on this computer could see it meanwhile.
                if let Some(password) = password {
                    command.args(["-password", password]);
                }
                run(command.arg(absolute(archive)?), None, None, pace)?;
            }
        }
        Ok(())
    }
}

fn seven(program: &str, what: &str) -> Command {
    let mut command = Command::new(program);
    // Without the second, a `*` in the name of the archive stands for all others beside it.
    command.args([what, "-spd"]);
    command
}

/// A path that cannot be taken for an option.
fn absolute(path: &Path) -> Result<PathBuf> {
    Ok(std::path::absolute(path)?)
}

/// Runs `command` to its end and gives what it wrote. With `size`, the percentages in there tell
/// how far it is. The password is written to it, where nobody else can see it.
fn run(
    command: &mut Command,
    password: Option<&str>,
    size: Option<u64>,
    pace: &Pace<'_>,
) -> Result<String> {
    let mut child = command
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take()
        && let Some(password) = password
    {
        // It may not ask, and be gone already.
        let _ = writeln!(stdin, "{password}");
    }
    let (Some(mut out), Some(mut errors)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(Error::Io(io::ErrorKind::BrokenPipe.into()));
    };
    let percent = AtomicU64::new(0);
    let (status, text, complaint) = std::thread::scope(|scope| {
        let text = scope.spawn(|| read(&mut out, &percent, size.is_some()));
        let complaint = scope.spawn(|| read(&mut errors, &AtomicU64::new(0), false));
        let status = wait(&mut child, || {
            if let Some(size) = size {
                let percent = percent.load(Ordering::Relaxed).min(100);
                pace.reach(
                    u64::try_from(u128::from(size) * u128::from(percent) / 100).unwrap_or(size),
                );
            }
            pace.check()
        });
        let text = text.join().unwrap_or_default();
        (status, text, complaint.join().unwrap_or_default())
    });
    let status = status?;
    if status.success() {
        return Ok(text);
    }
    let said = if complaint.trim().is_empty() {
        &text
    } else {
        &complaint
    };
    Err(complain(said, password))
}

/// Ends the program when `check` fails.
fn wait(
    child: &mut Child,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if let Err(error) = check() {
            child.kill()?;
            child.wait()?;
            return Err(error);
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// Reads all, or only the last percentage of what is a long line of them.
fn read(from: &mut impl Read, percent: &AtomicU64, only_percent: bool) -> String {
    let mut all = Vec::new();
    let mut buffer = [0; 4096];
    while let Ok(read @ 1..) = from.read(&mut buffer) {
        all.extend_from_slice(&buffer[..read]);
        if only_percent {
            if let Some(number) = last_percent(&all) {
                percent.store(number, Ordering::Relaxed);
            }
            let surplus = all.len().saturating_sub(4096);
            all.drain(..surplus);
        }
    }
    String::from_utf8_lossy(&all).into_owned()
}

fn last_percent(text: &[u8]) -> Option<u64> {
    let end = text.iter().rposition(|byte| *byte == b'%')?;
    let digits = text[..end].iter().rev();
    let count = digits.take_while(|byte| byte.is_ascii_digit()).count();
    std::str::from_utf8(&text[end - count..end])
        .ok()?
        .parse()
        .ok()
}

fn complain(text: &str, password: Option<&str>) -> Error {
    let lower = text.to_lowercase();
    if lower.contains("password") || lower.contains("break signaled") {
        return Error::Password {
            wrong: password.is_some(),
        };
    }
    if lower.contains("no space left") {
        return Error::NoSpace;
    }
    Error::Damaged(text.trim().to_owned())
}

/// The line that says most of what went wrong.
fn main_line(complaint: &str) -> String {
    let mut lines = complaint.lines().filter(|line| !line.trim().is_empty());
    let line = lines
        .clone()
        .find(|line| line.to_lowercase().contains("error") && !line.trim().ends_with(':'))
        .or_else(|| lines.next_back());
    line.unwrap_or("it cannot be read").trim().to_owned()
}

/// How `7z` tells of a link it did not make: version 23 the second way, later ones the first.
const REFUSED: [&str; 2] = [
    "ERROR: Dangerous link path was ignored : ",
    "ERROR: Dangerous symbolic link path was ignored : ",
];

/// The links `7z` did not make, with their targets, if that is all it complains about. It refuses
/// every link that leads upwards.
fn refused_links(complaint: &str, items: &[Item]) -> Option<Vec<(PathBuf, PathBuf)>> {
    let mut links = Vec::new();
    let lines = complaint.lines().map(str::trim_end);
    for line in lines.filter(|line| !line.is_empty()) {
        if let Some(refused) = REFUSED.iter().find_map(|start| line.strip_prefix(start)) {
            links.push(refused_link(refused, items)?);
        } else {
            // It counts them at the end.
            let (what, count) = line.split_once(" Errors: ")?;
            let counted = what == "Sub items" && count.parse() == Ok(links.len());
            if !counted && what != "Archives with" {
                return None;
            }
        }
    }
    (!links.is_empty()).then_some(links)
}

/// Reads `path : target`, where either may have a colon in it.
fn refused_link(refused: &str, items: &[Item]) -> Option<(PathBuf, PathBuf)> {
    items.iter().find_map(|item| {
        let Kind::Link(_) = item.kind else {
            return None;
        };
        let target = refused
            .strip_prefix(item.path.to_str()?)?
            .strip_prefix(" : ")?;
        Some((inside(&item.path)?, target.into()))
    })
}

/// Reads blocks of `Key = value` lines, one block for each item.
fn seven_items(text: &str) -> Vec<Item> {
    text.split("\n\n")
        .filter_map(|block| {
            let field = |name: &str| {
                block.lines().find_map(|line| {
                    let (key, value) = line.split_once(" =")?;
                    (key == name).then_some(value.trim_start_matches(' '))
                })
            };
            let attributes = field("Attributes").unwrap_or_default();
            let link = field("Symbolic Link").filter(|link| !link.is_empty());
            let is_link = attributes.split(' ').any(|word| word.starts_with('l'));
            let kind = if link.is_some() || is_link {
                Kind::Link(link.unwrap_or_default().into())
            } else if field("Folder") == Some("+") || attributes.starts_with('D') {
                Kind::Folder
            } else {
                Kind::File
            };
            Some(Item {
                path: field("Path")?.into(),
                kind,
                size: field("Size")
                    .and_then(|size| size.parse().ok())
                    .unwrap_or(0),
                modified: field("Modified").and_then(time),
                mode: None,
            })
        })
        .collect()
}

/// Reads `2026-12-30 18:24:35`, with or without a fraction.
fn time(text: &str) -> Option<SystemTime> {
    let text = text.get(..19)?;
    let time = civil::DateTime::strptime("%Y-%m-%d %H:%M:%S", text).ok()?;
    Some(time.to_zoned(TimeZone::system()).ok()?.timestamp().into())
}

fn unar_items(text: &str, password: Option<&str>) -> Result<Vec<Item>> {
    let damaged = || Error::Damaged("it cannot be listed".to_owned());
    let all: Value = serde_json::from_str(text).map_err(|_| damaged())?;
    let items = all["lsarContents"].as_array().ok_or_else(damaged)?;
    let secret = all["lsarProperties"]["XADIsEncrypted"].as_u64() == Some(1);
    if secret && password.is_none() {
        return Err(Error::Password { wrong: false });
    }
    let is = |item: &Value, name: &str| item[name].as_u64() == Some(1);
    Ok(items
        .iter()
        .filter_map(|item| {
            let kind = if is(item, "XADIsLink") {
                let target = item["XADLinkDestination"].as_str().unwrap_or_default();
                Kind::Link(target.into())
            } else if is(item, "XADIsDirectory") {
                Kind::Folder
            } else {
                Kind::File
            };
            Some(Item {
                path: item["XADFileName"].as_str()?.into(),
                kind,
                size: item["XADFileSize"].as_u64().unwrap_or(0),
                modified: item["XADLastModificationDate"].as_str().and_then(time),
                mode: None,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, kind: Kind) -> Item {
        Item {
            path: path.into(),
            kind,
            size: 0,
            modified: None,
            mode: None,
        }
    }

    #[test]
    fn nothing_is_unpacked_through_a_link() {
        let link = item("a", Kind::Link("/etc".into()));
        let through = [link.clone(), item("a/passwd", Kind::File)];
        assert!(matches!(check(&through), Err(Error::Unsafe(_))));
        assert!(check(&[link, item("ab", Kind::File)]).is_ok());
        assert!(check(&[item("../a", Kind::File)]).is_err());
    }

    #[test]
    fn the_last_percentage_counts() {
        assert_eq!(
            last_percent(b"  0%\x08\x08  4% 12 - a.txt\x08 57% 80"),
            Some(57)
        );
        assert_eq!(last_percent(b"nothing"), None);
        assert_eq!(last_percent(b"%"), None);
    }

    #[test]
    fn a_list_of_7z_is_read() {
        let text = "Path = a b.txt\nFolder = -\nSize = 6\nModified = 2026-12-30 18:24:35.02\n\
                    Attributes =  -rw-r--r--\n\nPath = c\nFolder = +\nSize = 0\n\n\
                    Path = d\nAttributes = A lrwxrwxrwx\n\n";
        let items = seven_items(text);
        assert_eq!(items.len(), 3);
        assert_eq!(
            (items[0].path.to_str(), items[0].size),
            (Some("a b.txt"), 6)
        );
        assert!(items[0].modified.is_some());
        assert_eq!(items[1].kind, Kind::Folder);
        assert!(matches!(items[2].kind, Kind::Link(_)));
    }

    #[test]
    fn a_list_of_unar_is_read() {
        let text = r#"{"lsarContents":[{"XADFileName":"a","XADFileSize":3},
            {"XADFileName":"b","XADIsDirectory":1},
            {"XADFileName":"c","XADIsLink":1,"XADLinkDestination":"a"}],
            "lsarProperties":{"XADIsEncrypted":1}}"#;
        let items = unar_items(text, Some("secret")).unwrap();
        assert_eq!(items[2].kind, Kind::Link("a".into()));
        assert_eq!(items[1].kind, Kind::Folder);
        let without = unar_items(text, None);
        assert!(matches!(without, Err(Error::Password { wrong: false })));
    }

    #[test]
    fn complaints_are_understood() {
        let wrong = complain("ERROR: Wrong password : a.txt", Some("x"));
        assert!(matches!(wrong, Error::Password { wrong: true }));
        let damaged = complain("\n\nERRORS:\nHeaders Error\n", None);
        let Error::Damaged(complaint) = damaged else {
            panic!("{damaged:?}");
        };
        assert_eq!(main_line(&complaint), "Headers Error");
        assert_eq!(refused_links(&complaint, &[]), None);
    }

    #[test]
    fn links_that_were_refused_are_known() {
        let link = |path: &str| Item {
            path: path.into(),
            kind: Kind::Link(PathBuf::new()),
            size: 0,
            modified: None,
            mode: None,
        };
        let items = [link("a"), link("b : c")];
        let refused = |text: &str| refused_links(text, &items);
        let one = "ERROR: Dangerous link path was ignored : a : ../x";
        let two = "ERROR: Dangerous symbolic link path was ignored : b : c : /y";
        let end = "Sub items Errors: 2\n\nArchives with Errors: 1\n\nSub items Errors: 2";
        assert_eq!(
            refused(&format!("\n{one}\n{two}\n\n{end}\n")),
            Some(vec![
                ("a".into(), "../x".into()),
                ("b : c".into(), "/y".into())
            ])
        );
        for more in ["ERROR: CRC Failed : c", "ERRORS:\nHeaders Error", end] {
            assert_eq!(refused(&format!("{one}\n{more}")), None, "{more}");
        }
        assert_eq!(refused("Sub items Errors: 0"), None);
    }

    #[test]
    fn the_version_is_read() {
        for (banner, version) in [
            ("\n7-Zip 23.01 (x64) : Copyright (c)", Some(23)),
            ("\n7-Zip (z) 21.07 (x64) : Copyright", Some(21)),
            ("\n7-Zip [64] 16.02 : Copyright (c)", Some(16)),
            ("something else 23.01", None),
        ] {
            assert_eq!(major(banner), version, "{banner}");
        }
    }
}
