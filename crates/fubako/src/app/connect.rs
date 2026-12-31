//! Connecting servers and devices, and disconnecting them. Each goes its own way beside the
//! window, which answers its questions.

use fubako_core::devices::{self, Device};
use fubako_core::mount::{self, Answer, Login, Question};
use fubako_core::{Error, Location};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use futures::channel::mpsc;
use futures::{FutureExt as _, Stream, StreamExt as _, stream};
use gio::prelude::CancellableExt as _;
use iced::widget::{Row, checkbox, column, operation, row, space as gap, text, text_input};
use iced::{Alignment, Element, Length, Task};

use super::archives::{self, Secret};
use super::dialogs::dialog;
use super::jobs::Reply;
use super::prompt::{Prompt, compress};
use super::tab::{self, Way};
use super::{App, Message, sidebar, style};
use crate::work;

pub type Id = u64;

/// The most servers remembered.
const MOST_SERVERS: usize = 8;

#[derive(Debug, Clone)]
pub enum Event {
    Asked(Question, Reply<Option<Answer>>),
    /// It is done; if something was opened, here are its files.
    Done(Result<Option<Location>, Error>),
    Edit(Edit),
    Choose(i32),
    Submit,
    GiveUp,
}

/// What is changed in the login.
#[derive(Debug, Clone)]
pub enum Edit {
    Guest(bool),
    User(String),
    Password(Secret),
    Shown(bool),
    Domain(String),
    Keep(bool),
}

/// What is to be connected or not any longer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Goal {
    /// The folder of a tab, for its listing with this number.
    Tab(tab::Id, u64),
    /// A device, whose files this tab is to show if it is still at this place.
    Open(tab::Id, Location),
    Remove,
}

/// What is connected, or let go of.
#[derive(Debug)]
struct To {
    /// What it is called.
    name: String,
    goal: Goal,
    /// The address to remember.
    server: Option<Location>,
    device: Option<String>,
}

#[derive(Debug)]
pub struct Connection {
    pub id: Id,
    to: To,
    asked: Option<Asked>,
    /// The last answer, in case it was wrong.
    before: Option<(String, String, bool, bool)>,
    cancellable: gio::Cancellable,
}

/// A question, with the answer as filled in so far.
#[derive(Debug)]
struct Asked {
    /// Those that came first are answered first.
    turn: u64,
    question: Question,
    guest: bool,
    user: String,
    password: Secret,
    shown: bool,
    domain: String,
    keep: bool,
    reply: Reply<Option<Answer>>,
}

fn user_field() -> iced::widget::Id {
    iced::widget::Id::new("login-user")
}

impl Asked {
    fn new(turn: u64, question: Question, reply: Reply<Option<Answer>>) -> Self {
        let (user, domain) = match &question {
            Question::Login(login) => (login.user.clone(), login.domain.clone()),
            Question::Choice { .. } => Default::default(),
        };
        Self {
            turn,
            guest: false,
            user,
            password: Secret::default(),
            shown: false,
            domain,
            keep: false,
            question,
            reply,
        }
    }

    fn edit(&mut self, edit: Edit) {
        match edit {
            Edit::Guest(guest) => self.guest = guest,
            Edit::User(user) => self.user = user,
            Edit::Password(password) => self.password = password,
            Edit::Shown(shown) => self.shown = shown,
            Edit::Domain(domain) => self.domain = domain,
            Edit::Keep(keep) => self.keep = keep,
        }
    }

    /// The login as filled in.
    fn login(&self) -> Answer {
        if self.guest {
            return Answer::Guest;
        }
        Answer::Login {
            user: self.user.clone(),
            password: self.password.0.clone(),
            domain: self.domain.clone(),
            keep: self.keep,
        }
    }
}

