//! Connecting what has to be mounted before its files can be read.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

use gio::prelude::*;

use crate::watch::on_loop;
use crate::{Error, Location, Result};

/// Whether this system can open addresses like `scheme://`.
pub fn supports(scheme: &str) -> bool {
    let schemes = gio::Vfs::default().supported_uri_schemes();
    schemes.iter().any(|known| known == scheme)
}

/// `location` with the rights of root. `None` if it is not on this computer.
pub fn as_root(location: &Location) -> Option<Location> {
    let uri = location.path().map(|_| location.uri())?;
    Location::from_uri(&uri.replacen("file://", "admin://", 1))
}

/// Where a `location` opened with [`as_root`] is for the user. `None` for all others.
pub fn as_user(location: &Location) -> Option<Location> {
    let path = location.uri();
    Location::from_uri(&format!("file://{}", path.strip_prefix("admin://")?))
}

/// What has to be known before something can be connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    Login(Login),
    /// One of several `choices`, as whether to trust a server.
    Choice {
        message: String,
        choices: Vec<String>,
    },
}

/// The name and password a server or device wants.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // each is a question of its own
pub struct Login {
    /// The words of the server or device, on one line or more.
    pub message: String,
    /// What is likely the name and the domain.
    pub user: String,
    pub domain: String,
    pub needs_user: bool,
    pub needs_domain: bool,
    pub can_be_guest: bool,
    /// The password can go into the keyring.
    pub can_be_kept: bool,
    /// The answer before this was wrong.
    pub again: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Answer {
    Guest,
    Login {
        user: String,
        password: String,
        domain: String,
        /// Puts the password into the keyring.
        keep: bool,
    },
    Choice(i32),
}

// A password must not get into a log.
impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Guest => "Guest",
            Self::Login { .. } => "Login",
            Self::Choice(_) => "Choice",
        })
    }
}

/// Answers questions, or gives up with `None`. It may take its time.
pub type Ask<'a> = &'a mut dyn FnMut(Question) -> Option<Answer>;

/// Mounts what `location` is on. For `admin://` the desktop asks for the password meanwhile, for
/// all others `ask` does. Blocks until that is done.
pub fn mount(location: &Location, cancellable: &gio::Cancellable, ask: Ask<'_>) -> Result<()> {
    if !supports(location.scheme()) {
        return Err(Error::Unsupported(location.scheme().to_owned()));
    }
    let location = location.clone();
    with_operation(cancellable, ask, move |operation, cancellable, done| {
        location.file().mount_enclosing_volume(
            gio::MountMountFlags::NONE,
            Some(operation),
            Some(cancellable),
            move |result| {
                done(match result {
                    Err(error) if error.matches(gio::IOErrorEnum::AlreadyMounted) => Ok(()),
                    result => result,
                });
            },
        );
    })
}

thread_local! {
    /// The operations that wait for an answer, on the thread of GIO's main loop.
    static ASKING: RefCell<HashMap<u64, gio::MountOperation>> = RefCell::default();
}

enum Event<T> {
    Asked(Question),
    Done(std::result::Result<T, glib::Error>),
}

/// Tells how an operation ended.
type Done<T> = Box<dyn FnOnce(std::result::Result<T, glib::Error>)>;

