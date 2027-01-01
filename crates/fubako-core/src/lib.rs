//! Fubako's file system layer: where things are, what is in them, and what is done to them. It
//! knows nothing of the window.

pub mod apps;
pub mod bookmarks;
pub mod bulk;
pub mod complete;
pub mod content;
pub mod details;
pub mod devices;
pub mod entry;
pub mod error;
pub mod favorites;
pub mod fold;
pub mod icons;
pub mod jump;
pub mod launcher;
pub mod list;
pub mod location;
pub mod mount;
pub mod ops;
mod owners;
pub mod pins;
pub mod places;
pub mod replace;
pub mod search;
pub mod sieve;
pub mod sort;
pub mod space;
pub mod templates;
pub mod thumbs;
pub mod watch;

pub use entry::{Entry, Guard, Kind};
pub use error::{Error, Result};
pub use location::Location;