/// Runs `work` on a thread of its own. The stream tells what it asks and how it ends.
fn run(
    work: impl FnOnce(mount::Ask<'_>) -> Result<Option<Location>, Error> + Send + 'static,
) -> impl Stream<Item = Event> {
    let (sender, asked) = mpsc::unbounded();
    let done = work::run(move || {
        work(&mut |question| {
            let (reply, answer) = Reply::channel();
            let _ = sender.unbounded_send(Event::Asked(question, reply));
            // Nobody answers any more when the window has given it up.
            answer.recv().ok().flatten()
        })
    });
    let lost = || Err(Error::Other("It ended unexpectedly".to_owned()));
    let done = done.map(move |done| Event::Done(done.unwrap_or_else(lost)));
    stream::select(asked, stream::once(done))
}

impl App {
    /// The messages of devices and of what is being connected.
    pub(super) fn update_connections(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Connection(id, event) => return self.connection_event(id, event),
            Message::Devices(devices) => {
                self.devices = devices;
                self.list_places();
                return self.measure();
            }
            Message::OpenDevice(id) => return self.open_device(id),
            Message::RemoveDevice(id) => return self.remove_device(id),
            Message::ConnectTo => {
                self.show_prompt(Prompt::Connect(super::prompt::connect::Connect::default()));
                return operation::focus(super::prompt::connect::field());
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn list_places(&mut self) {
        self.sections = sidebar::sections(&self.bookmarks, &self.devices, self.trash_empty);
    }

    /// Connects what the folder of this tab is on, if it waits for that.
    pub(super) fn connect_tab(&mut self, id: tab::Id) -> Task<Message> {
        let wanted = self.find_tab(id).and_then(tab::Tab::take_wanted);
        let Some((folder, generation)) = wanted else {
            return Task::none();
        };
        let name = folder.host().unwrap_or_else(|| folder.label());
        let server = (folder.scheme() != "admin").then(|| folder.clone());
        let goal = Goal::Tab(id, generation);
        let to = To {
            name,
            goal,
            server,
            device: None,
        };
        self.connect(to, move |cancellable, ask| {
            mount::mount(&folder, cancellable, ask).map(|()| None)
        })
    }

    fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|device| device.id == id)
    }

    fn open_device(&mut self, id: String) -> Task<Message> {
        let Some(device) = self.device(&id).filter(|_| !self.is_busy_with(&id)) else {
            return Task::none();
        };
        if let Some(folder) = device.folder.clone() {
            return self.go(folder, Way::To);
        }
        let tab = self.tab();
        let to = To {
            name: device.name.clone(),
            goal: Goal::Open(tab.id, tab.location().clone()),
            server: None,
            device: Some(id.clone()),
        };
        self.connect(to, move |cancellable, ask| {
            devices::open(&id, cancellable, ask).map(Some)
        })
    }

    /// The device is being opened or let go already.
    fn is_busy_with(&self, id: &str) -> bool {
        let mut connections = self.connections.iter();
        connections.any(|it| it.to.device.as_deref() == Some(id))
    }

    fn remove_device(&mut self, id: String) -> Task<Message> {
        self.menu = None;
        let Some(device) = self.device(&id).filter(|_| !self.is_busy_with(&id)) else {
            return Task::none();
        };
        let name = device.name.clone();
        let folder = device.root.clone().or_else(|| device.folder.clone());
        // Unmounted between two files, the rest would go to the folder it was mounted on.
        let used = folder.as_ref().and_then(|folder| {
            let mut jobs = self.jobs.iter();
            jobs.find(|job| job.is_in(folder))
        });
        if let Some(job) = used {
            let title = &job.title;
            return self.toast(format!("“{name}” is still in use: {title}"));
        }
        // Tabs that show its files would be in the way.
        let there = |tab: &&tab::Tab| {
            folder
                .as_ref()
                .is_some_and(|it| tab.location().is_within(it))
        };
        let leaving: Vec<tab::Id> = self.tabs.iter().filter(there).map(|tab| tab.id).collect();
        let home = self.home.clone();
        let mut tasks: Vec<Task<Message>> = leaving
            .into_iter()
            .map(|tab| self.go_in(tab, home.clone(), Way::To))
            .collect();
        tasks.push(self.toast(format!("Disconnecting “{name}”…")));
        let to = To {
            name,
            goal: Goal::Remove,
            server: None,
            device: Some(id.clone()),
        };
        tasks.push(self.connect(to, move |cancellable, ask| {
            devices::remove(&id, cancellable, ask).map(|()| None)
        }));
        Task::batch(tasks)
    }

    fn connect(
        &mut self,
        to: To,
        work: impl FnOnce(&gio::Cancellable, mount::Ask<'_>) -> Result<Option<Location>, Error>
        + Send
        + 'static,
    ) -> Task<Message> {
        self.connected += 1;
        let (id, cancellable) = (self.connected, gio::Cancellable::new());
        self.connections.push(Connection {
            id,
            to,
            asked: None,
            before: None,
            cancellable: cancellable.clone(),
        });
        let events = run(move |ask| work(&cancellable, ask));
        Task::stream(events.boxed()).map(move |event| Message::Connection(id, event))
    }

    /// Gives up what nobody waits for any more, as its tab went elsewhere.
    pub(super) fn drop_connections(&mut self) {
        let tabs = &self.tabs;
        self.connections.retain(|connection| {
            let wanted = tabs.iter().any(|tab| match &connection.to.goal {
                Goal::Tab(id, generation) => tab.id == *id && tab.waits_for(*generation),
                Goal::Open(id, place) => tab.id == *id && tab.location() == place,
                Goal::Remove => true,
            });
            if !wanted {
                connection.cancellable.cancel();
            }
            wanted
        });
    }

    fn connection_event(&mut self, id: Id, event: Event) -> Task<Message> {
        let Some(index) = self.connections.iter().position(|it| it.id == id) else {
            return Task::none();
        };
        let connection = &mut self.connections[index];
        match event {
            Event::Asked(question, reply) => {
                self.connected += 1;
                connection.ask(Asked::new(self.connected, question, reply));
            }
            Event::Edit(edit) => {
                if let Some(asked) = &mut connection.asked {
                    asked.edit(edit);
                }
            }
            Event::Choose(choice) => connection.reply(Some(Answer::Choice(choice))),
            Event::Submit => connection.submit(),
            Event::GiveUp => {
                connection.reply(None);
                connection.cancellable.cancel();
            }
            Event::Done(done) => {
                let connection = self.connections.remove(index);
                return self.connection_done(connection, done);
            }
        }
        Task::none()
    }

    fn connection_done(
        &mut self,
        connection: Connection,
        done: Result<Option<Location>, Error>,
    ) -> Task<Message> {
        let To {
            name, goal, server, ..
        } = connection.to;
        match (goal, done) {
            (Goal::Tab(id, generation), done) => {
                if let (Ok(_), Some(server)) = (&done, server) {
                    self.remember_server(&server);
                }
                let Some(tab) = self.find_tab(id) else {
                    return Task::none();
                };
                let task = tab.connected(generation, done.map(|_| ()));
                task.map(move |event| Message::Tab(id, event))
            }
            (Goal::Open(tab, _), Ok(Some(folder))) => self.go_in(tab, folder, Way::To),
            (Goal::Remove, Ok(_)) => self.toast(format!("“{name}” is disconnected")),
            (Goal::Open(..), Ok(None)) | (_, Err(Error::Cancelled)) => Task::none(),
            (Goal::Open(..), Err(error)) => {
                self.toast(format!("“{name}” could not be connected: {error}"))
            }
            (Goal::Remove, Err(error)) => {
                self.toast(format!("“{name}” is still connected: {error}"))
            }
        }
    }

    fn remember_server(&mut self, folder: &Location) {
        let address = folder.uri();
        self.settings.change(|settings| {
            settings.servers.retain(|server| *server != address);
            settings.servers.insert(0, address.clone());
            settings.servers.truncate(MOST_SERVERS);
        });
    }

    /// The connection whose question comes next.
    pub(super) fn asking(&self) -> Option<&Connection> {
        let asking = self.connections.iter().filter(|it| it.asked.is_some());
        asking.min_by_key(|it| it.asked.as_ref().map(|asked| asked.turn))
    }

    /// A key no field in the dialog of a connection has taken.
    pub(super) fn connection_key(&mut self, enter: bool) -> Task<Message> {
        let Some(id) = self.asking().map(|connection| connection.id) else {
            return Task::none();
        };
        let event = if enter { Event::Submit } else { Event::GiveUp };
        self.connection_event(id, event)
    }
}

impl Connection {
    fn ask(&mut self, mut asked: Asked) {
        // After a wrong answer only the password has to be typed again.
        if let Some((user, domain, shown, keep)) = self.before.take() {
            (asked.user, asked.domain) = (user, domain);
            (asked.shown, asked.keep) = (shown, keep);
        }
        self.asked = Some(asked);
    }

    fn submit(&mut self) {
        let Some(asked) = &self.asked else {
            return;
        };
        // Other questions have a button for each answer.
        if matches!(asked.question, Question::Login(_)) {
            let answer = asked.login();
            let (user, domain) = (asked.user.clone(), asked.domain.clone());
            self.before = Some((user, domain, asked.shown, asked.keep));
            self.reply(Some(answer));
        }
    }

    fn reply(&mut self, answer: Option<Answer>) {
        if let Some(asked) = self.asked.take() {
            asked.reply.send(answer);
        }
    }

    /// The field to begin with.
    pub fn field(&self) -> Option<iced::widget::Id> {
        match &self.asked.as_ref()?.question {
            Question::Login(login) if login.needs_user && !login.again => Some(user_field()),
            Question::Login(_) => Some(archives::password_field()),
            Question::Choice { .. } => None,
        }
    }

    pub fn view(&self, palette: Palette) -> Option<Element<'_, Message>> {
        let asked = self.asked.as_ref()?;
        let id = self.id;
        let title = format!("Connect to “{}”", self.to.name);
        let send = move |event| Message::Connection(id, event);
        let cancel = widget::secondary_button("Cancel", palette, send(Event::GiveUp));
        match &asked.question {
            Question::Choice { message, choices } => {
                let mut buttons = vec![cancel, gap().width(Length::Fill).into()];
                let choices: Vec<_> = (0..).zip(choices).collect();
                buttons.extend(choices.into_iter().rev().map(|(choice, label)| {
                    widget::secondary_button(label, palette, send(Event::Choose(choice)))
                }));
                let icon = (Icon::Shield, palette.warning);
                Some(dialog(
                    icon,
                    &title,
                    message.clone(),
                    None,
                    buttons,
                    palette,
                ))
            }
            Question::Login(login) => {
                let (words, tone) = if login.again {
                    let words = "That did not work. Check the name and the password.";
                    (words.to_owned(), palette.warning)
                } else {
                    (words_of(login), palette.accent_text)
                };
                let buttons = vec![
                    cancel,
                    widget::accent_button("Connect", palette, send(Event::Submit)),
                ];
                let fields = Some(login_fields(login, asked, palette, send));
                let icon = (Icon::Lock, tone);
                Some(dialog(icon, &title, words, fields, buttons, palette))
            }
        }
    }
}

/// What the server says, without the title it comes with.
fn words_of(login: &Login) -> String {
    let said = login
        .message
        .split_once('\n')
        .map(|(_, words)| words.trim());
    let words = said.unwrap_or(&login.message);
    words.trim_end_matches(':').to_owned()
}

fn login_fields<'a>(
    login: &Login,
    asked: &'a Asked,
    palette: Palette,
    send: impl Fn(Event) -> Message + Copy + 'static,
) -> Element<'a, Message> {
    let edit = move |edit| send(Event::Edit(edit));
    let field = |hint: &'a str, value: &'a str| {
        text_input(hint, value)
            .on_submit(send(Event::Submit))
            .size(14)
            .padding(space::S)
            .width(Length::Fill)
            .style(style::input(palette, false))
    };
    let mut fields = column![].spacing(space::M);
    if login.can_be_guest {
        let pills = [("With a name", false), ("As a guest", true)].map(|(label, guest)| {
            widget::pill(
                label,
                asked.guest == guest,
                palette,
                edit(Edit::Guest(guest)),
            )
        });
        fields = fields.push(Row::with_children(pills).spacing(space::XS));
    }
    if asked.guest {
        return fields.into();
    }
    if login.needs_user {
        let user = field("Name", &asked.user).id(user_field());
        fields = fields.push(user.on_input(move |user| edit(Edit::User(user))));
    }
    fields = fields.push(compress::password(
        &asked.password,
        asked.shown,
        "Password",
        palette,
        move |password| edit(Edit::Password(password)),
        move |shown| edit(Edit::Shown(shown)),
        send(Event::Submit),
    ));
    if login.needs_domain {
        let domain = field("If there is one", &asked.domain).id("login-domain");
        let domain = domain.on_input(move |domain| edit(Edit::Domain(domain)));
        let label = text("Domain").size(13).color(palette.muted);
        let domain = row![label, domain].spacing(space::M);
        fields = fields.push(domain.align_y(Alignment::Center));
    }
    if login.can_be_kept {
        let keep = checkbox(asked.keep)
            .label("Remember it in the keyring")
            .on_toggle(move |keep| edit(Edit::Keep(keep)))
            .size(16)
            .text_size(13)
            .style(style::check(palette));
        fields = fields.push(keep);
    }
    fields.into()
}

