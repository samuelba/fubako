//! Small RON files Fubako keeps between runs, always written whole.

use std::path::{Path, PathBuf};

use fubako_core::replace::write;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// What the file at `path` holds, or `None` when there is none or it cannot be read. What a file
/// that cannot be parsed held, such as one a newer Fubako wrote, is copied to `<file>.bak` first,
/// so the next save does not lose it; a later unreadable copy replaces an earlier one.
pub fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "cannot read");
            return None;
        }
    };
    let parsed = std::str::from_utf8(&bytes)
        .map_err(|error| error.to_string())
        .and_then(|text| ron::from_str(text).map_err(|error| error.to_string()));
    parsed
        .inspect_err(|error| keep_aside(path, &bytes, error))
        .ok()
}

/// Copies an unreadable file's `bytes` to `<file>.bak`. Copying rather than moving the file
/// leaves alone whatever another Fubako saves to `path` meanwhile.
pub fn keep_aside(path: &Path, bytes: &[u8], error: &str) {
    let mut backup = path.as_os_str().to_owned();
    backup.push(".bak");
    let backup = PathBuf::from(backup);
    tracing::warn!(
        path = %path.display(),
        backup = %backup.display(),
        %error,
        "cannot parse; keeping a copy and starting afresh"
    );
    if let Err(error) = write(&backup, bytes) {
        tracing::warn!(backup = %backup.display(), %error, "cannot keep a copy of the unreadable file");
    }
}

pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let text = ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default())
        .map_err(|error| error.to_string())?;
    write(path, &text).map_err(|error| format!("cannot save {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("fubako-store-{name}-{}", std::process::id()))
    }

    #[test]
    fn unreadable_files_are_kept_aside() {
        let folder = folder("aside");
        let path = folder.join("settings.ron");
        let backup = folder.join("settings.ron.bak");
        write(&path, "(folder: Some(\"/shots\"), oops").unwrap();
        assert_eq!(read::<Vec<u32>>(&path), None);
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "(folder: Some(\"/shots\"), oops"
        );
        save(&path, &vec![7u32]).unwrap();
        assert_eq!(read::<Vec<u32>>(&path), Some(vec![7]));
        assert!(backup.exists());

        assert_eq!(read::<String>(&path), None, "a value of another kind");
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            std::fs::read_to_string(&path).unwrap()
        );
        write(&path, [0xff, 0xfe, b'(']).unwrap();
        assert_eq!(read::<Vec<u32>>(&path), None);
        assert_eq!(std::fs::read(&backup).unwrap(), [0xff, 0xfe, b'(']);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn values_survive_a_round_trip_and_go_away() {
        let folder = folder("round-trip");
        let path = folder.join("value.ron");
        assert_eq!(read::<Vec<u32>>(&path), None);
        save(&path, &vec![1u32, 2, 3]).unwrap();
        assert_eq!(read::<Vec<u32>>(&path), Some(vec![1, 2, 3]));
        std::fs::remove_file(&path).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
