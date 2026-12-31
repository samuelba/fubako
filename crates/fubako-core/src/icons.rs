//! The desktop's icon theme: which picture it has for a kind of file, or a program.
//!
//! After the icon theme specification of freedesktop.org.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use gio::prelude::*;

use crate::thumbs::Picture;

const LAST: &str = "hicolor";
/// What the pictures of a theme are for; none is for anything.
type Contexts = &'static [&'static str];
const FILES: Contexts = &["MimeTypes", "Places"];
/// Some programs take a picture of a device or a setting.
const PROGRAMS: Contexts = &[];
/// Longer chains of themes than this are a mistake.
const MOST_THEMES: usize = 20;
/// As are more folders in one.
const MOST_FOLDERS: usize = 1000;

/// A theme and those it falls back to.
#[derive(Debug)]
pub struct Icons {
    themes: Vec<Theme>,
}

#[derive(Debug)]
struct Theme {
    folders: Vec<Folder>,
    /// By name, the pictures with the number of their folder.
    pictures: HashMap<String, Vec<(usize, PathBuf)>>,
}

/// For which size the pictures of a folder are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Folder {
    least: i32,
    most: i32,
    scale: i32,
}

impl Folder {
    fn read(index: &glib::KeyFile, group: &str, contexts: Contexts) -> Option<Self> {
        let number = |key| index.integer(group, key).ok();
        // A theme does not have to tell.
        if let Ok(context) = index.string(group, "Context")
            && !contexts.is_empty()
            && !contexts.iter().any(|it| context.eq_ignore_ascii_case(it))
        {
            return None;
        }
        let size = number("Size")?;
        let kind = index.string(group, "Type").ok();
        let (least, most) = match kind.as_deref() {
            Some("Fixed") => (size, size),
            Some("Scalable") => (
                number("MinSize").unwrap_or(size),
                number("MaxSize").unwrap_or(size),
            ),
            _ => {
                let near = number("Threshold").unwrap_or(2);
                (size.saturating_sub(near), size.saturating_add(near))
            }
        };
        Some(Self {
            least,
            most,
            scale: number("Scale").unwrap_or(1).clamp(1, 8),
        })
    }

    /// How far off its pictures are for this size and scale; 0 if they are meant for it.
    fn distance(self, size: i32, scale: i32) -> i32 {
        let pixels = |size: i32, scale: i32| size.saturating_mul(scale);
        let wanted = pixels(size, scale);
        let (least, most) = (
            pixels(self.least, self.scale),
            pixels(self.most, self.scale),
        );
        if wanted < least {
            least - wanted
        } else {
            (wanted - most).max(0)
        }
    }
}

impl Icons {
    /// The pictures for files of the theme the desktop uses now. Blocks while its folders are
    /// read.
    pub fn current() -> Option<Self> {
        Self::load(&chosen()?, &places(), FILES)
    }

    /// Those of programs, with the ones the programs bring themselves. Blocks like
    /// [`current`](Self::current).
    pub fn of_programs() -> Self {
        let places = places();
        let theme = chosen().and_then(|name| Self::load(&name, &places, PROGRAMS));
        let mut icons = theme.unwrap_or_else(|| Self {
            themes: Vec::from_iter(Theme::load(LAST, &places, PROGRAMS).map(|(theme, _)| theme)),
        });
        let loose = glib::system_data_dirs().into_iter();
        icons.themes.push(Theme::loose(
            loose.map(|it| it.join("pixmaps")).chain(places),
        ));
        icons
    }