/// Starts something on the thread of GIO's main loop that may ask questions, and answers them
/// until it is done.
pub(crate) fn with_operation<T: Send + 'static>(
    cancellable: &gio::Cancellable,
    ask: Ask<'_>,
    start: impl FnOnce(&gio::MountOperation, &gio::Cancellable, Done<T>) + Send + 'static,
) -> Result<T> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (sender, receiver) = mpsc::channel();
    let running = cancellable.clone();
    on_loop(move || {
        let operation = gio::MountOperation::new();
        listen(&operation, &sender);
        ASKING.with_borrow_mut(|asking| asking.insert(id, operation.clone()));
        let done = Box::new(move |result| {
            ASKING.with_borrow_mut(|asking| asking.remove(&id));
            let _ = sender.send(Event::Done(result));
        });
        start(&operation, &running, done);
    });
    let (mut asked, mut given_up) = (false, false);
    loop {
        let event = receiver.recv();
        match event.map_err(|_| Error::Other("It could not be connected".to_owned()))? {
            Event::Asked(mut question) => {
                if let Question::Login(login) = &mut question {
                    login.again = asked;
                    asked = true;
                }
                let answer = ask(question);
                given_up |= answer.is_none();
                on_loop(move || {
                    let operation = ASKING.with_borrow(|asking| asking.get(&id).cloned());
                    if let Some(operation) = operation {
                        reply(&operation, answer);
                    }
                });
            }
            Event::Done(Ok(value)) => return Ok(value),
            Event::Done(Err(_)) if given_up || cancellable.is_cancelled() => {
                return Err(Error::Cancelled);
            }
            // The user closed the desktop's own password dialog, and was told so by it.
            Event::Done(Err(error)) if error.matches(gio::IOErrorEnum::FailedHandled) => {
                return Err(Error::Denied);
            }
            Event::Done(Err(error)) => return Err(error.into()),
        }
    }
}

/// Hands on what `operation` asks.
fn listen<T: 'static>(operation: &gio::MountOperation, sender: &mpsc::Sender<Event<T>>) {
    // Unless they are stopped, GIO itself answers next that nobody handles these.
    let asked = sender.clone();
    operation.connect_ask_password(move |operation, message, user, domain, flags| {
        operation.stop_signal_emission_by_name("ask-password");
        let question = Question::Login(Login {
            message: message.to_owned(),
            user: user.to_owned(),
            domain: domain.to_owned(),
            needs_user: flags.contains(gio::AskPasswordFlags::NEED_USERNAME),
            needs_domain: flags.contains(gio::AskPasswordFlags::NEED_DOMAIN),
            can_be_guest: flags.contains(gio::AskPasswordFlags::ANONYMOUS_SUPPORTED),
            can_be_kept: flags.contains(gio::AskPasswordFlags::SAVING_SUPPORTED),
            again: false,
        });
        let _ = asked.send(Event::Asked(question));
    });
    let asked = sender.clone();
    let asking = operation.downgrade();
    operation.connect_local("ask-question", false, move |values| {
        if let Some(operation) = asking.upgrade() {
            operation.stop_signal_emission_by_name("ask-question");
        }
        let message = values.get(1).and_then(|value| value.get().ok());
        let choices = values.get(2).and_then(|value| value.get().ok());
        let _ = asked.send(Event::Asked(Question::Choice {
            message: message.unwrap_or_default(),
            choices: choices.unwrap_or_default(),
        }));
        None
    });
    // Programs still use it. Nothing is taken away from them, so that ends it.
    let used = operation.downgrade();
    operation.connect_local("show-processes", false, move |_| {
        if let Some(operation) = used.upgrade() {
            operation.stop_signal_emission_by_name("show-processes");
            glib::idle_add_local_once(move || {
                operation.reply(gio::MountOperationResult::Aborted);
            });
        }
        None
    });
}

