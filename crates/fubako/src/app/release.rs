//! Looking for a newer Fubako, and changing over to it.

use std::time::{Duration, SystemTime};

use fubako_ui::icon::Icon;
use fubako_ui::{space, widget};
use fubako_update::Version;
use iced::widget::{Space, button, container, row, text};
use iced::{Alignment, Background, Element, Length, Task};
use serde::{Deserialize, Serialize};

use super::keys::Command;
use super::{App, Message, style};
use crate::desktop::launch;
use crate::storage::{paths, store};
use crate::work;

/// How often to see whether a day is over. A timer for the whole day stops while the computer
/// sleeps.
pub const OFTEN: Duration = Duration::from_hours(1);
const FILE: &str = "release.ron";

#[derive(Debug, Clone)]
pub enum Step {
    /// Looks when the last time was a day ago.
    Due,
    /// The user asks.
    Look,
    Looked {
        asked: bool,
        found: Result<Option<Version>, String>,
    },
    Install,
    Installed(Result<(), String>),
    Restart,
    /// Opens the page that tells what is new.
    Read,
    /// Takes the notice away, for good if this release is not installed.
    Dismiss,
    Daily(bool),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Unknown,
    Looking,
    Latest,
    NotFound(String),
    Out(Version),
    Installing(Version),
    Failed(Version, String),
    /// It is in place, and starts with the next window.
    Installed(Version),
}

impl Stage {
    const fn version(&self) -> Option<&Version> {
        match self {
            Self::Unknown | Self::Looking | Self::Latest | Self::NotFound(_) => None,
            Self::Out(version)
            | Self::Installing(version)
            | Self::Failed(version, _)
            | Self::Installed(version) => Some(version),
        }
    }

    /// An update is on its way or in place, and nothing else matters until the restart.
    const fn is_settled(&self) -> bool {
        matches!(self, Self::Installing(_) | Self::Installed(_))
    }
}

/// What the last look found, for all windows.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    looked: Option<SystemTime>,
    latest: Option<Version>,
}

#[derive(Debug, Default)]
pub struct Release {
    pub stage: Stage,
    dismissed: bool,
    /// Whether this Fubako can replace itself. One from a package cannot.
    can_install: bool,
}

impl Release {
    pub fn new() -> Self {
        let program = launch::exe().ok().filter(|_| !cfg!(test));
        Self {
            can_install: program.is_some_and(|it| fubako_update::is_by_script(&it)),
            ..Self::default()
        }
    }
}

fn kept() -> Kept {
    paths::state(FILE)
        .and_then(|path| store::read(&path))
        .unwrap_or_default()
}

fn keep(found: Option<&Version>) {
    let kept = Kept {
        looked: Some(SystemTime::now()),
        latest: found.cloned(),
    };
    if let Some(path) = paths::state(FILE)
        && let Err(error) = store::save(&path, &kept)
    {
        tracing::warn!(%error, "it is not kept what the latest release is");
    }
}

fn look(asked: bool) -> Task<Message> {
    let look = || {
        let found = fubako_update::look().map_err(|error| error.to_string());
        if let Ok(found) = &found {
            keep(found.as_ref());
        }
        found
    };
    Task::perform(work::run(look), move |found| {
        let found = found.unwrap_or_else(|| Err("the look broke off".to_owned()));
        Message::Release(Step::Looked { asked, found })
    })
}

impl App {
    pub(super) fn update_release(&mut self, step: Step) -> Task<Message> {
        if self.choosing.is_some() {
            return Task::none();
        }
        match step {
            Step::Due => return self.look_when_due(),
            Step::Look if !self.release.stage.is_settled() => {
                self.release.stage = Stage::Looking;
                return look(true);
            }
            Step::Looked { asked, found } => self.looked(asked, found),
            Step::Install => return self.install_release(),
            Step::Installed(done) => {
                let stage = std::mem::take(&mut self.release.stage);
                self.release.stage = match (stage, done) {
                    (Stage::Installing(version), Ok(())) => Stage::Installed(version),
                    (Stage::Installing(version), Err(error)) => Stage::Failed(version, error),
                    (stage, _) => stage,
                };
                self.release.dismissed = false;
            }
            Step::Restart => return self.restart(),
            Step::Read => {
                let Some(version) = self.release.stage.version() else {
                    return Task::none();
                };
                return self.follow_link(&fubako_update::page(version));
            }
            Step::Dismiss => {
                self.release.dismissed = true;
                if let Stage::Out(version) = &self.release.stage {
                    let skipped = version.to_string();
                    self.settings
                        .change(|settings| settings.skipped = Some(skipped.clone()));
                }
            }
            Step::Daily(on) => {
                self.settings.change(|settings| settings.daily_look = on);
                return self.look_when_due();
            }
            Step::Look => {}
        }
        Task::none()
    }

