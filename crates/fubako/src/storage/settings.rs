//! What the user chose, kept in `~/.config/fubako/settings.ron`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fubako_archive::{Codec, New};
use fubako_core::Entry;
use serde::{Deserialize, Serialize};

use crate::desktop::terminal::Terminal;
use crate::storage::views::View;
use crate::storage::{paths, store};

const FILE: &str = "settings.ron";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // each is a choice of its own
pub struct Settings {
    pub appearance: Appearance,
    /// How a folder looks until it is changed there.
    pub view: View,
    /// Folders keep the look they were given.
    pub remember_views: bool,
    pub show_hidden: bool,
    pub sidebar: bool,
    /// What is in the selected file shows beside the files.
    pub preview: bool,
    pub preview_width: f32,
    /// The part of the width the left of two panes gets.
    pub pane_share: f32,
    /// Files show what is in them in place of an icon.
    pub thumbnails: bool,
    /// Files show how they are synced.
    pub sync: bool,
    /// Files have the icons of the desktop's theme in place of Fubako's.
    pub system_icons: bool,
    /// The buttons that are left out of the toolbar.
    pub hidden_tools: BTreeSet<Tool>,
    pub typing: Typing,
    /// A click on the name of the selected file renames it.
    pub click_renames: bool,
    /// The path bar completes the names of files too, not only of folders.
    pub complete_files: bool,
    pub terminal: Terminal,
    /// The kind of archive made last.
    pub packing: Packing,
    /// The user's own entries in the context menu.
    pub actions: Vec<Action>,
    /// Fubako's entries that are left out of context menus.
    pub hidden_entries: BTreeSet<MenuPart>,
    /// The keys of the commands that do not have the usual ones, by their names.
    pub shortcuts: BTreeMap<String, Vec<String>>,
    /// The addresses of the servers used last, without passwords.
    pub servers: Vec<String>,
    /// Looks for a newer Fubako every day.
    pub daily_look: bool,
    /// The release the user does not want to hear of again.
    pub skipped: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            view: View::default(),
            remember_views: true,
            show_hidden: false,
            sidebar: true,
            preview: false,
            preview_width: 320.0,
            pane_share: 0.5,
            thumbnails: true,
            sync: true,
            system_icons: false,
            hidden_tools: BTreeSet::new(),
            typing: Typing::default(),
            click_renames: false,
            complete_files: false,
            terminal: Terminal::default(),
            packing: Packing::default(),
            actions: Vec::new(),
            hidden_entries: BTreeSet::new(),
            shortcuts: BTreeMap::new(),
            servers: Vec::new(),
            daily_look: true,
            skipped: None,
        }
    }
}

/// A button of the toolbar that can be left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Tool {
    Sidebar,
    NewTab,
    Terminal,
    Search,
    Icons,
    List,
    Panes,
    Preview,
}

impl Tool {
    /// In their order from left to right.
    pub const ALL: [Self; 8] = [
        Self::Sidebar,
        Self::NewTab,
        Self::Terminal,
        Self::Search,
        Self::Icons,
        Self::List,
        Self::Panes,
        Self::Preview,
    ];
}

/// The kinds of archives there are to choose from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Packing {
    #[default]
    Zip,
    Seven,
    TarGz,
    TarXz,
    TarZst,
}

impl Packing {
    pub const ALL: [Self; 5] = [
        Self::Zip,
        Self::Seven,
        Self::TarGz,
        Self::TarXz,
        Self::TarZst,
    ];

    pub fn kind(self) -> New {
        match self {
            Self::Zip => New::Zip,
            Self::Seven => New::Seven,
            Self::TarGz => New::Tar(Some(Codec::Gzip)),
            Self::TarXz => New::Tar(Some(Codec::Xz)),
            Self::TarZst => New::Tar(Some(Codec::Zstd)),
        }
    }

    pub fn extension(self) -> &'static str {
        fubako_archive::extension(self.kind())
    }

    pub fn can_be_locked(self) -> bool {
        matches!(self, Self::Zip | Self::Seven)
    }
}

/// What can be left out of context menus. The entries that are always there are the basic ones, and
/// those that only show where they are needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MenuPart {
    Run,
    RunInTerminal,
    OpenInEditor,
    NewTab,
    OtherPane,
    NewWindow,
    OpenWith,
    Terminal,
    Root,
    CopyPath,
    Across,
    SendTo,
    Duplicate,
    MakeLink,
    Compress,
    Syncthing,
    Pin,
    Favorite,
    Bookmark,
    View,
    SortBy,
}

impl MenuPart {
    /// In their order from top to bottom.
    pub const ALL: [Self; 21] = [
        Self::Run,
        Self::RunInTerminal,
        Self::OpenInEditor,
        Self::NewTab,
        Self::OtherPane,
        Self::NewWindow,
        Self::OpenWith,
        Self::Terminal,
        Self::Root,
        Self::CopyPath,
        Self::Across,
        Self::SendTo,
        Self::Duplicate,
        Self::MakeLink,
        Self::Compress,
        Self::Syncthing,
        Self::Pin,
        Self::Favorite,
        Self::Bookmark,
        Self::View,
        Self::SortBy,
    ];
}