#[cfg(test)]
pub mod tests {
    use std::sync::mpsc::Receiver;

    use fubako_core::devices::Kind;
    use fubako_ui::Palette;
    use iced::keyboard::Key;
    use iced::keyboard::key::Named;

    use fubako_core::ops;

    use super::super::folder::State;
    use super::super::jobs::{Job, Purpose};
    use super::super::keys::Command;
    use super::super::preview::demo;
    use super::super::sidebar::Leads;
    use super::*;

    /// What a Samba server asks.
    pub fn login(again: bool) -> Question {
        Question::Login(Login {
            message: "Authentication Required\nEnter user and password for share “photos” on \
                      “nas”:"
                .to_owned(),
            user: "me".to_owned(),
            domain: "SAMBA".to_owned(),
            needs_user: true,
            needs_domain: true,
            can_be_guest: true,
            can_be_kept: true,
            again,
        })
    }

    fn share() -> Location {
        Location::from_uri("smb://nas/photos").unwrap()
    }

    fn not_connected(app: &mut App) {
        let tab = app.tab();
        let event = tab::Event::Listed(Err(Error::NotMounted));
        let _ = app.update(Message::Tab(tab.id, (tab.generation(), event)));
    }

    /// A window that goes to a share which is not connected.
    pub fn connecting(palette: Palette) -> App {
        let mut app = demo(palette);
        let _ = app.go(share(), Way::To);
        not_connected(&mut app);
        app
    }