    /// Another window may have looked or installed meanwhile.
    fn look_when_due(&mut self) -> Task<Message> {
        let current = fubako_update::current();
        if cfg!(test) || self.release.stage.is_settled() {
            return Task::none();
        }
        let installed = fubako_update::installed().filter(|it| *it > current);
        if let Some(installed) = installed.filter(|_| self.release.can_install) {
            self.release.stage = Stage::Installed(installed);
            self.release.dismissed = false;
            return Task::none();
        }
        if !self.settings.daily_look {
            return Task::none();
        }
        let kept = kept();
        if fubako_update::is_due(kept.looked, SystemTime::now()) {
            return look(false);
        }
        if let Some(latest) = kept.latest.filter(|it| *it > current) {
            self.found_elsewhere(latest);
        }
        Task::none()
    }

    /// Another window found this release.
    fn found_elsewhere(&mut self, latest: Version) {
        let stage = &self.release.stage;
        if *stage != Stage::Looking && stage.version().is_none_or(|shown| latest > *shown) {
            self.looked(false, Ok(Some(latest)));
        }
    }

    fn looked(&mut self, asked: bool, found: Result<Option<Version>, String>) {
        if self.release.stage.is_settled() {
            return;
        }
        self.release.stage = match found {
            Ok(Some(version)) => {
                self.settings.refresh_skipped();
                let skipped = self.settings.skipped.as_deref();
                self.release.dismissed = skipped == Some(&*version.to_string());
                Stage::Out(version)
            }
            Ok(None) => Stage::Latest,
            Err(error) if asked => Stage::NotFound(error),
            Err(error) => {
                tracing::info!(%error, "cannot look for a newer release");
                return;
            }
        };
    }

    fn install_release(&mut self) -> Task<Message> {
        let (Stage::Out(version) | Stage::Failed(version, _)) = &self.release.stage else {
            return Task::none();
        };
        if !self.release.can_install {
            return Task::none();
        }
        let version = version.clone();
        self.release.stage = Stage::Installing(version.clone());
        self.release.dismissed = false;
        let install = move || match fubako_update::install(&version) {
            // Another window was faster.
            Ok(()) | Err(fubako_update::UpdateError::NotNewer(_)) => Ok(()),
            Err(error) => Err(error.to_string()),
        };
        Task::perform(work::run(install), |done| {
            let done = done.unwrap_or_else(|| Err("the update broke off".to_owned()));
            Message::Release(Step::Installed(done))
        })
    }

    /// Opens the same tabs in the Fubako that is in place now, and closes this one. Operations on
    /// files would end with it, so they come first.
    fn restart(&mut self) -> Task<Message> {
        if !self.jobs.is_empty() {
            return self.toast("Files are still being worked on".to_owned());
        }
        // The new one reads them as it starts.
        self.geometry.save();
        self.save_views()();
        let folders = self.tabs.iter().map(|tab| tab.location().clone());
        match launch::windows(&folders.collect::<Vec<_>>()) {
            Ok(()) => {
                self.prompt = None;
                self.confirm = None;
                Task::done(Message::Command(Command::Quit))
            }
            Err(error) => self.toast(format!("Fubako did not start again: {error}")),
        }
    }

    /// Tells of a newer Fubako under the toolbar, until that is taken away.
    pub(super) fn release_notice(&self) -> Option<Element<'_, Message>> {
        let palette = self.palette;
        self.release.stage.version()?;
        if self.release.dismissed {
            return None;
        }
        let words = self.release_words();
        let color = widget::distinct(palette.text, &words);
        let hide = match self.release.stage {
            Stage::Out(_) => "Skip this version",
            _ => "Hide",
        };
        let close = Some(Message::Release(Step::Dismiss));
        let content = row![
            style::icon(Icon::New, 16.0, palette.accent),
            text(words).size(13).color(color).width(Length::Fill),
            self.release_news(),
            self.release_action(),
            widget::small_icon_button(Icon::Close, hide, palette, close),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        let notice = container(content)
            .padding([space::XS, space::M])
            .style(move |_| container::Style {
                background: Some(Background::Color(palette.accent.scale_alpha(0.12))),
                ..container::Style::default()
            });
        Some(notice.into())
    }

