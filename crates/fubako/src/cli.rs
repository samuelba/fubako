//! The command line.

use clap::Parser;
use fubako_core::{Location, complete};

/// A file manager for Linux
#[derive(Debug, Parser)]
#[command(name = "fubako", version, about)]
pub struct Cli {
    /// Folders to open, each in a tab: paths or addresses such as <smb://nas/photos>
    #[arg(value_name = "LOCATION")]
    pub locations: Vec<String>,
    /// Show the given files selected in their folder instead
    #[arg(long)]
    pub select: bool,
}

/// What to open: the folders, and the files to select in the first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Opening {
    pub folders: Vec<Location>,
    pub selected: Vec<Location>,
}

impl Cli {
    /// Reads the locations relative to `current`. Files open their folder and are selected.
    pub fn opening(&self, current: &Location) -> Opening {
        let mut opening = Opening::default();
        let locations = self.locations.iter();
        for location in locations.filter_map(|text| locate(text, current)) {
            let file = self.select || location.path().is_some_and(std::path::Path::is_file);
            match location.parent().filter(|_| file) {
                Some(parent) => {
                    if !opening.folders.contains(&parent) {
                        opening.folders.push(parent);
                    }
                    opening.selected.push(location);
                }
                None => opening.folders.push(location),
            }
        }
        opening
    }
}

/// The shell has already filled in `~` and variables, so a name is taken as it is.
fn locate(text: &str, current: &Location) -> Option<Location> {
    if text.contains("://") {
        return complete::resolve(text, current);
    }
    let folder = current.path()?;
    Some(Location::local(folder.join(text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opening(arguments: &[&str], current: &str) -> Opening {
        let cli = Cli::parse_from(["fubako"].iter().chain(arguments));
        cli.opening(&Location::local(current))
    }

    #[test]
    fn folders_open_in_tabs() {
        let opening = opening(&["/etc", "sub", "smb://nas/a", "$HOME"], "/now");
        let folders = [
            Location::local("/etc"),
            Location::local("/now/sub"),
            Location::from_uri("smb://nas/a").unwrap(),
            Location::local("/now/$HOME"),
        ];
        assert_eq!(opening.folders, folders);
        assert!(opening.selected.is_empty());
    }

    #[test]
    fn files_are_selected_in_their_folder() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.txt"), "").unwrap();
        let path = folder.path().to_str().unwrap();
        let opening = opening(&["a.txt"], path);
        assert_eq!(opening.folders, [Location::local(path)]);
        assert_eq!(opening.selected, [Location::local(path).join("a.txt")]);
    }

    #[test]
    fn select_shows_a_folder_from_outside() {
        let opening = opening(&["--select", "/usr/lib", "/usr/bin"], "/");
        assert_eq!(opening.folders, [Location::local("/usr")]);
        assert_eq!(opening.selected.len(), 2);
    }
}