    pub fn ask(app: &mut App, question: Question) -> Receiver<Option<Answer>> {
        let (reply, answer) = Reply::channel();
        send(app, Event::Asked(question, reply));
        answer
    }

    fn send(app: &mut App, event: Event) {
        let id = app.connections.last().unwrap().id;
        let _ = app.update(Message::Connection(id, event));
    }

    fn edit(app: &mut App, edit: Edit) {
        send(app, Event::Edit(edit));
    }

    fn enter(app: &mut App) {
        let _ = app.dialog_key(&Key::Named(Named::Enter));
    }

    #[tokio::test]
    async fn a_share_asks_for_a_login_until_it_is_right() {
        let mut app = connecting(Palette::DARK);
        assert_eq!(app.connections.len(), 1);
        assert_eq!(app.tab().folder.state, State::Loading);
        assert!(
            !app.is_blocked(),
            "the window stays in use until it is asked"
        );
        let _ = app.command(Command::Reload);
        assert_eq!(app.connections.len(), 1);

        let answer = ask(&mut app, login(false));
        assert!(app.is_blocked());
        assert_eq!(app.locked().unwrap().1, user_field());
        edit(&mut app, Edit::User("sam".to_owned()));
        edit(&mut app, Edit::Password(Secret("wrong".to_owned())));
        edit(&mut app, Edit::Keep(true));
        enter(&mut app);
        assert!(!app.is_blocked());
        let given = |password: &str| Answer::Login {
            user: "sam".to_owned(),
            password: password.to_owned(),
            domain: "SAMBA".to_owned(),
            keep: true,
        };
        assert_eq!(answer.recv().unwrap(), Some(given("wrong")));

        let answer = ask(&mut app, login(true));
        assert_eq!(app.locked().unwrap().1, archives::password_field());
        edit(&mut app, Edit::Password(Secret("right".to_owned())));
        enter(&mut app);
        assert_eq!(answer.recv().unwrap(), Some(given("right")));
        send(&mut app, Event::Done(Ok(None)));
        assert!(app.connections.is_empty() && app.tab().is_loading());
        assert_eq!(app.settings.servers, ["smb://nas/photos"]);

        not_connected(&mut app);
        assert!(app.connections.is_empty(), "it does not ask for ever");
        assert_eq!(app.tab().folder.state, State::Failed(Error::NotMounted));
        let _ = app.command(Command::Reload);
        not_connected(&mut app);
        assert_eq!(app.connections.len(), 1, "it does when the user wants it");
    }

