//! How folders look, one by one, kept in `~/.local/state/fubako/views.ron`.

use std::path::{Path, PathBuf};

use fubako_core::Location;
use fubako_core::sort::{Sort, SortBy};
use serde::{Deserialize, Serialize};

use crate::storage::{paths, store};

const FILE: &str = "views.ron";
/// The folders remembered; the one changed longest ago goes first.
const MOST: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Grid,
    List,
}

/// The columns the list has beside the name, each known by what it sorts by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<SortBy>", into = "Vec<SortBy>")]
pub struct Columns(u16);

impl Columns {
    /// All there are to choose from, in their order in the list.
    pub const ALL: [SortBy; 9] = [
        SortBy::Size,
        SortBy::Type,
        SortBy::Modified,
        SortBy::Created,
        SortBy::Accessed,
        SortBy::Owner,
        SortBy::Group,
        SortBy::Permissions,
        SortBy::Octal,
    ];

    fn bit(column: SortBy) -> u16 {
        1 << column as u16
    }

    pub fn has(self, column: SortBy) -> bool {
        self.0 & Self::bit(column) != 0
    }

    /// With `column` if it was not there, and without it otherwise.
    #[must_use]
    pub fn toggled(self, column: SortBy) -> Self {
        Self(self.0 ^ Self::bit(column))
    }
}

impl Default for Columns {
    fn default() -> Self {
        vec![SortBy::Size, SortBy::Type, SortBy::Modified].into()
    }
}

impl From<Vec<SortBy>> for Columns {
    fn from(columns: Vec<SortBy>) -> Self {
        let chosen = columns.into_iter().filter(|it| Self::ALL.contains(it));
        Self(chosen.fold(0, |bits, column| bits | Self::bit(column)))
    }
}

impl From<Columns> for Vec<SortBy> {
    fn from(columns: Columns) -> Self {
        let all = Columns::ALL.into_iter();
        all.filter(|column| columns.has(*column)).collect()
    }
}

/// How a folder looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub mode: Mode,
    /// Steps into [`GRID_ICONS`].
    pub grid_zoom: usize,
    /// Steps into [`LIST_ICONS`].
    pub list_zoom: usize,
    pub sort: Sort,
    pub columns: Columns,
}

/// The sizes icons can have in the grid.
pub const GRID_ICONS: [f32; 7] = [48.0, 64.0, 80.0, 96.0, 128.0, 192.0, 256.0];
/// The sizes icons can have in the list.
pub const LIST_ICONS: [f32; 5] = [16.0, 20.0, 24.0, 32.0, 48.0];

impl Default for View {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            grid_zoom: 1,
            list_zoom: 1,
            sort: Sort::default(),
            columns: Columns::default(),
        }
    }
}

impl View {
    pub fn icon(&self) -> f32 {
        let size = |sizes: &[f32], zoom: usize| sizes[zoom.min(sizes.len() - 1)];
        match self.mode {
            Mode::Grid => size(&GRID_ICONS, self.grid_zoom),
            Mode::List => size(&LIST_ICONS, self.list_zoom),
        }
    }

    /// The view `steps` larger, or smaller when negative.
    #[must_use]
    pub fn zoomed(self, steps: isize) -> Self {
        let moved = |zoom: usize, sizes: usize| zoom.saturating_add_signed(steps).min(sizes - 1);
        match self.mode {
            Mode::Grid => Self {
                grid_zoom: moved(self.grid_zoom, GRID_ICONS.len()),
                ..self
            },
            Mode::List => Self {
                list_zoom: moved(self.list_zoom, LIST_ICONS.len()),
                ..self
            },
        }
    }
}

/// The folders that look other than the settings say, last changed last.
#[derive(Debug, Clone, Default)]
pub struct Views {
    folders: Vec<(String, View)>,
    path: Option<PathBuf>,
    /// The folders changed since the last save; `None` for one that looks as usual again.
    unsaved: Vec<(String, Option<View>)>,
}

