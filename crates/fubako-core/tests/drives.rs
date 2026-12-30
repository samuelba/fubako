//! Against made-up drives, which `scripts/test-drives.py` sets up.

use std::time::{Duration, Instant};

use fubako_core::devices::{self, Device, Kind};
use fubako_core::{Error, Location};
use futures::channel::mpsc::UnboundedReceiver;

fn is_stick(device: &Device) -> bool {
    device.name == "Stick"
}

/// Waits until it is told that the stick is there, or is not.
fn heard(told: &mut UnboundedReceiver<Vec<Device>>, there: bool) -> Vec<Device> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        match told.try_recv() {
            Ok(devices) if devices.iter().any(is_stick) == there => return devices,
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    panic!("nobody told of the stick");
}

#[test]
#[ignore = "needs scripts/test-drives.py"]
fn a_stick_comes_and_goes() {
    let mut told = devices::watch();
    heard(&mut told, false);
    let devices = heard(&mut told, true);
    let stick = devices.into_iter().find(is_stick).unwrap();
    assert_eq!((stick.kind, stick.removable), (Kind::Usb, true));
    assert_eq!(stick.root, Some(Location::local("/nowhere/stick")));

    let none = gio::Cancellable::new();
    let mut ask = |question| panic!("{question:?}");
    let busy = devices::remove(&stick.id, &none, &mut ask);
    assert_eq!(busy, Err(Error::Busy));
    assert_eq!(devices::remove(&stick.id, &none, &mut ask), Ok(()));
    heard(&mut told, false);
}