    #[tokio::test]
    async fn guests_need_no_name() {
        let mut app = connecting(Palette::DARK);
        let answer = ask(&mut app, login(false));
        edit(&mut app, Edit::Guest(true));
        enter(&mut app);
        assert_eq!(answer.recv().unwrap(), Some(Answer::Guest));
    }

    #[tokio::test]
    async fn a_new_server_is_only_trusted_by_its_button() {
        let mut app = connecting(Palette::DARK);
        let question = Question::Choice {
            message: "Its identity is not known".to_owned(),
            choices: vec!["Log In Anyway".to_owned(), "Cancel Login".to_owned()],
        };
        let answer = ask(&mut app, question);
        enter(&mut app);
        assert!(app.is_blocked(), "Enter may be hit by mistake");
        send(&mut app, Event::Choose(0));
        assert_eq!(answer.recv().unwrap(), Some(Answer::Choice(0)));
    }

    #[tokio::test]
    async fn giving_up_or_going_elsewhere_ends_it() {
        let mut app = connecting(Palette::DARK);
        let answer = ask(&mut app, login(false));
        let _ = app.dialog_key(&Key::Named(Named::Escape));
        assert_eq!(answer.recv().unwrap(), None);
        send(&mut app, Event::Done(Err(Error::Cancelled)));
        assert_eq!(app.tab().folder.state, State::Failed(Error::Cancelled));
        assert!(app.settings.servers.is_empty());

        let mut app = connecting(Palette::DARK);
        let answer = ask(&mut app, login(false));
        let cancellable = app.connections[0].cancellable.clone();
        let id = app.tab().id;
        let _ = app.update(Message::OpenTab(Location::local("/b")));
        assert_eq!(app.connections.len(), 1);
        let _ = app.update(Message::CloseTab(id));
        assert!(app.connections.is_empty() && cancellable.is_cancelled());
        assert!(answer.recv().is_err(), "nobody answers any more");
    }

