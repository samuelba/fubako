//! Copying to drives that can be pulled out no faster than they write.
//!
//! The system takes what is written into memory first, at a speed that says nothing about the
//! drive. So a copy waits for the drive every few megabytes, and only then calls them done.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, CWD, Mode, OFlags, StatxFlags, major, minor, statx};

use super::Work;
use crate::{Error, Location};

/// The least that is worth waiting for. Smaller files are waited for together.
pub(super) const LEAST: u64 = 4 << 20;
const MOST: u64 = 64 << 20;
/// A wait shorter than this is followed by one for twice as much.
const SHORT: Duration = Duration::from_millis(250);
/// A wait longer than this is followed by one for half as much.
const LONG: Duration = Duration::from_secs(1);

/// The drives an operation copies to by their numbers; `None` for those that stay in.
pub(super) type Drains = HashMap<u64, Option<Drain>>;

/// Makes a drive write what it was given.
pub(super) struct Drain {
    write_out: Box<dyn FnMut() -> std::io::Result<()>>,
    /// Bytes that may not be on the drive yet.
    pending: u64,
    /// How many of them are waited for at once.
    step: u64,
    /// Why some of what it was given is lost. Nobody knows which files that is, and the system
    /// tells it only once, so nothing makes up for it.
    lost: Option<Error>,
}

impl Drain {
    pub(super) fn new(write_out: impl FnMut() -> std::io::Result<()> + 'static) -> Self {
        Self {
            write_out: Box::new(write_out),
            pending: 0,
            step: LEAST,
            lost: None,
        }
    }

    /// For the drive `folder` is on, if that can be pulled out.
    fn of(folder: &Path) -> Option<Self> {
        if !can_be_pulled_out(folder) {
            return None;
        }
        // Errors are told once to each that has it open, so it stays open.
        let opened = rustix::fs::open(folder, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty());
        let open = opened
            .inspect_err(|error| tracing::warn!(%error, "cannot wait for the drive"))
            .ok()?;
        Some(Self::new(move || Ok(rustix::fs::syncfs(&open)?)))
    }

    /// Notes that `bytes` more were copied, and waits for the drive if they are many or `last`.
    /// True if everything is on the drive now.
    pub(super) fn add(&mut self, bytes: u64, last: bool) -> Result<bool, Error> {
        self.pending += bytes;
        if self.pending < self.step && !last {
            return Ok(false);
        }
        self.finish().map(|()| true)
    }

    /// Waits until everything is on the drive.
    pub(super) fn finish(&mut self) -> Result<(), Error> {
        if let Some(error) = &self.lost {
            return Err(error.clone());
        }
        let pending = std::mem::take(&mut self.pending);
        if pending == 0 {
            return Ok(());
        }
        let start = Instant::now();
        if let Err(error) = (self.write_out)() {
            tracing::warn!(%error, "the drive did not write everything");
            let error = Error::from(error);
            self.lost = Some(error.clone());
            return Err(error);
        }
        self.step = next_step(self.step, pending, start.elapsed());
        Ok(())
    }
}

impl Work<'_> {
    /// What `target` is on, if that is a drive that can be pulled out.
    pub(super) fn find_drain(&mut self, target: &Location) -> Option<u64> {
        let folder = target.path()?.parent()?;
        let disk = folder.metadata().ok()?.dev();
        let drain = self.drains.entry(disk);
        drain
            .or_insert_with(|| Drain::of(folder))
            .is_some()
            .then_some(disk)
    }
}

fn next_step(step: u64, written: u64, took: Duration) -> u64 {
    if took > LONG {
        (step / 2).max(LEAST)
    } else if took < SHORT && written >= step {
        (step * 2).min(MOST)
    } else {
        step
    }
}

fn can_be_pulled_out(folder: &Path) -> bool {
    device_of(folder)
        .and_then(|device| {
            let name = format!("/sys/dev/block/{}:{}", major(device), minor(device));
            Path::new(&name).canonicalize().ok()
        })
        .is_some_and(|block| is_removable(&block))
}

/// The number of the block device `folder` is on. Btrfs makes up numbers of its own, so there the
/// table of mounts has to tell.
fn device_of(folder: &Path) -> Option<u64> {
    let device = folder.metadata().ok()?.dev();
    if major(device) != 0 {
        return Some(device);
    }
    let status = statx(CWD, folder, AtFlags::empty(), StatxFlags::MNT_ID).ok()?;
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let source = source_of(&mounts, status.stx_mnt_id)?;
    Some(source.metadata().ok()?.rdev()).filter(|device| *device != 0)
}

/// What is mounted by the mount with this id, if it is a device.
fn source_of(mounts: &str, id: u64) -> Option<PathBuf> {
    let id = id.to_string();
    let mount = mounts
        .lines()
        .find(|line| line.split(' ').next() == Some(&id))?;
    let source = mount.split_once(" - ")?.1.split(' ').nth(1)?;
    source.starts_with("/dev/").then(|| source.into())
}

