//! The dialogs in which other programs have files opened and saved, for the desktop's portal.
//!
//! A program asks the portal, and the portal asks the backend that is set for its file chooser.
//! The bus starts Fubako for that, which opens a window for each question and ends again soon
//! after the last.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fubako_core::Location;
use fubako_core::sieve::Rule;
use tokio::sync::Notify;
use zbus::object_server::ObjectServer;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use crate::chooser::{self, Answer, Ask, Extra, Filter, What};

pub const NAME: &str = "org.freedesktop.impl.portal.desktop.fubako";
const PATH: &str = "/org/freedesktop/portal/desktop";
/// How long to wait for another question.
const IDLE: Duration = Duration::from_secs(10);
/// How long a question takes at most that was sent just before the name was given up.
const LAST_CALLS: Duration = Duration::from_millis(500);
/// More questions at once are a mistake.
const MOST: usize = 20;
/// The longest text, in bytes, and the most of anything a program has a use for.
const LONGEST: usize = 4096;
const MOST_OPTIONS: usize = 1000;
const MOST_FILES: usize = 5000;

type Options = HashMap<String, OwnedVariant>;
/// A name and rules, of which each is for the name of a file (0) or its MIME type (1).
type RawFilter = (String, Vec<(u32, String)>);
/// An id, a label, the options with their ids and labels, and the id of the one chosen.
type RawChoice = (String, String, Vec<(String, String)>, String);

/// What the portal is told: it is done, the user did not want it, or it went wrong.
const DONE: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

#[derive(Default)]
struct Busy {
    questions: AtomicUsize,
    changed: Notify,
}

/// A question that is open.
struct Open(Arc<Busy>);

impl Open {
    fn new(busy: &Arc<Busy>) -> Option<Self> {
        let open = busy.questions.fetch_add(1, Ordering::SeqCst);
        let question = Self(busy.clone());
        busy.changed.notify_one();
        (open < MOST).then_some(question)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.questions.fetch_sub(1, Ordering::SeqCst);
        self.0.changed.notify_one();
    }
}

struct FileChooser {
    busy: Arc<Busy>,
}