    pub fn stick(folder: Option<&str>) -> Device {
        Device {
            id: "stick".to_owned(),
            name: "Stick".to_owned(),
            kind: Kind::Usb,
            folder: folder.map(Location::local),
            root: folder.map(Location::local),
            removable: folder.is_some(),
        }
    }

    #[tokio::test]
    async fn devices_are_opened_and_let_go() {
        let mut app = demo(Palette::DARK);
        let _ = app.update(Message::Devices(vec![stick(None)]));
        let leads: Vec<&Leads> = app.sections[2].items.iter().map(|it| &it.leads).collect();
        assert!(leads.contains(&&Leads::Device("stick".to_owned())));
        let _ = app.update(Message::OpenDevice("stick".to_owned()));
        let folder = Location::local("/media/stick");
        send(&mut app, Event::Done(Ok(Some(folder.clone()))));
        assert_eq!(*app.tab().location(), folder);

        let _ = app.update(Message::Devices(vec![stick(Some("/media/stick"))]));
        let _ = app.go(folder.join("a/b"), Way::To);
        let _ = app.update(Message::RemoveDevice("stick".to_owned()));
        assert_eq!(*app.tab().location(), app.home, "it is not in the way");
        send(&mut app, Event::Done(Err(Error::Busy)));
        let said = &app.toast.as_ref().unwrap().text;
        assert_eq!(
            *said,
            "“Stick” is still connected: A program is still using it"
        );
    }

