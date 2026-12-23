//! The control socket, where `wmonad msg` and scripts send requests to the
//! running compositor.
//!
//! The socket lives at `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, where
//! `<display>` is the compositor's own Wayland socket name. The directory
//! has mode 0700 and the socket 0600. A client of another user is refused,
//! and there is no fallback when `XDG_RUNTIME_DIR` is unset.
//!
//! A client writes one JSON object per line and reads one reply per line,
//! in order. `docs/architecture.md`, section 13, lists the requests, the
//! replies and the limits.

mod protocol;

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rustix::net::sockopt::socket_peercred;
use serde_json::{Value, json};
use smithay::desktop::Window;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, Readiness, RegistrationToken,
};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;
use tracing::{debug, info, warn};

use self::protocol::{LogLevel, MAX_LINE, Refusal, Request};
use crate::state::{Comp, Session};

/// The most replies, in bytes, that wait for a client to read them. A
/// client with more than this waiting has stopped reading and is dropped.
const MAX_BACKLOG: usize = 1024 * 1024;

/// The most control clients connected at once.
const MAX_CLIENTS: usize = 128;

/// Why the control socket could not start.
#[derive(Debug)]
pub enum ControlError {
    /// `XDG_RUNTIME_DIR` is unset or not an absolute path.
    NoRuntimeDir,
    /// The Wayland display name cannot be part of a file name.
    DisplayName(OsString),
    /// The socket directory could not be made or read.
    Directory(PathBuf, io::Error),
    /// The socket directory is not a directory that this user owns.
    NotOurs(PathBuf),
    /// The socket could not be made.
    Socket(PathBuf, io::Error),
    /// The event loop did not take the socket.
    EventLoop(smithay::reexports::calloop::Error),
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRuntimeDir => write!(
                f,
                "XDG_RUNTIME_DIR is unset or not an absolute path, so the control socket has no place"
            ),
            Self::DisplayName(name) => {
                write!(
                    f,
                    "the display name {} cannot name a control socket",
                    name.display()
                )
            }
            Self::Directory(path, err) => {
                write!(f, "the control directory {} failed: {err}", path.display())
            }
            Self::NotOurs(path) => write!(
                f,
                "{} is not a directory that this user owns",
                path.display()
            ),
            Self::Socket(path, err) => {
                write!(f, "the control socket {} failed: {err}", path.display())
            }
            Self::EventLoop(err) => write!(f, "the event loop refused the control socket: {err}"),
        }
    }
}

impl std::error::Error for ControlError {}

/// A listening control socket. Dropping it stops the listener and removes
/// the socket file. Connected clients stay until they hang up.
pub(crate) struct ControlSocket {
    path: PathBuf,
    handle: LoopHandle<'static, Session>,
    token: RegistrationToken,
}

impl ControlSocket {
    /// The socket's path.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ControlSocket {
    fn drop(&mut self) {
        self.handle.remove(self.token);
        match fs::remove_file(&self.path) {
            Ok(()) => info!(path = %self.path.display(), "control socket removed"),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                warn!(path = %self.path.display(), %err, "could not remove the control socket");
            }
        }
    }
}

/// Listen for control clients of the compositor whose Wayland socket is
/// `display`, in the directory that `XDG_RUNTIME_DIR` names.
pub(crate) fn listen_in_session(
    handle: &LoopHandle<'static, Session>,
    display: &OsStr,
) -> Result<ControlSocket, ControlError> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or(ControlError::NoRuntimeDir)?;
    listen(handle, Path::new(&runtime_dir), display)
}

