//! Files pinned to the top of their folder. GVfs keeps that beside the files, under the name Nemo
//! uses, so both show the same ones first.

use std::collections::HashSet;
use std::ffi::{CString, OsString};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use gio::prelude::*;

use crate::{Location, Result};

pub(crate) const PINNED: &str = "metadata::pinned-to-top";
const FLAGS: gio::FileQueryInfoFlags = gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS;

pub(crate) fn is_marked(info: &gio::FileInfo) -> bool {
    info.attribute_string(PINNED)
        .is_some_and(|value| value == "true")
}

pub(crate) fn is_pinned(file: &Path) -> bool {
    gio::File::for_path(file)
        .query_info(PINNED, FLAGS, gio::Cancellable::NONE)
        .is_ok_and(|info| is_marked(&info))
}

/// The names of the pinned files in `folder`; none where nobody keeps that.
pub(crate) fn names(folder: &Path, cancellable: &gio::Cancellable) -> HashSet<OsString> {
    let wanted = format!("standard::name,{PINNED}");
    let children =
        gio::File::for_path(folder).enumerate_children(&wanted, FLAGS, Some(cancellable));
    let infos = children
        .into_iter()
        .flatten()
        .map_while(std::result::Result::ok);
    infos
        .filter(is_marked)
        .map(|info| info.name().into_os_string())
        .collect()
}

/// Pins files, or lets them go.
pub fn set(files: &[Location], pinned: bool) -> Result<()> {
    let value = if pinned { "true" } else { "false" };
    for file in files {
        let none = gio::Cancellable::NONE;
        file.file()
            .set_attribute_string(PINNED, value, FLAGS, none)?;
    }
    Ok(())
}

/// Tells GVfs that a file, or a folder with all in it, has another name, so that what it keeps
/// about them follows. GIO does so for what it renames itself.
#[expect(
    unsafe_code,
    reason = "the binding has no other way to these functions"
)]
pub(crate) fn follow(from: &Path, to: &Path) {
    let vfs = gio::Vfs::default();
    let class: &gio::ffi::GVfsClass = vfs.class().as_ref();
    let (Some(from), Some(to)) = (text(from), text(to)) else {
        return;
    };
    if let Some(moved) = class.local_file_moved {
        // SAFETY: the function is of the class of `vfs`, which lives as long as the program, and
        // both paths end with a zero and outlive the call.
        unsafe { moved(vfs.as_ptr(), from.as_ptr(), to.as_ptr()) };
    }
}

/// Tells GVfs that a file, or a folder with all in it, is gone, so that another one with its name
/// is not taken for it.
#[expect(
    unsafe_code,
    reason = "the binding has no other way to these functions"
)]
pub(crate) fn forget(file: &Path) {
    let vfs = gio::Vfs::default();
    let class: &gio::ffi::GVfsClass = vfs.class().as_ref();
    if let (Some(removed), Some(file)) = (class.local_file_removed, text(file)) {
        // SAFETY: as in `follow`.
        unsafe { removed(vfs.as_ptr(), file.as_ptr()) };
    }
}

fn text(path: &Path) -> Option<CString> {
    CString::new(path.as_os_str().as_bytes()).ok()
}
