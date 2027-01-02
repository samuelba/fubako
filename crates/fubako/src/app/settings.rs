//! The settings, in a dialog over the window. What is chosen counts at once.

mod shortcuts;
mod view;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use iced::Task;
use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable::unfocus;
use iced::widget::{Id, operation};

use super::prompt::{Event, Prompt};
use super::{App, Message, icons};
use crate::desktop::default::{self, Folders};
use crate::desktop::terminal::{Known, Terminal, Words};
use crate::storage::settings::{Action, Appearance, For, MenuPart, Settings, Tool, Typing};
use crate::work;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Toolbar,
    Files,
    Shortcuts,
    Terminal,
    Actions,
    Desktop,
    About,
}

#[derive(Debug, Clone)]
pub enum Edit {
    Show(Section),
    Appearance(Appearance),
    SystemIcons(bool),
    /// Whether the toolbar has this button.
    Tool(Tool, bool),
    Typing(Typing),
    ClickRenames(bool),
    CompleteFiles(bool),
    RememberViews(bool),
    Hidden(bool),
    Thumbnails(bool),
    Sync(bool),
    Shortcut(shortcuts::Edit),
    Terminal(Terminal),
    /// The user's own command for a terminal, as typed so far.
    Command(String),
    CommandDone,
    /// Whether context menus have this part.
    MenuPart(MenuPart, bool),
    /// Changes the action with this number, or makes a new one.
    Action(Option<usize>),
    ActionName(String),
    ActionCommand(String),
    ActionFor(For),
    ActionEndings(String),
    ActionDone,
    ActionLeft,
    ActionGone(usize),
    /// Whether folders open in Fubako.
    Default(bool),
    /// Whether Fubako stands in for COSMIC Files.
    Cosmic(bool),
    /// Whether other programs have files chosen in Fubako.
    Dialogs(bool),
    Stands(Standing, Option<String>),
}

/// What Fubako is to the desktop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    installed: bool,
    default: bool,
    /// Whether it stands in for COSMIC Files; `None` on other desktops.
    cosmic: Option<bool>,
    dialogs: bool,
}

impl Standing {
    fn of(folders: &Folders) -> Self {
        Self {
            installed: folders.is_installed(),
            default: folders.is_set(),
            cosmic: folders.is_cosmic().then(|| folders.is_for_cosmic()),
            dialogs: folders.has_dialogs(),
        }
    }
}

/// An action that is being made or changed.
#[derive(Debug, Clone, Default)]
struct Draft {
    /// Its number, unless it is new.
    index: Option<usize>,
    action: Action,
    endings: String,
}

impl Draft {
    fn of(index: Option<usize>, action: Action) -> Self {
        Self {
            index,
            endings: action.endings.join(", "),
            action,
        }
    }

    /// Why it cannot be kept as it is.
    fn objection(&self) -> Option<String> {
        if self.action.name.trim().is_empty() {
            return Some("It needs a name".to_owned());
        }
        objection(&self.action.command, self.action.shown_for)
    }

    fn done(&self) -> Action {
        let endings = self.endings.split([',', ' ']);
        let endings = endings.map(|it| it.trim_start_matches(['*', '.']));
        Action {
            name: self.action.name.trim().to_owned(),
            command: self.action.command.trim().to_owned(),
            shown_for: self.action.shown_for,
            endings: endings
                .filter(|it| !it.is_empty())
                .map(str::to_owned)
                .collect(),
        }
    }
}

fn show<T: Ord>(hidden: &mut BTreeSet<T>, what: T, shown: bool) {
    if shown {
        hidden.remove(&what);
    } else {
        hidden.insert(what);
    }
}

/// Why a command line cannot be run for such files.
fn objection(line: &str, shown_for: For) -> Option<String> {
    if line.trim().is_empty() {
        return Some("It needs a command".to_owned());
    }
    let file = [PathBuf::from("/file")];
    let files: &[PathBuf] = match shown_for {
        For::Background => &[],
        _ => &file,
    };
    let folder = Path::new("/");
    Words { folder, files }.fill(line).err()
}

#[derive(Debug)]
pub struct Panel {
    section: Section,
    /// The terminals there are.
    terminals: Vec<Known>,
    command: String,
    draft: Option<Draft>,
    recording: Option<shortcuts::Recording>,
    /// `None` until it is known.
    standing: Option<Standing>,
    /// It is being changed.
    busy: bool,
    error: Option<String>,
}