    /// The theme with this name in one of `places`.
    fn load(name: &str, places: &[PathBuf], contexts: Contexts) -> Option<Self> {
        let mut themes = Vec::new();
        let mut known = HashSet::from([LAST.to_owned()]);
        // The last is next.
        let mut next = vec![name.to_owned()];
        while let Some(name) = next.pop() {
            if themes.len() == MOST_THEMES || !known.insert(name.clone()) {
                continue;
            }
            if let Some((theme, parents)) = Theme::load(&name, places, contexts) {
                themes.push(theme);
                next.extend(parents.into_iter().rev());
            }
        }
        if themes.is_empty() {
            return None;
        }
        themes.extend(Theme::load(LAST, places, contexts).map(|(theme, _)| theme));
        Some(Self { themes })
    }

    /// The picture for the first of `names` that there is one for, for this size in units of a
    /// window with this scale.
    pub fn find(&self, names: &[String], size: i32, scale: i32) -> Option<&Path> {
        self.themes.iter().find_map(|theme| {
            let mut names = names.iter();
            names.find_map(|name| theme.find(name, size, scale))
        })
    }
}

/// The folders themes are in.
fn places() -> Vec<PathBuf> {
    let mut places = vec![glib::home_dir().join(".icons")];
    places.push(glib::user_data_dir().join("icons"));
    places.extend(glib::system_data_dirs().iter().map(|it| it.join("icons")));
    places
}

impl Theme {
    /// The pictures that lie in `folders` for no theme.
    fn loose(folders: impl Iterator<Item = PathBuf>) -> Self {
        let mut theme = Self {
            folders: vec![Folder {
                least: 48,
                most: 48,
                scale: 1,
            }],
            pictures: HashMap::new(),
        };
        for folder in folders {
            theme.read(&folder, 0);
        }
        theme
    }

    fn load(name: &str, places: &[PathBuf], contexts: Contexts) -> Option<(Self, Vec<String>)> {
        const THEME: &str = "Icon Theme";
        if name.is_empty() || name.contains('/') || name == ".." {
            return None;
        }
        let index = places.iter().find_map(|place| {
            let index = glib::KeyFile::new();
            let file = place.join(name).join("index.theme");
            let read = index.load_from_file(file, glib::KeyFileFlags::NONE);
            read.is_ok().then_some(index)
        })?;
        let list = |key| -> Vec<String> {
            let list = index.string(THEME, key).unwrap_or_default();
            let names = list.split(',').map(str::trim);
            names
                .filter(|it| !it.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let mut theme = Self {
            folders: Vec::new(),
            pictures: HashMap::new(),
        };
        let mut known = HashSet::new();
        let folders = list("Directories").into_iter();
        for path in folders.chain(list("ScaledDirectories")).take(MOST_FOLDERS) {
            let is_inside = Path::new(&path)
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            if !is_inside || !known.insert(path.clone()) {
                continue;
            }
            let Some(folder) = Folder::read(&index, &path, contexts) else {
                continue;
            };
            let number = theme.folders.len();
            theme.folders.push(folder);
            for place in places {
                theme.read(&place.join(name).join(&path), number);
            }
        }
        Some((theme, list("Inherits")))
    }

    fn read(&mut self, folder: &Path, number: usize) {
        for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = file.path();
            let is_picture = path
                .extension()
                .is_some_and(|it| it == "svg" || it == "png");
            if let Some(name) = path.file_stem().and_then(|it| it.to_str())
                && is_picture
                && !name.ends_with("-symbolic")
            {
                let pictures = self.pictures.entry(name.to_owned()).or_default();
                pictures.push((number, path));
            }
        }
    }

    fn find(&self, name: &str, size: i32, scale: i32) -> Option<&Path> {
        let pictures = self.pictures.get(name)?.iter();
        let best = pictures.min_by_key(|(number, path)| {
            let folder = self.folders[*number];
            let is_drawn = path.extension().is_some_and(|it| it == "svg");
            // Of two that fit, the one drawn for this scale has the right details.
            let off = (folder.scale - scale).abs();
            (folder.distance(size, scale), off, !is_drawn)
        });
        best.map(|(_, path)| path.as_path())
    }
}

/// The colors of a picture that is not drawn from lines.
pub fn read(path: &Path) -> Option<Picture> {
    const MOST: u32 = 1024;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST);
    limits.max_image_height = Some(MOST);
    let mut reader = image::ImageReader::open(path).ok()?;
    reader.set_format(image::ImageFormat::Png);
    reader.limits(limits);
    let picture = reader.decode().ok()?.into_rgba8();
    Some(Picture {
        width: picture.width(),
        height: picture.height(),
        pixels: picture.into_raw(),
    })
}

