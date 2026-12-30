//! Word that a folder changed, local or remote.
//!
//! GIO reports changes to a GLib main loop, so one thread runs such a loop for all watches.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::mpsc;
use gio::prelude::*;

use crate::Location;

/// The main loop of the thread that GIO reports to.
static CONTEXT: LazyLock<glib::MainContext> = LazyLock::new(|| {
    // Loads GVfs, in a few milliseconds. On the other thread that could still go on while the
    // program ends, which GLib does not survive.
    let _ = gio::Vfs::default();
    let context = glib::MainContext::new();
    let own = context.clone();
    let spawned = std::thread::Builder::new()
        .name("fubako-gio".into())
        .spawn(move || {
            let result = own.with_thread_default(|| {
                glib::MainLoop::new(Some(&own), false).run();
            });
            if let Err(error) = result {
                tracing::error!(%error, "GIO's main loop did not start");
            }
        });
    if let Err(error) = spawned {
        tracing::error!(%error, "GIO's main loop did not start");
    }
    context
});

thread_local! {
    static MONITORS: RefCell<HashMap<u64, gio::FileMonitor>> = RefCell::default();
}

/// Runs `work` on the thread of GIO's main loop.
pub(crate) fn on_loop(work: impl FnOnce() + Send + 'static) {
    CONTEXT.invoke(work);
}

/// Watches a folder, or a file, until it is dropped.
#[derive(Debug)]
pub struct Watch(u64);

impl Watch {
    /// The receiver gets a message after a change; changes nobody has looked at yet are one.
    /// A location that cannot be watched stays silent.
    pub fn new(location: &Location) -> (Self, mpsc::Receiver<()>) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel(0);
        let location = location.clone();
        on_loop(move || {
            let monitor = location
                .file()
                .monitor(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
            match monitor {
                Ok(monitor) => {
                    let sender = RefCell::new(sender);
                    monitor.connect_changed(move |_, _, _, _| {
                        // A full channel already says that something changed.
                        let _ = sender.borrow_mut().try_send(());
                    });
                    MONITORS.with_borrow_mut(|monitors| monitors.insert(id, monitor));
                }
                Err(error) => tracing::debug!(%error, ?location, "not watched"),
            }
        });
        (Self(id), receiver)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let id = self.0;
        on_loop(move || {
            let monitor = MONITORS.with_borrow_mut(|monitors| monitors.remove(&id));
            if let Some(monitor) = monitor {
                monitor.cancel();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn heard(receiver: &mut mpsc::Receiver<()>, within: Duration) -> bool {
        let until = Instant::now() + within;
        while Instant::now() < until {
            if receiver.try_recv().is_ok() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn changes_are_heard_until_the_watch_is_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let (watch, mut receiver) = Watch::new(&Location::local(folder.path()));
        // The watch starts on another thread, so the change is made until it is heard.
        let started = (0..100).any(|round| {
            std::fs::write(folder.path().join(format!("{round}")), "").unwrap();
            heard(&mut receiver, Duration::from_millis(50))
        });
        assert!(started);
        drop(watch);
        std::thread::sleep(Duration::from_millis(100));
        while receiver.try_recv().is_ok() {}
        std::fs::write(folder.path().join("late"), "").unwrap();
        assert!(!heard(&mut receiver, Duration::from_millis(200)));
    }
}