    /// Leads to the page of the release, unless that is what the main button does.
    pub(super) fn release_news(&self) -> Element<'_, Message> {
        let palette = self.palette;
        if !matches!(self.release.stage, Stage::Out(_)) || !self.release.can_install {
            return Space::new().into();
        }
        button(text("What's New").size(13).color(palette.text))
            .padding([2.0, space::S])
            .style(widget::ghost(palette, None))
            .on_press(Message::Release(Step::Read))
            .into()
    }

    pub(super) fn release_words(&self) -> String {
        match &self.release.stage {
            Stage::Unknown => String::new(),
            Stage::Looking => "Looking for updates…".to_owned(),
            Stage::Latest => "This is the latest version".to_owned(),
            Stage::NotFound(error) => format!("No answer: {error}"),
            Stage::Out(version) => format!("Fubako {version} is out"),
            Stage::Installing(version) => format!("Installing Fubako {version}…"),
            Stage::Failed(version, error) => {
                format!("Fubako {version} is not installed: {error}")
            }
            Stage::Installed(version) => format!("Fubako {version} is ready"),
        }
    }

    pub(super) fn release_action(&self) -> Element<'_, Message> {
        let palette = self.palette;
        let (label, step) = match &self.release.stage {
            Stage::Out(_) if self.release.can_install => ("Update", Step::Install),
            Stage::Out(_) => ("Get It", Step::Read),
            Stage::Failed(..) => ("Try Again", Step::Install),
            Stage::Installed(_) => ("Restart", Step::Restart),
            _ => return Space::new().into(),
        };
        button(text(label).size(13).color(palette.accent_text))
            .padding([2.0, space::S])
            .style(widget::ghost(palette, Some(palette.surface[2])))
            .on_press(Message::Release(step))
            .into()
    }

    pub(super) fn can_look(&self) -> bool {
        self.release.stage != Stage::Looking && !self.release.stage.is_settled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::preview::demo;
    use fubako_ui::Palette;

    fn found(app: &mut App, version: Version) {
        let found = Ok(Some(version));
        let _ = app.update(Message::Release(Step::Looked {
            asked: false,
            found,
        }));
    }

    #[tokio::test]
    async fn a_release_that_was_skipped_is_not_shown_again() {
        let mut app = demo(Palette::DARK);
        assert!(app.release_notice().is_none());
        found(&mut app, Version::new(0, 2, 0));
        assert!(app.release_notice().is_some());
        let _ = app.update(Message::Release(Step::Dismiss));
        found(&mut app, Version::new(0, 2, 0));
        assert!(app.release_notice().is_none());
        found(&mut app, Version::new(0, 3, 0));
        assert!(app.release_notice().is_some());
    }

    #[tokio::test]
    async fn only_what_the_installer_made_replaces_itself() {
        let mut app = demo(Palette::DARK);
        found(&mut app, Version::new(0, 2, 0));
        let _ = app.update(Message::Release(Step::Install));
        assert_eq!(app.release.stage, Stage::Out(Version::new(0, 2, 0)));

        app.release.can_install = true;
        app.release.stage = Stage::Installing(Version::new(0, 2, 0));
        found(&mut app, Version::new(0, 3, 0));
        let failed = Step::Installed(Err("no space".to_owned()));
        let _ = app.update(Message::Release(failed));
        assert!(app.release_words().ends_with("not installed: no space"));
    }

    #[tokio::test]
    async fn a_window_shows_what_another_one_found() {
        let mut app = demo(Palette::DARK);
        app.release.stage = Stage::Latest;
        for (latest, shown) in [(2, 2), (3, 3), (2, 3)] {
            app.found_elsewhere(Version::new(0, latest, 0));
            assert_eq!(app.release.stage, Stage::Out(Version::new(0, shown, 0)));
        }
        app.release.stage = Stage::Looking;
        app.found_elsewhere(Version::new(0, 4, 0));
        assert_eq!(app.release.stage, Stage::Looking);
    }

    #[tokio::test]
    async fn a_failed_look_is_only_told_to_who_asked() {
        let mut app = demo(Palette::DARK);
        let look = |asked| {
            let found = Err("no network".to_owned());
            Message::Release(Step::Looked { asked, found })
        };
        let _ = app.update(look(false));
        assert_eq!(app.release.stage, Stage::Unknown);
        let _ = app.update(look(true));
        assert_eq!(app.release_words(), "No answer: no network");
        assert!(app.release_notice().is_none());
    }
}