fn reply(operation: &gio::MountOperation, answer: Option<Answer>) {
    let Some(answer) = answer else {
        operation.reply(gio::MountOperationResult::Aborted);
        return;
    };
    operation.set_anonymous(answer == Answer::Guest);
    match answer {
        Answer::Guest => {}
        Answer::Login {
            user,
            password,
            domain,
            keep,
        } => {
            operation.set_username(Some(&user));
            operation.set_password(Some(&password));
            operation.set_domain(Some(&domain));
            operation.set_password_save(if keep {
                gio::PasswordSave::Permanently
            } else {
                gio::PasswordSave::Never
            });
        }
        Answer::Choice(choice) => operation.set_choice(choice),
    }
    operation.reply(gio::MountOperationResult::Handled);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_folders_have_an_address_for_root() {
        let root = as_root(&Location::local("/etc/a b")).unwrap();
        assert_eq!(root.uri(), "admin:///etc/a%20b");
        assert_eq!(as_root(&Location::local("/")).unwrap().uri(), "admin:///");
        assert_eq!(as_root(&root), None);
        assert_eq!(as_user(&root), Some(Location::local("/etc/a b")));
        assert_eq!(as_user(&Location::local("/etc")), None);
    }

    #[test]
    fn what_cannot_be_mounted_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let there = Location::local(folder.path().join("missing"));
        assert!(mount(&there, &gio::Cancellable::new(), &mut |_| None).is_err());
        assert!(supports("file"));
        assert!(!supports("no-such-scheme"));
    }

    #[test]
    fn a_password_stays_out_of_logs() {
        let answer = Answer::Login {
            user: "me".to_owned(),
            password: "secret".to_owned(),
            domain: String::new(),
            keep: false,
        };
        assert_eq!(format!("{answer:?}"), "Login");
    }

    #[test]
    fn questions_are_answered_until_it_is_done() {
        let cancellable = gio::Cancellable::new();
        let run = |ask: Ask<'_>| {
            with_operation(&cancellable, ask, |operation, _, done| {
                let done = RefCell::new(Some(done));
                operation.connect_reply(move |operation, result| {
                    let password = operation.password();
                    if result == gio::MountOperationResult::Handled
                        && password.as_deref() != Some("right")
                    {
                        operation.emit_by_name::<()>(
                            "ask-password",
                            &[&"Who?", &"me", &"", &gio::AskPasswordFlags::NEED_PASSWORD],
                        );
                        return;
                    }
                    let failed = || glib::Error::new(gio::IOErrorEnum::FailedHandled, "");
                    if let Some(done) = done.take() {
                        done(password.map(|_| 7).ok_or_else(failed));
                    }
                });
                let choices = glib::StrV::from(["Trust", "Leave"]);
                operation.emit_by_name::<()>("ask-question", &[&"New here", &choices]);
            })
        };
        let mut asked = Vec::new();
        let got = run(&mut |question| {
            asked.push(question.clone());
            let password = match question {
                Question::Choice { choices, .. } => {
                    assert_eq!(choices, ["Trust", "Leave"]);
                    return Some(Answer::Choice(0));
                }
                Question::Login(login) if login.again => "right",
                Question::Login(_) => "wrong",
            };
            Some(Answer::Login {
                user: "me".to_owned(),
                password: password.to_owned(),
                domain: String::new(),
                keep: false,
            })
        });
        assert_eq!((got, asked.len()), (Ok(7), 3));
        assert_eq!(run(&mut |_| None), Err(Error::Cancelled));
    }

    /// Emits a signal and gives the replies to it within a moment.
    fn replies(
        ask: Ask<'_>,
        emit: impl Fn(&gio::MountOperation) + Send + 'static,
    ) -> Vec<gio::MountOperationResult> {
        let cancellable = gio::Cancellable::new();
        let replies = with_operation(&cancellable, ask, move |operation, _, done| {
            let replies = std::rc::Rc::new(RefCell::new(Vec::new()));
            let heard = replies.clone();
            operation.connect_reply(move |_, result| heard.borrow_mut().push(result));
            emit(operation);
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                done(Ok(replies.take()));
            });
        });
        replies.unwrap()
    }

    #[test]
    fn nobody_but_the_user_answers_a_question() {
        let mut ask = |_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            Some(Answer::Guest)
        };
        let asked = replies(&mut ask, |operation| {
            let flags = gio::AskPasswordFlags::NEED_PASSWORD;
            operation.emit_by_name::<()>("ask-password", &[&"Who?", &"", &"", &flags]);
        });
        assert_eq!(asked, [gio::MountOperationResult::Handled]);
        let asked = replies(&mut ask, |operation| {
            let choices = glib::StrV::from(["Trust", "Leave"]);
            operation.emit_by_name::<()>("ask-question", &[&"New here", &choices]);
        });
        assert_eq!(asked, [gio::MountOperationResult::Handled]);
    }
}
