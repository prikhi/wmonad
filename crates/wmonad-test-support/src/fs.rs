//! Folders and their permission bits.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

/// The permission bits of `path`, such as `0o700`.
///
/// # Panics
///
/// If `path` cannot be read.
#[must_use]
#[track_caller]
pub fn mode(path: &Path) -> u32 {
    fs::metadata(path)
        .expect("read the path's metadata")
        .permissions()
        .mode()
        & 0o777
}

/// Make the folder `path` with the permission bits `mode`, under the
/// process's umask, as a runtime folder that a test makes before the
/// compositor starts.
///
/// # Panics
///
/// If the folder cannot be made, or exists already.
#[track_caller]
pub fn make_dir(path: &Path, mode: u32) {
    DirBuilder::new()
        .mode(mode)
        .create(path)
        .expect("make the folder");
}