/// Listen for control clients at `<runtime_dir>/wmonad/<display>.sock`.
pub(crate) fn listen(
    handle: &LoopHandle<'static, Session>,
    runtime_dir: &Path,
    display: &OsStr,
) -> Result<ControlSocket, ControlError> {
    if !runtime_dir.is_absolute() {
        return Err(ControlError::NoRuntimeDir);
    }
    let bytes = display.as_bytes();
    if bytes.is_empty() || bytes.contains(&b'/') || bytes.starts_with(b".") {
        return Err(ControlError::DisplayName(display.to_owned()));
    }
    let uid = rustix::process::getuid().as_raw();
    let dir = runtime_dir.join("wmonad");
    private_dir(&dir, uid)?;
    let mut name = display.to_owned();
    name.push(".sock");
    let path = dir.join(&name);
    // The socket is made under a name no display can have, since a display
    // name never starts with a dot, and renamed into place once it listens
    // with its mode set. So a client that sees the path can connect: a
    // socket file exists from `bind`, before `listen`, and a connect in
    // between is refused.
    let mut staged_name = OsString::from(".");
    staged_name.push(&name);
    staged_name.push(".new");
    let staged = dir.join(staged_name);
    let socket_error = |err| ControlError::Socket(path.clone(), err);
    // The Wayland socket's lock file makes this display name ours, so a
    // file left at either path belongs to a session that has ended.
    for old in [&path, &staged] {
        match fs::remove_file(old) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(socket_error(err)),
            _ => {}
        }
    }
    let listener = UnixListener::bind(&staged).map_err(socket_error)?;
    let placed = fs::set_permissions(&staged, Permissions::from_mode(0o600))
        .and_then(|()| fs::rename(&staged, &path));
    if let Err(err) = placed {
        // The staged socket never reached its path, so nothing will use it.
        fs::remove_file(&staged).ok();
        return Err(socket_error(err));
    }
    listener.set_nonblocking(true).map_err(socket_error)?;
    let clients = Rc::new(Cell::new(0));
    let accept_handle = handle.clone();
    let token = handle
        .insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            move |_, listener, _| {
                accept_all(listener, &accept_handle, uid, &clients);
                Ok(PostAction::Continue)
            },
        )
        .map_err(|err| ControlError::EventLoop(err.error))?;
    info!(path = %path.display(), "control socket listening");
    Ok(ControlSocket {
        path,
        handle: handle.clone(),
        token,
    })
}

/// Make `dir` with mode 0700, or check that the one already there is a
/// directory of user `uid`, and set its mode to 0700.
fn private_dir(dir: &Path, uid: u32) -> Result<(), ControlError> {
    let dir_error = |err| ControlError::Directory(dir.to_owned(), err);
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(dir_error(err)),
        _ => {}
    }
    let meta = fs::symlink_metadata(dir).map_err(dir_error)?;
    if !meta.is_dir() || meta.uid() != uid {
        return Err(ControlError::NotOurs(dir.to_owned()));
    }
    if meta.mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, Permissions::from_mode(0o700)).map_err(dir_error)?;
    }
    Ok(())
}

/// Take every waiting connection off the listener.
fn accept_all(
    listener: &UnixListener,
    handle: &LoopHandle<'static, Session>,
    uid: u32,
    clients: &Rc<Cell<usize>>,
) {
    loop {
        match listener.accept() {
            Ok((stream, _)) => admit(handle, stream, uid, clients),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => return,
            Err(err) => {
                warn!(%err, "could not accept a control client");
                return;
            }
        }
    }
}

/// Start serving `stream` if its peer is user `uid` and there is room for
/// one more client. Otherwise close it, and tell a client of this user that
/// the socket is busy.
fn admit(
    handle: &LoopHandle<'static, Session>,
    stream: UnixStream,
    uid: u32,
    clients: &Rc<Cell<usize>>,
) {
    match socket_peercred(&stream) {
        Ok(cred) if cred.uid.as_raw() == uid => {}
        Ok(cred) => {
            warn!(
                peer_uid = cred.uid.as_raw(),
                "refused a control client of another user"
            );
            return;
        }
        Err(err) => {
            warn!(%err, "refused a control client whose user is unknown");
            return;
        }
    }
    if let Err(err) = stream.set_nonblocking(true) {
        warn!(%err, "could not serve a control client");
        return;
    }
    if clients.get() >= MAX_CLIENTS {
        warn!(
            limit = MAX_CLIENTS,
            "refused a control client: too many are connected"
        );
        refuse_busy(&stream);
        return;
    }
    let mut client = Client {
        input: Vec::new(),
        output: Vec::new(),
        closing: false,
        _slot: Slot::take(clients),
    };
    let added = handle.insert_source(
        Generic::new(stream, Interest::BOTH, Mode::Edge),
        move |readiness, stream, session| Ok(client.ready(readiness, stream, session)),
    );
    match added {
        Ok(_) => debug!("control client connected"),
        Err(err) => warn!(err = %err.error, "could not serve a control client"),
    }
}