    #[tokio::test]
    async fn a_device_opens_once_and_only_where_it_was_asked_for() {
        let mut app = demo(Palette::DARK);
        let _ = app.update(Message::Devices(vec![stick(None)]));
        let _ = app.update(Message::OpenDevice("stick".to_owned()));
        let _ = app.update(Message::OpenDevice("stick".to_owned()));
        assert_eq!(app.connections.len(), 1);
        let cancellable = app.connections[0].cancellable.clone();
        let _ = app.go(Location::local("/b"), Way::To);
        let _ = app.update(Message::Devices(vec![stick(None)]));
        assert!(app.connections.is_empty() && cancellable.is_cancelled());
        let _ = app.update(Message::OpenDevice("stick".to_owned()));
        assert_eq!(app.connections.len(), 1, "it can be tried again");
    }

    #[tokio::test]
    async fn a_device_in_use_by_an_operation_stays() {
        let mut app = demo(Palette::DARK);
        let _ = app.update(Message::Devices(vec![stick(Some("/media/stick"))]));
        let copy = ops::Request::Copy {
            files: vec![Location::local("/home/me/a.txt")],
            into: Location::local("/media/stick/b"),
        };
        app.jobs.push(Job::new(1, &copy.into(), Purpose::Plain));
        let _ = app.update(Message::RemoveDevice("stick".to_owned()));
        assert!(app.connections.is_empty());
        let said = &app.toast.as_ref().unwrap().text;
        assert_eq!(*said, "“Stick” is still in use: Copying “a.txt” to “b”");
        app.jobs.clear();
        let _ = app.update(Message::RemoveDevice("stick".to_owned()));
        assert_eq!(app.connections.len(), 1);
    }

    #[tokio::test]
    async fn a_second_question_does_not_take_the_place_of_the_first() {
        let mut app = connecting(Palette::DARK);
        let _ = app.update(Message::OpenTab(Location::from_uri("smb://b/x").unwrap()));
        let _ = app.update(Message::ShowTab(app.tabs.last().unwrap().id));
        not_connected(&mut app);
        assert_eq!(app.connections.len(), 2);
        let ids = [0, 1].map(|index: usize| app.connections[index].id);
        let mut answers = Vec::new();
        for id in [ids[1], ids[0]] {
            let (reply, answer) = Reply::channel();
            let event = Event::Asked(login(false), reply);
            let _ = app.update(Message::Connection(id, event));
            assert_eq!(app.asking().unwrap().id, ids[1]);
            answers.push(answer);
        }
        enter(&mut app);
        assert!(answers[0].recv().unwrap().is_some());
        assert!(answers[1].try_recv().is_err());
        assert_eq!(app.asking().unwrap().id, ids[0]);
    }

    #[tokio::test]
    async fn the_servers_used_last_are_offered() {
        let mut app = demo(Palette::DARK);
        for number in 0..=MOST_SERVERS {
            let server = Location::from_uri(&format!("smb://nas/{number}")).unwrap();
            app.remember_server(&server);
        }
        app.remember_server(&Location::from_uri("smb://nas/3").unwrap());
        assert_eq!(app.settings.servers.len(), MOST_SERVERS);
        assert_eq!(app.settings.servers[..2], ["smb://nas/3", "smb://nas/8"]);
        let _ = app.update(Message::ConnectTo);
        let prompt = |event| Message::Prompt(1, event);
        let _ = app.update(prompt(super::super::prompt::Event::Forget(0)));
        let _ = app.update(prompt(super::super::prompt::Event::Submit));
        assert!(app.prompt.is_some(), "there is no address yet");
        let _ = app.update(prompt(super::super::prompt::Event::Pick(0)));
        assert!(app.prompt.is_none());
        assert_eq!(app.tab().location().uri(), "smb://nas/8");
    }
}