/// Lets the portal take a question back.
struct Request {
    closed: Arc<Notify>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    fn close(&self) {
        self.closed.notify_one();
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    async fn open_file(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Options) {
        let several = flag(&options, "multiple");
        let what = if flag(&options, "directory") {
            What::Folders { several }
        } else {
            What::Files { several }
        };
        let ask = asked(what, title, parent_window, &options);
        self.ask(server, (handle, app_id), ask, &options).await
    }

    async fn save_file(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Options) {
        let ask = saving(title, parent_window, &options);
        self.ask(server, (handle, app_id), ask, &options).await
    }

    async fn save_files(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Options) {
        let names: Vec<Vec<u8>> = value(&options, "files").unwrap_or_default();
        if names.len() > MOST_FILES {
            tracing::warn!(app_id, "a program wants to save too many files at once");
            return (FAILED, Options::new());
        }
        let names = names.into_iter().map(text_bytes).collect();
        let ask = asked(What::SaveAll { names }, title, parent_window, &options);
        self.ask(server, (handle, app_id), ask, &options).await
    }
}

impl FileChooser {
    async fn ask(
        &self,
        server: &ObjectServer,
        (handle, app_id): (OwnedObjectPath, String),
        ask: Ask,
        options: &Options,
    ) -> (u32, Options) {
        let Some(_open) = Open::new(&self.busy) else {
            tracing::warn!("too many programs ask for files at once");
            return (FAILED, Options::new());
        };
        tracing::debug!(app_id, title = ask.title, "a program asks for files");
        let closed = Arc::new(Notify::new());
        let request = Request {
            closed: closed.clone(),
        };
        if let Err(error) = server.at(&handle, request).await {
            tracing::warn!(%error, "this question cannot be taken back");
        }
        // Whichever ends first drops the other, and with it the window.
        let answer = tokio::select! {
            answer = chooser::ask(&ask, None) => answer,
            () = closed.notified() => Ok(None),
        };
        if let Err(error) = server.remove::<Request, _>(&handle).await {
            tracing::debug!(%error, "the question is gone already");
        }
        match answer {
            Ok(Some(answer)) => (DONE, results(&ask, &answer, options)),
            Ok(None) => (CANCELLED, Options::new()),
            Err(error) => {
                tracing::error!(%error);
                (FAILED, Options::new())
            }
        }
    }
}

fn value<T: TryFrom<OwnedVariant>>(options: &Options, name: &str) -> Option<T> {
    let value = options.get(name)?.clone();
    T::try_from(value).ok()
}

fn flag(options: &Options, name: &str) -> bool {
    value(options, name).unwrap_or(false)
}

/// Paths and names come as bytes with a zero at the end.
fn text_bytes(mut bytes: Vec<u8>) -> Vec<u8> {
    let end = bytes.iter().position(|byte| *byte == 0);
    bytes.truncate(end.unwrap_or(bytes.len()));
    bytes
}

fn path(options: &Options, name: &str) -> Option<Location> {
    let bytes = text_bytes(value(options, name)?);
    let path = OsString::from_vec(bytes);
    Path::new(&path)
        .is_absolute()
        .then(|| Location::local(&path))
}

fn filter((name, rules): RawFilter) -> Filter {
    let rules = rules.into_iter();
    let rules = rules
        .map(|(kind, rule)| match kind {
            0 => Rule::Name(rule),
            _ => Rule::Kind(rule),
        })
        .collect();
    Filter { name, rules }
}

fn raw_filter(filter: &Filter) -> RawFilter {
    let rules = filter.rules.iter().map(|rule| match rule {
        Rule::Name(rule) => (0, rule.clone()),
        Rule::Kind(rule) => (1, rule.clone()),
    });
    (filter.name.clone(), rules.collect())
}

fn is_short(text: &str) -> bool {
    text.len() <= LONGEST
}

/// Whether a filter is not made to keep this program busy.
fn is_usable((name, rules): &RawFilter) -> bool {
    is_short(name) && rules.len() <= MOST_OPTIONS && rules.iter().all(|(_, rule)| is_short(rule))
}

fn is_answerable((id, label, options, _): &RawChoice) -> bool {
    let short = |(id, label): &(String, String)| is_short(id) && is_short(label);
    is_short(id) && is_short(label) && options.len() <= MOST_OPTIONS && options.iter().all(short)
}

fn asked(what: What, title: String, parent: String, options: &Options) -> Ask {
    let filters: Vec<RawFilter> = value(options, "filters").unwrap_or_default();
    let filters = filters.into_iter().filter(is_usable).take(MOST_OPTIONS);
    let mut filters: Vec<Filter> = filters.map(filter).collect();
    let current = value(options, "current_filter").filter(is_usable);
    let current = current.map(filter);
    // Without a list this one is not for the user to change.
    if filters.is_empty() {
        filters.extend(current.clone());
    }
    let current = filters.iter().position(|it| Some(it) == current.as_ref());
    let choices: Vec<RawChoice> = value(options, "choices").unwrap_or_default();
    let choices = choices.into_iter().filter(is_answerable).take(MOST);
    let extras = choices.map(|(id, label, options, chosen)| {
        let known = options.iter().any(|(id, _)| *id == chosen);
        let chosen = match options.first() {
            Some((first, _)) if !known => first.clone(),
            None if chosen != "true" => "false".to_owned(),
            _ => chosen,
        };
        Extra {
            id,
            label,
            options,
            chosen,
        }
    });
    Ask {
        what,
        title: Some(title)
            .filter(|title| is_short(title))
            .unwrap_or_default(),
        accept: value(options, "accept_label").filter(|label: &String| is_short(label)),
        start: path(options, "current_folder").map(|folder| folder.uri()),
        filters,
        filter: current.unwrap_or(0),
        extras: extras.collect(),
        parent: Some(parent).filter(|parent| !parent.is_empty()),
    }
}

/// A file that is there is saved where it is, unless something else is said.
fn saving(title: String, parent: String, options: &Options) -> Ask {
    let file = path(options, "current_file");
    let name = value(options, "current_name");
    let name = name.or_else(|| Some(file.as_ref()?.label()));
    let what = What::Save {
        name: name.unwrap_or_default(),
    };
    let mut ask = asked(what, title, parent, options);
    let folder = file.and_then(|file| file.parent());
    ask.start = folder.map(|folder| folder.uri()).or(ask.start);
    ask
}

/// What the portal hands on to the program. It hears of filters and choices only if it has any.
fn results(ask: &Ask, answer: &Answer, options: &Options) -> Options {
    let mut results = vec![("uris", Variant::from(answer.files.clone()))];
    if matches!(ask.what, What::Files { .. }) {
        results.push(("writable", Variant::from(true)));
    }
    if options.contains_key("choices") {
        results.push(("choices", Variant::from(answer.extras.clone())));
    }
    if let Some(filter) = ask.filters.get(answer.filter) {
        results.push(("current_filter", Variant::from(raw_filter(filter))));
    }
    let results = results.into_iter().filter_map(|(name, value)| {
        let value = OwnedVariant::try_from(value)
            .inspect_err(|error| tracing::error!(%error, name, "this is not told"));
        Some((name.to_owned(), value.ok()?))
    });
    results.collect()
}

/// Answers questions until none came for a while.
pub fn run() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(serve(IDLE))
}

