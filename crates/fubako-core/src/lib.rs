//! Fubako's file system layer: where things are, what is in them, and what is done to them. It
//! knows nothing of the window.

pub mod apps;
pub mod bookmarks;
pub mod complete;
pub mod details;
pub mod entry;
pub mod error;
pub mod fold;
pub mod jump;
pub mod list;
pub mod location;
pub mod mount;
pub mod ops;
pub mod places;
pub mod replace;
pub mod sort;
pub mod templates;
pub mod watch;

pub use entry::{Entry, Kind};
pub use error::{Error, Result};
pub use location::Location;