impl Views {
    pub fn load() -> Self {
        paths::state(FILE).map_or_else(Self::default, |path| Self::load_from(&path))
    }

    fn load_from(path: &Path) -> Self {
        Self {
            folders: store::read(path).unwrap_or_default(),
            path: Some(path.to_owned()),
            unsaved: Vec::new(),
        }
    }

    pub fn get(&self, folder: &Location) -> Option<View> {
        let uri = folder.uri();
        let found = self.folders.iter().find(|(known, _)| *known == uri);
        found.map(|(_, view)| *view)
    }

    /// Remembers `view` for `folder`, or forgets the folder when `view` is `usual`.
    pub fn set(&mut self, folder: &Location, view: View, usual: View) {
        let uri = folder.uri();
        let view = (view != usual).then_some(view);
        self.unsaved.retain(|(changed, _)| *changed != uri);
        put(&mut self.folders, &uri, view);
        self.unsaved.push((uri, view));
    }

    /// Saves what changed, off the window's thread if so wished.
    pub fn save(&mut self) -> impl FnOnce() + Send + use<> {
        let changed = std::mem::take(&mut self.unsaved);
        let path = self.path.clone().filter(|_| !changed.is_empty());
        move || {
            let Some(path) = path else {
                return;
            };
            // Another window may have saved folders since.
            let mut folders = store::read(&path).unwrap_or_default();
            for (uri, view) in changed {
                put(&mut folders, &uri, view);
            }
            if let Err(error) = store::save(&path, &folders) {
                tracing::warn!(%error, "views not saved");
            }
        }
    }
}

fn put(folders: &mut Vec<(String, View)>, uri: &str, view: Option<View>) {
    folders.retain(|(known, _)| known != uri);
    folders.extend(view.map(|view| (uri.to_owned(), view)));
    let surplus = folders.len().saturating_sub(MOST);
    folders.drain(..surplus);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> View {
        View {
            mode: Mode::List,
            ..View::default()
        }
    }

    #[test]
    fn two_windows_remember_folders_together() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FILE);
        let (mut one, mut two) = (Views::load_from(&path), Views::load_from(&path));
        let (a, b) = (Location::local("/a"), Location::local("/b"));
        one.set(&a, list(), View::default());
        two.set(&b, list(), View::default());
        one.save()();
        two.save()();
        let views = Views::load_from(&path);
        assert_eq!((views.get(&a), views.get(&b)), (Some(list()), Some(list())));
        one.set(&a, View::default(), View::default());
        one.save()();
        assert_eq!(Views::load_from(&path).get(&a), None);
    }

    #[test]
    fn the_folder_changed_longest_ago_is_forgotten_first() {
        let mut views = Views::default();
        for index in 0..=MOST {
            views.set(
                &Location::local(format!("/{index}")),
                list(),
                View::default(),
            );
        }
        assert_eq!(views.get(&Location::local("/0")), None);
        assert!(views.get(&Location::local("/1")).is_some());
    }

    #[test]
    fn columns_are_kept_by_name() {
        let columns = Columns::default()
            .toggled(SortBy::Owner)
            .toggled(SortBy::Type);
        let view = View { columns, ..list() };
        let text = ron::to_string(&view).unwrap();
        assert!(text.contains("columns:[Size,Modified,Owner]"), "{text}");
        assert_eq!(ron::from_str::<View>(&text).unwrap(), view);
        let old: View = ron::from_str("(mode: List)").unwrap();
        assert_eq!(old, list());
        let none: Columns = ron::from_str("[Name]").unwrap();
        assert!(!none.has(SortBy::Name) && Vec::from(none).is_empty());
    }

    #[test]
    fn zoom_stops_at_its_ends() {
        let view = View::default();
        assert!(view.zoomed(1).icon() > view.icon());
        assert_eq!(view.zoomed(-9).grid_zoom, 0);
        assert_eq!(view.zoomed(99).icon(), 256.0);
        assert_eq!(list().zoomed(99).icon(), 48.0);
    }
}
