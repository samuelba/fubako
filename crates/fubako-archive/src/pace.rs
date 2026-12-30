//! Tells how far the work is, and ends it when it is cancelled.

use std::cell::{Cell, RefCell};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// The file being worked on.
    pub name: String,
    pub bytes: u64,
    /// `None` if it cannot be told.
    pub total: Option<u64>,
}

/// Who waits for the work.
pub trait Watch {
    /// Called often.
    fn progress(&mut self, progress: &Progress);
    fn is_cancelled(&self) -> bool;
}

/// Shared by everything that takes part in one job.
pub(crate) struct Pace<'a> {
    watch: RefCell<&'a mut dyn Watch>,
    progress: RefCell<Progress>,
    cancelled: Cell<bool>,
}

impl<'a> Pace<'a> {
    pub fn new(watch: &'a mut dyn Watch) -> Self {
        Self {
            watch: RefCell::new(watch),
            progress: RefCell::default(),
            cancelled: Cell::new(false),
        }
    }

    pub fn expect(&self, total: u64) {
        self.progress.borrow_mut().total = Some(total);
    }

    pub fn name(&self, path: &Path) {
        let name = path.file_name().unwrap_or(path.as_os_str());
        self.progress.borrow_mut().name = name.to_string_lossy().into_owned();
        self.advance(0);
    }

    pub fn advance(&self, bytes: u64) {
        let done = self.progress.borrow().bytes + bytes;
        self.reach(done);
    }

    pub fn reach(&self, bytes: u64) {
        let mut progress = self.progress.borrow_mut();
        // Some parts of an archive are read twice.
        progress.bytes = bytes.min(progress.total.unwrap_or(u64::MAX));
        self.watch.borrow_mut().progress(&progress);
    }

    /// Fails once the work is cancelled.
    pub fn check(&self) -> io::Result<()> {
        if self.cancelled.get() || self.watch.borrow().is_cancelled() {
            self.cancelled.set(true);
            return Err(io::Error::other("cancelled"));
        }
        Ok(())
    }

    /// Being cancelled looks like many errors, depending on what noticed it.
    pub fn outcome<T>(&self, result: Result<T>) -> Result<T> {
        result.map_err(|error| {
            if self.cancelled.get() {
                Error::Cancelled
            } else {
                error
            }
        })
    }
}

/// Counts what is read from it.
pub(crate) struct Counted<'a, 'w, R> {
    inner: R,
    pace: &'a Pace<'w>,
}

impl<'a, 'w, R> Counted<'a, 'w, R> {
    pub fn new(inner: R, pace: &'a Pace<'w>) -> Self {
        Self { inner, pace }
    }
}

impl<R: Read> Read for Counted<'_, '_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.pace.check()?;
        let read = self.inner.read(buffer)?;
        self.pace.advance(read as u64);
        Ok(read)
    }
}

impl<R: Seek> Seek for Counted<'_, '_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}
