//! Small files written whole, so that a crash never leaves half of one behind.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Writes the file at `path`, or puts a new one in its place with the same permissions. A link
/// stays one, as dotfile managers make them, and the file it leads to is replaced.
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let permissions = std::fs::metadata(path).map(|old| old.permissions()).ok();
    let partial = write_beside(path, |file| {
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.write_all(bytes.as_ref())
    })?;
    std::fs::rename(&partial, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })
}

/// Numbers the temporary files of this process.
static WRITES: AtomicU32 = AtomicU32::new(0);

/// A new hidden file next to `path`, written by `fill` and flushed to disk. Each write gets its
/// own file, so two windows never write into one another's.
fn write_beside(
    path: &Path,
    fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "the path names no file")
    })?;
    let mut tries = 0;
    // A name already taken is left over from an earlier Fubako with the same process id.
    let (partial, mut file) = loop {
        let write = WRITES.fetch_add(1, Ordering::Relaxed);
        let partial = path.with_file_name(format!(
            ".{}.fubako-{}-{write}",
            name.to_string_lossy(),
            std::process::id()
        ));
        match std::fs::File::create_new(&partial) {
            Ok(file) => break (partial, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && tries < 8 => {
                tries += 1;
            }
            Err(error) => return Err(error),
        }
    };
    match fill(&mut file).and_then(|()| file.sync_all()) {
        Ok(()) => Ok(partial),
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("fubako-store-{name}-{}", std::process::id()))
    }

    #[test]
    fn saving_replaces_the_file_whole() {
        let folder = folder("whole");
        let path = folder.join("nested/colors.ron");
        write(&path, "one").unwrap();
        write(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn leftover_temporary_files_are_skipped_and_kept() {
        let folder = folder("leftover");
        let path = folder.join("settings.ron");
        std::fs::create_dir_all(&folder).unwrap();
        let next = WRITES.load(Ordering::Relaxed);
        for write in next..next + 3 {
            let name = format!(".settings.ron.fubako-{}-{write}", std::process::id());
            std::fs::write(folder.join(name), "crashed").unwrap();
        }
        write(&path, "saved").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "saved");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn writers_at_once_each_leave_a_whole_file() {
        let folder = folder("at-once");
        let path = folder.join("settings.ron");
        let texts: Vec<String> = (0..8)
            .map(|writer| writer.to_string().repeat(64 * 1024))
            .collect();
        std::thread::scope(|scope| {
            for text in &texts {
                let path = &path;
                scope.spawn(move || {
                    for _ in 0..20 {
                        write(path, text).unwrap();
                    }
                });
            }
        });
        let left = std::fs::read_to_string(&path).unwrap();
        assert!(texts.contains(&left));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_failure_halfway_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let failed = write_beside(&folder.path().join("a"), |file| {
            file.write_all(b"half")?;
            Err(std::io::Error::other("the disk is full"))
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn links_and_permissions_stay() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let (real, link) = (folder.path().join("real"), folder.path().join("link"));
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, "new").unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(real.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
}