async fn serve(idle: Duration) -> anyhow::Result<()> {
    let busy = Arc::new(Busy::default());
    let chooser = FileChooser { busy: busy.clone() };
    let connection = zbus::connection::Builder::session()
        .serve_at(PATH, chooser)
        .name(NAME)
        .build()
        .await?;
    loop {
        until_idle(&busy, idle).await;
        // From here on the bus starts another one.
        connection.release_name(NAME).await?;
        tokio::time::sleep(LAST_CALLS).await;
        if busy.questions.load(Ordering::SeqCst) == 0 {
            return Ok(());
        }
    }
}

/// Waits until there was no question for as long as `idle`.
async fn until_idle(busy: &Busy, idle: Duration) {
    loop {
        let changed = tokio::time::timeout(idle, busy.changed.notified()).await;
        if changed.is_err() && busy.questions.load(Ordering::SeqCst) == 0 {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options<const N: usize>(options: [(&str, Variant<'static>); N]) -> Options {
        let owned = |value| OwnedVariant::try_from(value).unwrap();
        options
            .into_iter()
            .map(|(name, value)| (name.to_owned(), owned(value)))
            .collect()
    }

    fn pictures() -> RawFilter {
        let rules = vec![(0, "*.png".to_owned()), (1, "image/*".to_owned())];
        ("Pictures".to_owned(), rules)
    }

    #[test]
    fn a_question_is_read() {
        let text: RawFilter = ("Text".into(), vec![(1, "text/plain".into())]);
        let choices: Vec<RawChoice> = vec![
            (
                "ro".into(),
                "Read only".into(),
                Vec::new(),
                "nonsense".into(),
            ),
            (
                "enc".into(),
                "Encoding".into(),
                vec![("u".into(), "UTF-8".into())],
                "gone".into(),
            ),
        ];
        let options = options([
            ("accept_label", Variant::from("_Go")),
            ("current_folder", Variant::from(b"/a b\0".to_vec())),
            ("filters", Variant::from(vec![text, pictures()])),
            ("current_filter", Variant::from(pictures())),
            ("choices", Variant::from(choices)),
        ]);
        let what = What::Files { several: true };
        let ask = asked(what, "Title".into(), "wayland:x".into(), &options);
        assert_eq!(ask.accept.as_deref(), Some("_Go"));
        assert_eq!(ask.start.as_deref(), Some("file:///a%20b"));
        assert_eq!((ask.filters.len(), ask.filter), (2, 1));
        let chosen: Vec<_> = ask.extras.iter().map(|it| it.chosen.as_str()).collect();
        assert_eq!(chosen, ["false", "u"]);
        assert_eq!(ask.parent.as_deref(), Some("wayland:x"));

        let answer = Answer {
            files: vec!["file:///a%20b/c".into()],
            filter: 1,
            extras: vec![("ro".into(), "true".into())],
        };
        let told = results(&ask, &answer, &options);
        assert_eq!(value::<Vec<String>>(&told, "uris"), Some(answer.files));
        assert_eq!(value(&told, "current_filter"), Some(pictures()));
        let extras: Vec<(String, String)> = value(&told, "choices").unwrap();
        assert_eq!(extras, answer.extras);
        assert!(flag(&told, "writable"));
    }

    #[test]
    fn what_is_missing_or_wrong_is_left_out() {
        let options = options([
            ("current_folder", Variant::from(b"not/absolute\0".to_vec())),
            ("current_filter", Variant::from(pictures())),
            ("filters", Variant::from("text")),
            ("multiple", Variant::from("yes")),
        ]);
        let ask = asked(What::default(), String::new(), String::new(), &options);
        assert_eq!((ask.start, ask.parent, ask.accept), (None, None, None));
        assert_eq!(ask.filters.len(), 1, "the current one is the only one");
        assert!(!flag(&options, "multiple"));
    }

    #[test]
    fn what_is_made_to_be_too_much_is_left_out() {
        let long = "[".repeat(LONGEST + 1);
        let bad: RawFilter = ("Bad".into(), vec![(0, long.clone())]);
        let many: RawFilter = ("Many".into(), vec![(0, "*".into()); MOST_OPTIONS + 1]);
        let choice =
            |label: &str| -> RawChoice { ("id".into(), label.into(), Vec::new(), String::new()) };
        let options = options([
            ("filters", Variant::from(vec![bad, many, pictures()])),
            ("choices", Variant::from(vec![choice(&long), choice("ok")])),
            ("accept_label", Variant::from(long.clone())),
        ]);
        let ask = asked(What::default(), long, String::new(), &options);
        assert_eq!((ask.filters.len(), ask.extras.len()), (1, 1));
        assert_eq!((ask.title.as_str(), ask.accept), ("", None));
    }

    #[test]
    fn a_file_is_saved_where_it_is() {
        let there = options([
            ("current_file", Variant::from(b"/a/b.txt\0".to_vec())),
            ("current_folder", Variant::from(b"/c\0".to_vec())),
        ]);
        let ask = saving(String::new(), String::new(), &there);
        assert_eq!(ask.start.as_deref(), Some("file:///a"));
        let name = |name: &str| What::Save { name: name.into() };
        assert_eq!(ask.what, name("b.txt"));
        let new = options([("current_name", Variant::from("new"))]);
        assert_eq!(saving(String::new(), String::new(), &new).what, name("new"));
    }

    #[tokio::test]
    async fn it_waits_for_open_questions() {
        let busy = Arc::new(Busy::default());
        let open = Open::new(&busy).unwrap();
        let idle = Duration::from_millis(10);
        let waited = tokio::time::timeout(idle * 10, until_idle(&busy, idle)).await;
        assert!(waited.is_err());
        drop(open);
        until_idle(&busy, idle).await;
        let many: Vec<_> = (0..MOST).map(|_| Open::new(&busy).unwrap()).collect();
        assert!(Open::new(&busy).is_none());
        drop(many);
        assert_eq!(busy.questions.load(Ordering::SeqCst), 0);
    }
}