impl Panel {
    fn new(section: Section, settings: &Settings, busy: bool) -> Self {
        let known = Known::ALL.into_iter();
        Self {
            section,
            terminals: known.filter(|known| known.is_installed()).collect(),
            command: match &settings.terminal {
                Terminal::Custom(line) => line.clone(),
                _ => String::new(),
            },
            draft: None,
            recording: None,
            standing: None,
            busy,
            error: None,
        }
    }

    /// An action is being changed, which Enter ends.
    pub fn is_editing(&self) -> bool {
        self.draft.is_some()
    }

    /// Leaves the action or the keys that are being changed as they were, if there are any.
    pub fn stop_editing(&mut self) -> bool {
        self.draft.take().is_some() || self.recording.take().is_some()
    }
}

pub fn command_field() -> Id {
    Id::new("terminal-command")
}

pub fn name_field() -> Id {
    Id::new("action-name")
}

/// Changes what Fubako is to the desktop, and tells what it is then.
async fn change(
    what: impl FnOnce(&Folders) -> Result<(), String> + Send + 'static,
) -> (Standing, Option<String>) {
    let done = work::run(move || {
        let folders = Folders::here()?;
        let done = what(&folders);
        Some((Standing::of(&folders), done.err()))
    });
    let Some((standing, error)) = done.await.flatten() else {
        let told = "This does not work here".to_owned();
        return (Standing::default(), Some(told));
    };
    default::tell_bus().await;
    (standing, error)
}

fn standing() -> Option<Standing> {
    Folders::here().map(|folders| Standing::of(&folders))
}

impl App {
    pub(super) fn show_settings(&mut self, section: Section) -> Task<Message> {
        self.settings.refresh();
        self.rebind();
        self.restyle();
        let busy = self.changing_desktop;
        let panel = Panel::new(section, &self.settings, busy);
        let number = self.show_prompt(Prompt::Settings(Box::new(panel)));
        let icons = if self.settings.system_icons && self.icons.is_none() {
            icons::load_theme()
        } else {
            Task::none()
        };
        // How it stands is told once the change is done.
        if busy {
            return Task::batch([operate(unfocus()), icons]);
        }
        let stands = Task::perform(work::run(standing), move |standing| {
            let standing = standing.flatten().unwrap_or_default();
            Message::Prompt(number, Event::Setting(Edit::Stands(standing, None)))
        });
        Task::batch([operate(unfocus()), icons, stands])
    }

    pub(super) fn change_setting(&mut self, edit: Edit) -> Task<Message> {
        match edit {
            Edit::Appearance(appearance) => {
                self.settings.change(|it| it.appearance = appearance);
                self.restyle();
            }
            Edit::SystemIcons(on) => {
                self.settings.change(|it| it.system_icons = on);
                if on {
                    return icons::load_theme();
                }
            }
            Edit::Tool(tool, shown) => {
                self.settings
                    .change(|it| show(&mut it.hidden_tools, tool, shown));
            }
            Edit::MenuPart(part, shown) => {
                self.settings
                    .change(|it| show(&mut it.hidden_entries, part, shown));
            }
            Edit::Typing(typing) => {
                self.end_typing();
                self.settings.change(|it| it.typing = typing);
            }
            Edit::ClickRenames(on) => self.settings.change(|it| it.click_renames = on),
            Edit::CompleteFiles(on) => self.settings.change(|it| it.complete_files = on),
            Edit::RememberViews(on) => self.settings.change(|it| it.remember_views = on),
            Edit::Hidden(on) => {
                if on != self.settings.show_hidden {
                    return self.toggle_hidden();
                }
            }
            Edit::Thumbnails(on) => self.settings.change(|it| it.thumbnails = on),
            Edit::Sync(on) => self.settings.change(|it| it.sync = on),
            Edit::Shortcut(edit) => self.change_shortcut(edit),
            Edit::Terminal(terminal) => {
                let own = matches!(terminal, Terminal::Custom(_));
                if own && self.panel().is_none_or(|it| !it.command_works()) {
                    // It counts once there is a command that works.
                    return operation::focus(command_field());
                }
                self.settings.change(|it| it.terminal = terminal.clone());
            }
            Edit::CommandDone => {
                if let Some(line) = self.panel().filter(|it| it.command_works()) {
                    let terminal = Terminal::Custom(line.command.trim().to_owned());
                    self.settings.change(|it| it.terminal = terminal.clone());
                }
            }
            Edit::Action(index) => {
                let known = index.and_then(|index| self.settings.actions.get(index));
                let draft = Draft::of(index, known.cloned().unwrap_or_default());
                if let Some(panel) = self.panel() {
                    panel.draft = Some(draft);
                }
                return operation::focus(name_field());
            }
            Edit::ActionDone => self.keep_action(),
            Edit::ActionGone(index) => {
                let gone = self.settings.actions.get(index).cloned();
                // Another window may have changed their order.
                self.settings.change(|it| {
                    let index = it.actions.iter().position(|it| Some(it) == gone.as_ref());
                    if let Some(index) = index {
                        it.actions.remove(index);
                    }
                });
            }
            Edit::Default(on) => {
                return self.change_desktop(
                    move |folders| {
                        if on { folders.set() } else { folders.unset() }
                    },
                );
            }
            Edit::Cosmic(on) => {
                return self.change_desktop(move |folders| {
                    if on {
                        folders.stand_in_for_cosmic()
                    } else {
                        folders.leave_cosmic()
                    }
                });
            }
            Edit::Dialogs(on) => {
                return self.change_desktop(move |folders| {
                    if on {
                        folders.take_dialogs()
                    } else {
                        folders.leave_dialogs().map(|()| default::restart_portal())
                    }
                });
            }
            edit => {
                if let Some(panel) = self.panel() {
                    panel.update(edit);
                }
            }
        }
        Task::none()
    }

