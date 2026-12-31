//! Fubako (文箱, a lacquered box for letters and documents) is a file manager for Linux.

pub mod app;
pub mod chooser;
pub mod cli;
pub mod desktop;
mod storage;
mod work;

pub const APP_ID: &str = "dev.samuelba.Fubako";