/// Whether the device `block` of `/sys` can be pulled out, or for one made of others, any of them.
fn is_removable(block: &Path) -> bool {
    let holds = |path: PathBuf, value: &str| {
        std::fs::read_to_string(path).is_ok_and(|text| text.trim() == value)
    };
    // A partition is inside its disk.
    let disks = [Some(block), block.parent()];
    let mut disks = disks.into_iter().flatten();
    if block.iter().any(is_usb)
        || disks
            .any(|disk| holds(disk.join("removable"), "1") || holds(disk.join("device/type"), "SD"))
    {
        return true;
    }
    let below = std::fs::read_dir(block.join("slaves"));
    let mut below = below.into_iter().flatten().flatten();
    below.any(|it| it.path().canonicalize().is_ok_and(|it| is_removable(&it)))
}

/// True for the name of a USB bus, as `usb1`.
fn is_usb(name: &OsStr) -> bool {
    let number = name.to_str().and_then(|name| name.strip_prefix("usb"));
    number.is_some_and(|it| !it.is_empty() && it.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn device(sys: &Path, path: &str, files: &[(&str, &str)]) -> PathBuf {
        let block = sys.join(path);
        std::fs::create_dir_all(&block).unwrap();
        for (name, value) in files {
            let file = block.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, format!("{value}\n")).unwrap();
        }
        block
    }

    #[test]
    fn drives_that_can_be_pulled_out_are_told_from_those_that_stay() {
        let sys = tempfile::tempdir().unwrap();
        let sys = sys.path();
        let inner = [("removable", "0"), ("device/type", "0")];
        let disk = device(sys, "pci0/ata1/block/sda", &inner);
        assert!(!is_removable(&disk));
        assert!(!is_removable(&device(&disk, "sda1", &[])));
        assert!(!is_removable(&device(sys, "pci0/usbx/block/sdx", &inner)));

        // Hard disks at a USB port do not call themselves removable.
        let usb = device(sys, "pci0/usb1/1-4/block/sdb", &inner);
        assert!(is_removable(&device(&usb, "sdb1", &[])));
        let stick = device(sys, "pci0/block/sdc", &[("removable", "1")]);
        assert!(is_removable(&stick));
        assert!(is_removable(&device(&stick, "sdc1", &[])));

        let soldered = device(sys, "mmc0/block/mmcblk0", &[("device/type", "MMC")]);
        assert!(!is_removable(&soldered));
        let card = device(sys, "mmc1/block/mmcblk1", &[("device/type", "SD")]);
        assert!(is_removable(&card));

        for (name, below, removable) in [("dm-0", &disk, false), ("dm-1", &usb, true)] {
            let locked = device(sys, &format!("virtual/block/{name}"), &[]);
            std::fs::create_dir(locked.join("slaves")).unwrap();
            symlink(below, locked.join("slaves/it")).unwrap();
            assert_eq!(is_removable(&locked), removable, "{name}");
        }
    }

    #[test]
    fn the_table_of_mounts_tells_the_device() {
        let mounts = "36 1 0:32 /root / rw,relatime shared:1 - btrfs /dev/mapper/luks-1 rw\n\
                      361 36 0:40 / /tmp rw - tmpfs tmpfs rw\n";
        assert_eq!(source_of(mounts, 36), Some("/dev/mapper/luks-1".into()));
        assert_eq!(source_of(mounts, 361), None);
        assert_eq!(source_of(mounts, 3), None);
    }

    #[test]
    fn memory_is_not_pulled_out() {
        assert!(!can_be_pulled_out(Path::new("/dev/shm")));
        assert!(!can_be_pulled_out(Path::new("/nonexistent")));
    }

    #[test]
    fn a_fast_drive_is_waited_for_less_often() {
        let (fast, slow) = (Duration::from_millis(10), Duration::from_secs(3));
        assert_eq!(next_step(LEAST, LEAST, fast), 2 * LEAST);
        assert_eq!(
            next_step(LEAST, 1, fast),
            LEAST,
            "that little tells nothing"
        );
        assert_eq!(next_step(MOST, MOST, fast), MOST);
        assert_eq!(next_step(MOST, MOST, Duration::from_millis(500)), MOST);
        assert_eq!(next_step(MOST, MOST, slow), MOST / 2);
        assert_eq!(next_step(LEAST, LEAST, slow), LEAST);
    }

    #[test]
    fn what_is_lost_stays_lost() {
        let mut fails = true;
        let mut drain = Drain::new(move || {
            if std::mem::take(&mut fails) {
                return Err(std::io::Error::other("gone"));
            }
            Ok(())
        });
        let gone = Error::Other("gone".to_owned());
        assert_eq!(drain.add(1, false), Ok(false));
        assert_eq!(drain.add(LEAST, false), Err(gone.clone()));
        assert_eq!(drain.add(LEAST, false), Err(gone.clone()));
        assert_eq!(drain.finish(), Err(gone));
    }

    #[test]
    fn small_files_are_waited_for_together() {
        let mut drain = Drain::new(|| Ok(()));
        assert_eq!(drain.add(LEAST - 1, false), Ok(false));
        assert_eq!(drain.add(1, false), Ok(true));
        assert_eq!(drain.add(1, false), Ok(false));
        assert_eq!(drain.add(1, true), Ok(true));
        assert_eq!(drain.pending, 0);
    }
}