/// An entry of the context menu that starts a program.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Action {
    pub name: String,
    /// A command line, with `{files}` for all files, `{file}` for the first and `{dir}` for the
    /// folder. No shell reads it.
    pub command: String,
    #[serde(default)]
    pub shown_for: For,
    /// If there are any, files must end with one of them, as `png`.
    #[serde(default)]
    pub endings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum For {
    /// Files and folders.
    #[default]
    Everything,
    Files,
    Folders,
    /// The folder shown, by its background.
    Background,
}

impl Action {
    /// Whether it is meant for all of `files`.
    pub fn fits(&self, files: &[&Entry]) -> bool {
        let kind = |file: &Entry| match self.shown_for {
            For::Everything => true,
            For::Files => !file.is_folder(),
            For::Folders => file.is_folder(),
            For::Background => false,
        };
        let ends = |file: &Entry| {
            let extension = file.extension();
            let is = |ending: &String| {
                extension
                    .as_deref()
                    .is_some_and(|own| own.eq_ignore_ascii_case(ending.trim_start_matches('.')))
            };
            self.endings.is_empty() || self.endings.iter().any(is)
        };
        files.iter().all(|file| kind(file) && ends(file))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

/// What typing in a folder does with its names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Typing {
    /// Goes to the first match.
    Jump,
    /// Shows only the matches.
    #[default]
    Filter,
}

impl Settings {
    pub fn load() -> Self {
        paths::config(FILE)
            .and_then(|path| store::read(&path))
            .unwrap_or_default()
    }

    /// Takes over what other windows changed. How this one looks right now stays.
    pub fn refresh(&mut self) {
        let kept = paths::config(FILE).and_then(|path| store::read(&path));
        if let Some(kept) = kept {
            self.take_over(kept);
        }
    }

    /// The release that was skipped, maybe in another window.
    pub fn refresh_skipped(&mut self) {
        let kept = paths::config(FILE).and_then(|path| store::read::<Self>(&path));
        if let Some(kept) = kept {
            self.skipped = kept.skipped;
        }
    }

    fn take_over(&mut self, kept: Self) {
        *self = Self {
            view: self.view,
            show_hidden: self.show_hidden,
            sidebar: self.sidebar,
            preview: self.preview,
            preview_width: self.preview_width,
            pane_share: self.pane_share,
            ..kept
        };
    }

    /// Changes the settings here and in the file, where another window may have changed others.
    pub fn change(&mut self, change: impl Fn(&mut Self)) {
        self.change_with(paths::config(FILE).as_deref(), change);
    }

    fn change_with(&mut self, path: Option<&Path>, change: impl Fn(&mut Self)) {
        let before = self.clone();
        change(self);
        let Some(path) = path else {
            return;
        };
        let mut kept = store::read(path).unwrap_or(before);
        change(&mut kept);
        if let Err(error) = store::save(path, &kept) {
            tracing::warn!(%error, "settings not saved");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_files_load_with_defaults_for_what_is_new() {
        let settings: Settings = ron::from_str("(show_hidden: true)").unwrap();
        assert!(settings.show_hidden && settings.sidebar && settings.remember_views);
    }

    #[test]
    fn two_windows_change_settings_together() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FILE);
        let mut windows = [Settings::default(), Settings::default()];
        windows[0].change_with(Some(&path), |settings| settings.sidebar = false);
        windows[1].change_with(Some(&path), |settings| settings.sync = false);
        let kept: Settings = store::read(&path).unwrap();
        assert!(!kept.sidebar && !kept.sync);
        windows[0].take_over(kept.clone());
        assert_eq!(windows[0], kept);
        windows[1].take_over(kept);
        assert!(windows[1].sidebar, "it is still open there");
    }

    #[test]
    fn the_first_change_is_kept_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FILE);
        let mut settings = Settings::default();
        settings.change_with(Some(&path), |it| it.actions.push(Action::default()));
        assert_eq!(settings.actions.len(), 1);
        assert_eq!(store::read::<Settings>(&path).unwrap(), settings);
    }

    #[test]
    fn settings_round_trip() {
        let settings = Settings {
            appearance: Appearance::Light,
            hidden_tools: BTreeSet::from([Tool::NewTab, Tool::Terminal]),
            hidden_entries: BTreeSet::from([MenuPart::Root]),
            typing: Typing::Jump,
            click_renames: true,
            complete_files: true,
            packing: Packing::TarZst,
            actions: vec![Action {
                name: "Resize".to_owned(),
                command: "mogrify -resize 50% {files}".to_owned(),
                shown_for: For::Files,
                endings: vec!["png".to_owned()],
            }],
            shortcuts: BTreeMap::from([("reload".to_owned(), vec!["Ctrl+Shift+R".to_owned()])]),
            ..Settings::default()
        };
        let text = ron::ser::to_string(&settings).unwrap();
        assert_eq!(ron::from_str::<Settings>(&text).unwrap(), settings);
    }
}