/// The names of the pictures for files of this type, the best first.
pub fn names(content_type: &str) -> Vec<String> {
    let icon = gio::content_type_get_icon(content_type);
    let themed = icon.downcast_ref::<gio::ThemedIcon>();
    let names = themed.map(gio::ThemedIcon::names).unwrap_or_default();
    let names = names.iter().map(ToString::to_string);
    names.filter(|name| !name.ends_with("-symbolic")).collect()
}

/// The name of the theme the desktop uses.
fn chosen() -> Option<String> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let own = desktop.split(':').any(|name| name == "KDE");
    own.then(of_kde).flatten().or_else(of_gnome)
}

fn of_kde() -> Option<String> {
    let settings = glib::KeyFile::new();
    let file = glib::user_config_dir().join("kdeglobals");
    let read = settings.load_from_file(file, glib::KeyFileFlags::NONE);
    read.ok()?;
    let name = settings.string("Icons", "Theme").ok();
    // Plasma writes nothing for its own.
    Some(name.map_or_else(|| "breeze".to_owned(), Into::into))
}

/// Other desktops set this too, for GTK's programs.
fn of_gnome() -> Option<String> {
    const INTERFACE: &str = "org.gnome.desktop.interface";
    const KEY: &str = "icon-theme";
    // GIO ends the program when it is asked for settings that are not installed.
    let schema = gio::SettingsSchemaSource::default()?.lookup(INTERFACE, true)?;
    schema
        .has_key(KEY)
        .then(|| gio::Settings::new(INTERFACE).string(KEY).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    const MINE: &str = "[Icon Theme]\nName=Mine\nInherits=Base,Mine\n\
        Directories=16/mimes,48/mimes,any/places,16/apps\nScaledDirectories=16@2/mimes\n\
        [16/mimes]\nSize=16\nContext=MimeTypes\nType=Fixed\n\
        [16@2/mimes]\nSize=16\nScale=2\nContext=MimeTypes\nType=Fixed\n\
        [48/mimes]\nSize=48\nContext=mimetypes\n\
        [any/places]\nSize=64\nMinSize=16\nMaxSize=512\nType=Scalable\nContext=Places\n\
        [16/apps]\nSize=16\nContext=Applications\n";
    const BASE: &str = "[Icon Theme]\nName=Base\nDirectories=32\n[32]\nSize=32\nContext=Places\n";

    fn icons() -> (tempfile::TempDir, Icons) {
        let folder = tempfile::tempdir().unwrap();
        write(
            folder.path(),
            &[
                ("a/Mine/index.theme", MINE),
                ("a/Mine/16/mimes/text.png", ""),
                ("a/Mine/16@2/mimes/text.png", ""),
                ("a/Mine/48/mimes/text.png", ""),
                ("b/Mine/48/mimes/text-rust.png", ""),
                ("a/Mine/any/places/folder.svg", ""),
                ("a/Mine/any/places/home-symbolic.svg", ""),
                ("a/Mine/16/apps/fubako.png", ""),
                ("b/Base/index.theme", BASE),
                ("b/Base/32/trash.png", ""),
                ("b/Base/32/text.png", ""),
                ("b/hicolor/index.theme", BASE),
                ("b/hicolor/32/odd.png", ""),
            ],
        );
        let places = [folder.path().join("a"), folder.path().join("b")];
        let icons = Icons::load("Mine", &places, FILES).unwrap();
        (folder, icons)
    }

    #[test]
    fn the_nearest_size_and_theme_is_found() {
        let (folder, icons) = icons();
        let find = |names: &[&str], size, scale| {
            let names: Vec<_> = names.iter().map(|&it| it.to_owned()).collect();
            let path = icons.find(&names, size, scale)?;
            let path = path.strip_prefix(folder.path()).unwrap();
            Some(path.to_str().unwrap().to_owned())
        };
        for (names, size, scale, path) in [
            (&["text"] as &[_], 16, 1, "a/Mine/16/mimes/text.png"),
            (&["text"], 16, 2, "a/Mine/16@2/mimes/text.png"),
            (&["text"], 20, 1, "a/Mine/16/mimes/text.png"),
            (&["text"], 96, 1, "a/Mine/48/mimes/text.png"),
            (
                &["text-rust", "text"],
                16,
                1,
                "b/Mine/48/mimes/text-rust.png",
            ),
            (&["text-c", "text"], 48, 1, "a/Mine/48/mimes/text.png"),
            (&["folder"], 256, 2, "a/Mine/any/places/folder.svg"),
            (&["trash"], 16, 1, "b/Base/32/trash.png"),
            (&["odd"], 16, 1, "b/hicolor/32/odd.png"),
        ] {
            assert_eq!(find(names, size, scale).as_deref(), Some(path), "{names:?}");
        }
        for missing in ["fubako", "home-symbolic", "none"] {
            assert_eq!(find(&[missing], 16, 1), None);
        }
    }

    #[test]
    fn programs_have_pictures_of_their_own() {
        let (folder, _) = icons();
        let places = [folder.path().join("a"), folder.path().join("b")];
        let icons = Icons::load("Mine", &places, PROGRAMS).unwrap();
        let find = |name: &str| icons.find(&[name.to_owned()], 32, 1);
        assert!(find("fubako").is_some() && find("none").is_none());
        let loose = Theme::loose([folder.path().join("b/Base/32")].into_iter());
        assert!(loose.find("trash", 32, 1).is_some());
    }

    #[test]
    fn only_folders_of_the_theme_are_read_and_each_once() {
        let folder = tempfile::tempdir().unwrap();
        let index = "[Icon Theme]\nDirectories=16,16,../out,16/../../out\n[16]\nSize=16\n\
                     [../out]\nSize=16\n[16/../../out]\nSize=16\n";
        write(
            folder.path(),
            &[
                ("Mine/index.theme", index),
                ("Mine/16/text.png", ""),
                ("out/other.png", ""),
            ],
        );
        let (theme, _) = Theme::load("Mine", &[folder.path().to_owned()], FILES).unwrap();
        assert_eq!(theme.folders.len(), 1);
        assert!(theme.find("text", 16, 1).is_some() && theme.find("other", 16, 1).is_none());
    }

    #[test]
    fn a_theme_that_is_not_there_is_none() {
        let (folder, _) = icons();
        for name in ["Other", "", "..", "../a/Mine"] {
            assert!(Icons::load(name, &[folder.path().join("a")], FILES).is_none());
        }
    }

    #[test]
    fn pictures_are_read_unless_they_are_huge() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 4]))
            .save(&path)
            .unwrap();
        let picture = read(&path).unwrap();
        assert_eq!((picture.width, picture.height), (2, 1));
        assert_eq!(picture.pixels, [1, 2, 3, 4, 1, 2, 3, 4]);
        image::GrayImage::new(1025, 1).save(&path).unwrap();
        assert!(read(&path).is_none());
    }

    #[test]
    fn a_type_has_names_from_the_nearest_to_the_general() {
        let names = names("text/x-python");
        assert_eq!(names.first().map(String::as_str), Some("text-x-python"));
        assert!(names.iter().any(|name| name == "text-x-generic"));
        assert!(names.iter().all(|name| !name.ends_with("symbolic")));
    }
}