/// Tell a client that the socket is busy, then drop what it sent, so the
/// close does not reset the connection before it reads the reply. The
/// socket is new and empty, so the short reply fits in one write.
fn refuse_busy(mut stream: &UnixStream) {
    let mut line = Refusal::Busy(MAX_CLIENTS).reply().to_string();
    line.push('\n');
    if let Err(err) = stream.write_all(line.as_bytes()) {
        debug!(%err, "could not tell a control client the socket is busy");
    }
    discard_input(stream);
}

/// One place in the count of connected clients, given back on drop.
struct Slot(Rc<Cell<usize>>);

impl Slot {
    fn take(clients: &Rc<Cell<usize>>) -> Self {
        clients.set(clients.get() + 1);
        Self(Rc::clone(clients))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
        debug!("control client disconnected");
    }
}

/// A connected client: what it sent that has no newline yet, and the
/// replies it has not read.
struct Client {
    input: Vec<u8>,
    output: Vec<u8>,
    /// The client hung up or was refused. Close once the replies are out.
    closing: bool,
    _slot: Slot,
}

impl Client {
    /// Read and answer what the client sent, and write what it can take.
    fn ready(
        &mut self,
        readiness: Readiness,
        stream: &UnixStream,
        session: &Session,
    ) -> PostAction {
        if readiness.readable && !self.closing && self.read(stream, session).is_err() {
            return PostAction::Remove;
        }
        if self.flush(stream).is_err() {
            return PostAction::Remove;
        }
        if self.output.len() > MAX_BACKLOG {
            warn!(
                backlog = self.output.len(),
                "dropped a control client that stopped reading"
            );
            return PostAction::Remove;
        }
        if self.closing && self.output.is_empty() {
            discard_input(stream);
            PostAction::Remove
        } else {
            PostAction::Continue
        }
    }

