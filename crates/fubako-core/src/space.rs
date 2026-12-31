//! How full disks are.

use gio::prelude::*;

use crate::Location;

const SIZE: &str = "filesystem::size";
const FREE: &str = "filesystem::free";

/// The bytes a disk has, and those left for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
}

impl Space {
    /// `None` for what has no size, as `/proc`.
    fn new(total: u64, free: u64) -> Option<Self> {
        let free = free.min(total);
        (total > 0).then_some(Self { total, free })
    }

    /// The part in use, from 0 to 1.
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // it is only drawn
    pub fn used(self) -> f32 {
        ((self.total - self.free) as f64 / self.total as f64) as f32
    }
}

/// How full the disk is that `folder` is on; `None` where nobody can tell. Blocks.
pub fn of(folder: &Location) -> Option<Space> {
    if let Some(path) = folder.path() {
        let disk = rustix::fs::statvfs(path).ok()?;
        let bytes = |blocks: u64| blocks.checked_mul(disk.f_frsize);
        return Space::new(bytes(disk.f_blocks)?, bytes(disk.f_bavail)?);
    }
    let info = folder
        .file()
        .query_filesystem_info(&format!("{SIZE},{FREE}"), gio::Cancellable::NONE)
        .ok()?;
    if !info.has_attribute(SIZE) || !info.has_attribute(FREE) {
        return None;
    }
    Space::new(info.attribute_uint64(SIZE), info.attribute_uint64(FREE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disks_tell_how_full_they_are() {
        let folder = tempfile::tempdir().unwrap();
        let space = of(&Location::local(folder.path())).unwrap();
        assert!(space.total >= space.free);
        assert!((0.0..=1.0).contains(&space.used()));
        assert_eq!(of(&Location::local("/nonexistent")), None);
        assert_eq!(of(&Location::local("/proc")), None);
    }

    #[test]
    fn the_used_part_is_what_is_not_free() {
        let used = |total, free| Space::new(total, free).unwrap().used();
        assert!((used(1000, 250) - 0.75).abs() < 1e-6);
        assert!(used(1000, 1000).abs() < 1e-6);
        assert!((used(1000, 0) - 1.0).abs() < 1e-6);
        assert!(used(1000, 2000).abs() < 1e-6, "more free than there is");
        assert_eq!(Space::new(0, 0), None);
    }
}
