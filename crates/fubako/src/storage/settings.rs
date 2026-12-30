//! What the user chose, kept in `~/.config/fubako/settings.ron`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::storage::views::View;
use crate::storage::{paths, store};

const FILE: &str = "settings.ron";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    /// How a folder looks until it is changed there.
    pub view: View,
    /// Folders keep the look they were given.
    pub remember_views: bool,
    pub show_hidden: bool,
    pub sidebar: bool,
    pub typing: Typing,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            view: View::default(),
            remember_views: true,
            show_hidden: false,
            sidebar: true,
            typing: Typing::default(),
        }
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
    #[default]
    Jump,
    /// Shows only the matches.
    Filter,
}

impl Settings {
    pub fn load() -> Self {
        paths::config(FILE)
            .and_then(|path| store::read(&path))
            .unwrap_or_default()
    }

    /// Changes the settings here and in the file, where another window may have changed others.
    pub fn change(&mut self, change: impl Fn(&mut Self)) {
        change(self);
        if let Some(path) = paths::config(FILE) {
            self.change_in(&path, change);
        }
    }

    fn change_in(&self, path: &Path, change: impl Fn(&mut Self)) {
        let mut kept = store::read(path).unwrap_or_else(|| self.clone());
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
        let window = Settings::default();
        window.change_in(&path, |settings| settings.sidebar = false);
        window.change_in(&path, |settings| settings.show_hidden = true);
        let kept: Settings = store::read(&path).unwrap();
        assert!(!kept.sidebar && kept.show_hidden);
    }

    #[test]
    fn settings_round_trip() {
        let settings = Settings {
            appearance: Appearance::Light,
            typing: Typing::Filter,
            ..Settings::default()
        };
        let text = ron::ser::to_string(&settings).unwrap();
        assert_eq!(ron::from_str::<Settings>(&text).unwrap(), settings);
    }
}