    /// Read until the socket is empty, answering each whole line.
    fn read(&mut self, mut stream: &UnixStream, session: &Session) -> io::Result<()> {
        let mut buf = [0; 4096];
        while !self.closing {
            match stream.read(&mut buf) {
                Ok(0) => {
                    self.closing = true;
                    if !self.input.is_empty() {
                        let line = std::mem::take(&mut self.input);
                        self.answer(&line, session);
                    }
                }
                Ok(read) => {
                    self.input.extend_from_slice(&buf[..read]);
                    self.answer_lines(session);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(err) => {
                    debug!(%err, "control client read failed");
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    /// Answer every whole line in the input. Refuse and close once the
    /// unfinished line is too long.
    fn answer_lines(&mut self, session: &Session) {
        while let Some(end) = self.input.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.input.drain(..=end).collect();
            self.answer(&line[..end], session);
            if self.closing {
                return;
            }
        }
        if self.input.len() > MAX_LINE {
            self.answer(&self.input.clone(), session);
        }
    }

    /// Queue the reply to one line. Blank lines get none, unless they are
    /// too long.
    fn answer(&mut self, line: &[u8], session: &Session) {
        if line.len() <= MAX_LINE && line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let reply = match Request::decode(line) {
            Ok(request) => {
                debug!(?request, "control request");
                reply(request, &session.comp)
            }
            Err(refusal) => {
                debug!(?refusal, "refused a control request");
                if refusal == Refusal::TooLong {
                    self.closing = true;
                    self.input.clear();
                }
                refusal.reply()
            }
        };
        self.output.extend_from_slice(reply.to_string().as_bytes());
        self.output.push(b'\n');
    }

    /// Write queued replies until the socket is full.
    fn flush(&mut self, mut stream: &UnixStream) -> io::Result<()> {
        while !self.output.is_empty() {
            match stream.write(&self.output) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(written) => {
                    self.output.drain(..written);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(err) => {
                    debug!(%err, "control client write failed");
                    return Err(err);
                }
            }
        }
        Ok(())
    }
}

/// Read and drop what the client sent that is still unread. Linux resets
/// a Unix socket closed with unread input, and the reset can stop the
/// client from reading the last reply. Reads at most 64 times, so a client
/// that never stops writing cannot hold the event loop.
fn discard_input(mut stream: &UnixStream) {
    let mut buf = [0; 4096];
    for _ in 0..64 {
        match stream.read(&mut buf) {
            Ok(0) => return,
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// Carry out `request` and return its reply.
fn reply(request: Request, comp: &Comp) -> Value {
    match request {
        Request::Version => json!({"reply": "version", "compositor": env!("CARGO_PKG_VERSION")}),
        Request::Quit => {
            info!("quit requested on the control socket, ending the session");
            comp.loop_signal.stop();
            json!({"reply": "quit"})
        }
        Request::DumpState => comp.dump_state(),
        Request::LogLevel(change) => comp.log_level(&change),
    }
}

impl Comp {
    /// The `log-level` reply: the live filter after the change.
    fn log_level(&self, change: &LogLevel) -> Value {
        let Some(filter) = &self.log_filter else {
            return json!({
                "error": "no-log-filter",
                "message": "this compositor did not start the process's logging, so it has no live filter",
            });
        };
        let now = match change {
            LogLevel::Show => filter.current(),
            LogLevel::Set(directives) => match filter.change(directives) {
                Ok(now) => {
                    info!(directives = %now, "log filter changed on the control socket");
                    now
                }
                Err(err) => return Refusal::Directive(err).reply(),
            },
            LogLevel::Reset => {
                let now = filter.reset();
                info!(directives = %now, "log filter reset on the control socket");
                now
            }
        };
        json!({"reply": "log-level", "directives": now.to_string()})
    }

    /// The `dump-state` reply: each output and each window with its place
    /// and size in the global space.
    fn dump_state(&self) -> Value {
        let outputs: Vec<Value> = self
            .outputs
            .iter()
            .map(|virtual_output| {
                let output = &virtual_output.output;
                let place = self.space.output_geometry(output).map(rectangle);
                json!({"name": output.name(), "geometry": place})
            })
            .collect();
        let windows: Vec<Value> = self
            .space
            .elements()
            .map(|window| {
                let (app_id, title) = toplevel_names(window);
                let place = self.space.element_geometry(window).map(rectangle);
                json!({"app_id": app_id, "title": title, "geometry": place})
            })
            .collect();
        json!({"reply": "dump-state", "outputs": outputs, "windows": windows})
    }
}

/// A rectangle as `{"x","y","width","height"}`.
fn rectangle<K>(rect: smithay::utils::Rectangle<i32, K>) -> Value {
    json!({
        "x": rect.loc.x,
        "y": rect.loc.y,
        "width": rect.size.w,
        "height": rect.size.h,
    })
}

/// A window's app id and title, each absent until the client sets it.
fn toplevel_names(window: &Window) -> (Option<String>, Option<String>) {
    window
        .toplevel()
        .and_then(|toplevel| {
            with_states(toplevel.wl_surface(), |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|data| data.lock().ok())
                    .map(|data| (data.app_id.clone(), data.title.clone()))
            })
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::calloop::EventLoop;

    /// A connected client end, with the server end admitted for `uid`.
    /// Returns the client end and the client count.
    fn admitted(uid: u32) -> (UnixStream, Rc<Cell<usize>>, EventLoop<'static, Session>) {
        let event_loop: EventLoop<'static, Session> =
            EventLoop::try_new().unwrap_or_else(|err| panic!("event loop: {err}"));
        let (client, server) = UnixStream::pair().unwrap_or_else(|err| panic!("pair: {err}"));
        let clients = Rc::new(Cell::new(0));
        admit(&event_loop.handle(), server, uid, &clients);
        (client, clients, event_loop)
    }

    fn own_uid() -> u32 {
        rustix::process::getuid().as_raw()
    }

    #[test]
    fn a_client_of_this_user_is_admitted() {
        let (client, clients, _loop) = admitted(own_uid());
        assert_eq!(clients.get(), 1);
        client
            .set_nonblocking(true)
            .unwrap_or_else(|err| panic!("{err}"));
        let mut buf = [0; 1];
        let read = (&client).read(&mut buf);
        assert!(
            matches!(&read, Err(err) if err.kind() == io::ErrorKind::WouldBlock),
            "the connection stays open: {read:?}"
        );
    }

    #[test]
    fn a_client_of_another_user_is_closed() {
        let (client, clients, _loop) = admitted(own_uid().wrapping_add(1));
        assert_eq!(clients.get(), 0);
        let mut buf = [0; 1];
        let read = (&client).read(&mut buf);
        assert!(matches!(read, Ok(0)), "the connection is closed: {read:?}");
    }
}
