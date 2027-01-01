//! Folders, their permission bits, FIFOs, and watches on them.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use rustix::fd::OwnedFd;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::fs::{CWD, Mode};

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

/// Make a FIFO at `path` with the permission bits `mode`, under the
/// process's umask, for a test whose reader or writer waits until the
/// other end opens.
///
/// # Panics
///
/// If the FIFO cannot be made, or `path` exists already.
#[track_caller]
pub fn make_fifo(path: &Path, mode: u32) {
    rustix::fs::mkfifoat(CWD, path, Mode::from_raw_mode(mode)).expect("make the FIFO");
}

/// Make a FIFO at `path` and hold it open as its one writer, for a test
/// that lets a script go on at a point the test picks.
///
/// A script opens the
/// FIFO to read at once, and its read waits until the test writes to the
/// file or drops it, when the read sees the end. A script that opens the
/// FIFO after the drop waits in its open, so a test whose script may come
/// to the gate late writes a line instead, and holds the file.
///
/// # Panics
///
/// If the FIFO cannot be made or opened, or `path` exists already.
#[must_use]
#[track_caller]
pub fn held_fifo(path: &Path) -> File {
    make_fifo(path, 0o600);
    // Linux opens a FIFO to read and write at once, with no reader yet.
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .expect("hold the FIFO open")
}

/// The names of the entries of `dir`, sorted.
///
/// # Panics
///
/// If `dir` cannot be listed, or a name is not UTF-8.
#[must_use]
#[track_caller]
pub fn names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    // A loop, not a `map`: a closure does not track its caller.
    for entry in fs::read_dir(dir).expect("list the folder") {
        let name = entry.expect("read an entry of the folder").file_name();
        names.push(name.into_string().expect("a UTF-8 name"));
    }
    names.sort();
    names
}

/// A nonblocking inotify watch on `dir` for the `events` named, for a
/// test that waits on what appears there.
///
/// # Panics
///
/// If the watch cannot be made.
#[must_use]
#[track_caller]
pub fn watch_folder(dir: &Path, events: WatchFlags) -> OwnedFd {
    let watch = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).expect("inotify");
    inotify::add_watch(&watch, dir, events).expect("watch the folder");
    watch
}