    fn panel(&mut self) -> Option<&mut Panel> {
        match &mut self.prompt {
            Some(Prompt::Settings(panel)) => Some(panel),
            _ => None,
        }
    }

    fn keep_action(&mut self) {
        let Some(panel) = self.panel() else {
            return;
        };
        let Some(draft) = panel.draft.take_if(|draft| draft.objection().is_none()) else {
            return;
        };
        let action = draft.done();
        let old = draft
            .index
            .and_then(|index| self.settings.actions.get(index).cloned());
        self.settings.change(|it| {
            let same = it.actions.iter_mut().find(|it| Some(&**it) == old.as_ref());
            match same {
                Some(same) => *same = action.clone(),
                None => it.actions.push(action.clone()),
            }
        });
    }

    fn change_desktop(
        &mut self,
        what: impl FnOnce(&Folders) -> Result<(), String> + Send + 'static,
    ) -> Task<Message> {
        if self.changing_desktop {
            return Task::none();
        }
        self.changing_desktop = true;
        if let Some(panel) = self.panel() {
            panel.busy = true;
        }
        Task::perform(change(what), |(standing, error)| {
            Message::DesktopChanged(standing, error)
        })
    }

    /// The dialog may have been closed meanwhile, or opened again.
    pub(super) fn desktop_changed(
        &mut self,
        standing: Standing,
        error: Option<String>,
    ) -> Task<Message> {
        self.changing_desktop = false;
        match (self.panel(), error) {
            (Some(panel), error) => panel.update(Edit::Stands(standing, error)),
            (None, Some(error)) => return self.toast(error),
            (None, None) => {}
        }
        Task::none()
    }
}

impl Panel {
    fn command_works(&self) -> bool {
        objection(&self.command, For::Background).is_none()
    }

    fn update(&mut self, edit: Edit) {
        match (edit, &mut self.draft) {
            (Edit::Show(section), _) => {
                self.section = section;
                self.draft = None;
                self.recording = None;
            }
            (Edit::Command(line), _) => self.command = line,
            (Edit::Stands(standing, error), _) => {
                self.standing = Some(standing);
                self.busy = false;
                self.error = error;
            }
            (Edit::ActionLeft, draft) => *draft = None,
            (Edit::ActionName(name), Some(draft)) => draft.action.name = name,
            (Edit::ActionCommand(line), Some(draft)) => draft.action.command = line,
            (Edit::ActionFor(shown_for), Some(draft)) => draft.action.shown_for = shown_for,
            (Edit::ActionEndings(endings), Some(draft)) => draft.endings = endings,
            _ => {}
        }
    }
}

#[cfg(test)]
pub fn sections() -> [(Section, &'static str); 8] {
    [
        (Section::Appearance, "appearance"),
        (Section::Toolbar, "toolbar"),
        (Section::Files, "files"),
        (Section::Shortcuts, "shortcuts"),
        (Section::Terminal, "terminal"),
        (Section::Actions, "actions"),
        (Section::Desktop, "desktop"),
        (Section::About, "about"),
    ]
}

#[cfg(test)]
pub fn record(command: super::keys::Command) -> Edit {
    Edit::Shortcut(shortcuts::Edit::Record(command))
}

#[cfg(test)]
pub fn on_cosmic() -> Standing {
    Standing {
        installed: true,
        default: true,
        cosmic: Some(false),
        dialogs: false,
    }
}

#[cfg(test)]
mod tests;
