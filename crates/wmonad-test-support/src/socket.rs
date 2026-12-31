//! Unix socket paths in tests, where a path must stay inside the cap.
//!
//! A socket path is capped by the `sun_path` field. A test that binds or
//! connects one must not let the path grow with `TMPDIR`. Use
//! [`short_temp_dir`] for the folder and [`listen_at`] or [`connect_at`]
//! for the socket. Each of those refuses a path past the cap before the
//! kernel can fail with `path must be shorter than SUN_LEN`.

use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use tempfile::{Builder, TempDir};

/// The largest socket path a bind or a connect accepts, in bytes.
///
/// `sun_path` holds 108 bytes, including the terminating NUL.
pub const MAX_SOCKET_PATH: usize = 107;

/// A fresh folder directly under `/tmp` for a test's socket, however long
/// `TMPDIR` is.
///
/// The parent is fixed, not the caller's `TMPDIR`, so a socket path under
/// it is as long as the socket's name makes it, never longer because of
/// the caller's folder. The folder is removed with this value.
///
/// # Panics
///
/// If the folder cannot be made.
#[must_use]
#[track_caller]
pub fn short_temp_dir() -> TempDir {
    Builder::new()
        .prefix("wmonad-test-")
        .tempdir_in("/tmp")
        .expect("make a short temp folder")
}

/// Whether `path` is past the largest socket path.
///
/// The length counts bytes, not characters, as a socket address does.
/// A character past ASCII, such as `é` in `café.sock`, counts its bytes.
#[must_use]
pub fn socket_path_too_long(path: &Path) -> bool {
    path.as_os_str().as_bytes().len() > MAX_SOCKET_PATH
}

/// Fail when `path` is past the largest socket path.
///
/// The failure names the path and the cap. A path inside the cap gives
/// nothing.
///
/// # Errors
///
/// If `path` is past the cap.
pub fn check_socket_path(path: &Path) -> io::Result<()> {
    if socket_path_too_long(path) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            socket_path_too_long_message(path),
        ));
    }
    Ok(())
}

/// The message for a `path` past the cap, naming the path and the cap.
fn socket_path_too_long_message(path: &Path) -> String {
    format!(
        "socket path \"{}\" is {} bytes, past the {}-byte Unix socket path cap (sun_path holds 108 bytes, including the terminating NUL); use a shorter folder for the socket",
        path.display(),
        path.as_os_str().as_bytes().len(),
        MAX_SOCKET_PATH
    )
}

/// A listener at `path`, bound once [`check_socket_path`] passes.
///
/// # Errors
///
/// If `path` is past the cap, or the bind fails.
pub fn listen_at(path: &Path) -> io::Result<UnixListener> {
    check_socket_path(path)?;
    UnixListener::bind(path)
}

/// A connection to the listener at `path`, once [`check_socket_path`]
/// passes.
///
/// # Errors
///
/// If `path` is past the cap, or the connect fails.
pub fn connect_at(path: &Path) -> io::Result<UnixStream> {
    check_socket_path(path)?;
    UnixStream::connect(path)
}
