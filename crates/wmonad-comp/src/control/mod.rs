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

mod follower;
mod protocol;
mod replies;
pub(crate) mod trace;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::sockopt::socket_peercred;
use serde_json::{Value, json};
use smithay::reexports::calloop::channel;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, Readiness, RegistrationToken,
};
use thiserror::Error;
use tracing::{debug, info, warn};

use self::follower::SocketFollower;
use self::protocol::{MAX_LINE, Refusal, Request};
use self::replies::reply;
use self::trace::{TraceError, TraceSnapshot, refusal as trace_refusal, write_trace_file};
use crate::log::{Directives, Follow, FollowError, FollowerId};
use crate::nonblocking::{self, Got, Sent};
use crate::private_dir::{Existing, Parents, PrivateDirError, private_dir};
use crate::state::Session;
use crate::wm::log_relay::LOWERED_NOTE;

/// The most replies, in bytes, that wait for a client to read them. A
/// client with more than this waiting has stopped reading and is dropped,
/// and so is one that sends more than this behind a waiting reply.
pub(crate) const MAX_BACKLOG: usize = 1024 * 1024;

/// The most control clients connected at once.
const MAX_CLIENTS: usize = 128;

/// The most reads of a client's socket in one dispatch of the event loop,
/// so a client that never stops writing cannot hold the loop. The rest is
/// read in a later dispatch.
const READS_PER_DISPATCH: usize = 64;

/// Why the control socket could not start.
#[derive(Debug, Error)]
pub enum ControlError {
    /// `XDG_RUNTIME_DIR` is unset or not an absolute path.
    #[error("XDG_RUNTIME_DIR is unset or not an absolute path, so the control socket has no place")]
    NoRuntimeDir,
    /// The Wayland display name cannot be part of a file name.
    #[error("the display name {} cannot name a control socket", .0.display())]
    DisplayName(OsString),
    /// The socket directory could not be made or read.
    #[error("the control directory {path} failed: {err}", path = .0.display(), err = .1)]
    Directory(PathBuf, #[source] io::Error),
    /// The socket directory is not a directory that this user owns.
    #[error("{} is not a directory that this user owns", .0.display())]
    NotOurs(PathBuf),
    /// The socket could not be made.
    #[error("the control socket {path} failed: {err}", path = .0.display(), err = .1)]
    Socket(PathBuf, #[source] io::Error),
    /// The event loop did not take the socket.
    #[error("the event loop refused the control socket: {0}")]
    EventLoop(#[source] smithay::reexports::calloop::Error),
}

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
    private_dir(&dir, Parents::Exist, Existing::OwnedBy(uid)).map_err(|err| match err {
        PrivateDirError::Io(err) => ControlError::Directory(dir.clone(), err),
        PrivateDirError::NotOurs => ControlError::NotOurs(dir.clone()),
    })?;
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
    let clients = Arc::new(AtomicUsize::new(0));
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

/// Take every waiting connection off the listener.
fn accept_all(
    listener: &UnixListener,
    handle: &LoopHandle<'static, Session>,
    uid: u32,
    clients: &Arc<AtomicUsize>,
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
    clients: &Arc<AtomicUsize>,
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
    if clients.load(Ordering::Relaxed) >= MAX_CLIENTS {
        warn!(
            limit = MAX_CLIENTS,
            "refused a control client: too many are connected"
        );
        refuse_busy(&stream);
        return;
    }
    let stream = Rc::new(stream);
    let client = Rc::new(RefCell::new(Client {
        handle: handle.clone(),
        stream: Rc::clone(&stream),
        input: Vec::new(),
        output: Vec::new(),
        closing: false,
        pending: None,
        slot: Some(Slot::take(clients)),
        token: None,
        resuming: false,
    }));
    let served = Rc::clone(&client);
    let added = handle.insert_source(
        Generic::new(stream, Interest::BOTH, Mode::Edge),
        move |readiness, _, session| {
            let me = Rc::downgrade(&served);
            Ok(served.borrow_mut().ready(&me, readiness, session))
        },
    );
    match added {
        Ok(token) => {
            client.borrow_mut().token = Some(token);
            debug!("control client connected");
        }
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

/// One place in the count of connected clients, given back on drop. A
/// log follower's thread holds its client's place, so the count is shared
/// across threads, and dropping a place logs nothing.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(clients: &Arc<AtomicUsize>) -> Self {
        clients.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(clients))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Why a client's reply waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// A `settled` request waits for the compositor to settle.
    Settled,
    /// A `dump-trace` request writes its file on a thread, or waits for
    /// the dump before it to be written.
    Dump,
}

/// A connected client: what it sent that has no newline yet, and the
/// replies it has not read.
struct Client {
    /// The event loop, where a log follower's hang-up is watched.
    handle: LoopHandle<'static, Session>,
    /// The client's socket, which its event source watches too.
    stream: Rc<UnixStream>,
    input: Vec<u8>,
    output: Vec<u8>,
    /// The client hung up or was refused. Close once the replies are out.
    closing: bool,
    /// A reply waits for the compositor to settle or for a dump's
    /// file, or the one before it, to be written. The lines after it wait too, so the replies
    /// keep the order of the requests.
    pending: Option<Pending>,
    /// The client's place among the connected ones, until a log follower
    /// takes the connection over.
    slot: Option<Slot>,
    /// The client's event source, which a later dispatch's read removes
    /// when the client is done.
    token: Option<RegistrationToken>,
    /// A later dispatch reads on, since this one read as much as it may.
    resuming: bool,
}

impl Drop for Client {
    fn drop(&mut self) {
        if self.slot.is_some() {
            debug!("control client disconnected");
        }
    }
}

/// What a request comes to: a reply, a log follower that takes the
/// connection over, a trace dump that writes on a thread, or a dump that
/// waits for the one writing.
enum Outcome {
    Reply(Value),
    Follow(Follow, Option<Directives>),
    Dump(TraceSnapshot, PathBuf),
    DumpWaits,
}

/// The control clients whose `settled` request waits for the compositor to
/// settle.
#[derive(Default)]
pub(crate) struct Settling(Vec<Weak<RefCell<Client>>>);

/// The control clients whose `dump-trace` waits for the dump writing,
/// oldest first. Each has at most one, since its later lines wait behind
/// it, so the queue is bounded by the clients.
#[derive(Debug, Default)]
pub(crate) struct DumpQueue(VecDeque<Weak<RefCell<Client>>>);

/// Start the dump of the oldest waiting client, once no dump writes. A
/// client that hung up is skipped, and so is one whose dump is answered
/// at once, as one that finds no folder is.
fn start_waiting_dump(session: &mut Session) {
    while !session.comp.trace.writing {
        let Some(waiter) = session.comp.trace.waiting.0.pop_front() else {
            return;
        };
        if let Some(client) = waiter.upgrade() {
            client.borrow_mut().take_turn(&waiter, session);
        }
    }
}

/// Answer each control client whose `settled` request waits, once the
/// compositor has settled. The event loop calls this after each turn.
pub(crate) fn wake_settled(session: &mut Session) {
    if session.comp.settling.0.is_empty() || !session.comp.settled() {
        return;
    }
    for waiter in std::mem::take(&mut session.comp.settling.0) {
        if let Some(client) = waiter.upgrade() {
            client.borrow_mut().settle(&waiter, session);
        }
    }
}

impl Client {
    /// Read and answer what the client sent, and write what it can take.
    fn ready(
        &mut self,
        me: &Weak<RefCell<Self>>,
        readiness: Readiness,
        session: &mut Session,
    ) -> PostAction {
        let stream = Rc::clone(&self.stream);
        if readiness.readable && !self.closing && self.read(&stream, me, session).is_err() {
            return PostAction::Remove;
        }
        // A reply that waits for a client gone for good would hold its
        // place among the clients for as long as the WM takes.
        if self.pending.is_some() && self.closing && hung_up(&stream) {
            debug!("dropped a control client that hung up while its reply waited");
            return PostAction::Remove;
        }
        if self.flush(&stream).is_err() {
            return PostAction::Remove;
        }
        if self.output.len() > MAX_BACKLOG {
            warn!(
                backlog = self.output.len(),
                "dropped a control client that stopped reading"
            );
            return PostAction::Remove;
        }
        if self.done() {
            discard_input(&stream);
            PostAction::Remove
        } else {
            PostAction::Continue
        }
    }

    /// Whether the client hung up or was refused, and every reply is out.
    const fn done(&self) -> bool {
        self.closing && self.pending.is_none() && self.output.is_empty()
    }

    /// Answer the `settled` request that waits, now that the compositor
    /// has settled, and the lines that waited behind it, then write what
    /// the client can take. A client that is done closes on its next event,
    /// which its read of the reply brings, as that frees room to write.
    fn settle(&mut self, me: &Weak<RefCell<Self>>, session: &mut Session) {
        if self.pending != Some(Pending::Settled) {
            return;
        }
        self.pending = None;
        self.queue(&json!({"reply": "settled"}));
        self.answer_input(me, session);
        let stream = Rc::clone(&self.stream);
        // A failed write shows again on the client's next event, which
        // ends it.
        self.flush(&stream).ok();
    }

    /// Read until the socket is empty, answering each whole line, but at
    /// most [`READS_PER_DISPATCH`] times: then a later dispatch reads on,
    /// since the edge-triggered source would not fire again for what is
    /// left. Stop early once the unread replies pass [`MAX_BACKLOG`]: the
    /// caller flushes them, and drops the client if they still pass it.
    fn read(
        &mut self,
        stream: &UnixStream,
        me: &Weak<RefCell<Self>>,
        session: &mut Session,
    ) -> io::Result<()> {
        let mut buf = [0; 4096];
        for _ in 0..READS_PER_DISPATCH {
            if self.closing || self.output.len() > MAX_BACKLOG {
                break;
            }
            match nonblocking::read(stream, &mut buf) {
                Ok(Got::End) => {
                    self.closing = true;
                    self.answer_input(me, session);
                }
                Ok(Got::Bytes(read)) => {
                    self.input.extend_from_slice(&buf[..read]);
                    self.answer_input(me, session);
                    if self.input.len() > MAX_BACKLOG {
                        warn!(
                            backlog = self.input.len(),
                            "dropped a control client that sent too much behind a waiting reply"
                        );
                        return Err(io::Error::other("too much input behind a waiting reply"));
                    }
                }
                Ok(Got::Nothing) => return Ok(()),
                Err(err) => {
                    debug!(%err, "control client read failed");
                    return Err(err);
                }
            }
        }
        if !self.closing {
            self.read_on(me);
        }
        Ok(())
    }

    /// Read on in a later dispatch of the event loop, as if the socket
    /// were readable again, and remove the client's source if that read
    /// finds it done. An immediate timer wakes the loop for it, as an idle
    /// callback would not.
    fn read_on(&mut self, me: &Weak<RefCell<Self>>) {
        if std::mem::replace(&mut self.resuming, true) {
            return;
        }
        let me = Weak::clone(me);
        let handle = self.handle.clone();
        let added = self
            .handle
            .insert_source(Timer::immediate(), move |_, (), session| {
                let Some(client) = me.upgrade() else {
                    return TimeoutAction::Drop;
                };
                let readable = Readiness {
                    readable: true,
                    writable: true,
                    error: false,
                };
                let action = {
                    let mut client = client.borrow_mut();
                    client.resuming = false;
                    client.ready(&me, readable, session)
                };
                if matches!(action, PostAction::Remove) {
                    let token = client.borrow_mut().token.take();
                    if let Some(token) = token {
                        handle.remove(token);
                    }
                }
                TimeoutAction::Drop
            });
        if let Err(err) = added {
            // The rest waits for the client's next write.
            warn!(err = %err.error, "could not read on from a control client later");
            self.resuming = false;
        }
    }

    /// Answer every whole line in the input, then, once the client hung
    /// up, its last line, which has no newline. Refuse and close once the
    /// unfinished line is too long. A reply that waits holds the lines
    /// after it.
    fn answer_input(&mut self, me: &Weak<RefCell<Self>>, session: &mut Session) {
        // Lines are read by a cursor and drained once, so a read of many
        // short lines costs its length, not its length squared.
        let mut start = 0;
        while self.pending.is_none()
            && let Some(len) = self.input[start..].iter().position(|byte| *byte == b'\n')
        {
            let line = self.input[start..start + len].to_vec();
            start += len + 1;
            self.answer(&line, me, session);
            // A refusal or a follower clears what is left.
            if self.input.is_empty() {
                start = 0;
                break;
            }
        }
        self.input.drain(..start);
        if self.pending.is_some() {
            return;
        }
        if self.input.len() > MAX_LINE || (self.closing && !self.input.is_empty()) {
            let line = std::mem::take(&mut self.input);
            self.answer(&line, me, session);
        }
    }

    /// Queue the reply to one line. Blank lines get none, unless they are
    /// too long.
    fn answer(&mut self, line: &[u8], me: &Weak<RefCell<Self>>, session: &mut Session) {
        if line.len() <= MAX_LINE && line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let reply = match Request::decode(line) {
            Ok(Request::Settled) if !session.comp.settled() => {
                debug!("control request: settled, which waits for the WM");
                self.pending = Some(Pending::Settled);
                session.comp.settling.0.push(Weak::clone(me));
                return;
            }
            Ok(request) => {
                debug!(?request, "control request");
                match reply(request, &mut session.comp) {
                    Outcome::Reply(reply) => reply,
                    Outcome::Follow(how, filter) => match self.follow(how, filter, session) {
                        Ok(()) => return,
                        Err(refusal) => {
                            debug!(?refusal, "refused a log follower");
                            refusal.reply()
                        }
                    },
                    Outcome::Dump(snapshot, dir) => {
                        match self.start_dump(me, snapshot, dir, session) {
                            Ok(()) => return,
                            Err(refusal) => refusal,
                        }
                    }
                    Outcome::DumpWaits => {
                        debug!("control request: dump-trace, which waits for the dump writing");
                        self.pending = Some(Pending::Dump);
                        // A waiter that hung up leaves its place: drop it,
                        // so the queue stays bounded by the clients.
                        session
                            .comp
                            .trace
                            .waiting
                            .0
                            .retain(|waiter| waiter.strong_count() > 0);
                        session.comp.trace.waiting.0.push_back(Weak::clone(me));
                        return;
                    }
                }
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
        self.queue(&reply);
    }

    /// Hand the connection to a log follower, which writes the replies
    /// still queued, then the log. The lines the client sent after the
    /// request get no reply. With a `filter`, it gets only what that
    /// filter lets through. A follower that stays is watched for its
    /// client's hang-up, which ends it; one with a filter sends the WM a new
    /// filter as it starts and as it ends.
    fn follow(
        &mut self,
        how: Follow,
        filter: Option<Directives>,
        session: &mut Session,
    ) -> Result<(), Refusal> {
        let hub = session.comp.log_hub.as_ref().ok_or(Refusal::NoLog)?;
        let clone = || {
            self.stream
                .try_clone()
                .map_err(|err| Refusal::Follower(err.to_string()))
        };
        let stream = clone()?;
        let watched = match how {
            Follow::Ring => None,
            Follow::Live => Some(clone()?),
        };
        let filtered = how == Follow::Live && filter.is_some();
        // A refusal is a reply: the queued replies stay before it.
        if filtered && let Some(filter) = &filter {
            hub.admits(filter).map_err(Refusal::Directive)?;
        }
        let pending = std::mem::take(&mut self.output);
        let follower = SocketFollower::new(stream, pending, self.slot.take());
        let id = hub
            .follow(Box::new(follower), how, filter)
            .map_err(|err| match err {
                FollowError::Filter(err) => Refusal::Directive(err),
                FollowError::Thread(err) => Refusal::Follower(err.to_string()),
            })?;
        debug!(filtered, "control client follows the log");
        if let Some(watched) = watched {
            watch_follower(&self.handle, watched, id, filtered, session);
        }
        if filtered
            && session.comp.wm_log_lowered()
            && let Some(log_hub) = &session.comp.log_hub
        {
            log_hub.notify_follower(id, LOWERED_NOTE);
        }
        self.closing = true;
        self.input.clear();
        Ok(())
    }

    /// Start the dump that waited for another, now that its turn has
    /// come: its snapshot is of the ring as it stands now. A dump that
    /// cannot start is answered at once, then the lines behind it.
    fn take_turn(&mut self, me: &Weak<RefCell<Self>>, session: &mut Session) {
        if self.pending != Some(Pending::Dump) {
            return;
        }
        let refusal = match session.comp.begin_dump() {
            Ok((snapshot, dir)) => match self.start_dump(me, snapshot, dir, session) {
                Ok(()) => return,
                Err(refusal) => refusal,
            },
            Err(err) => trace_refusal(&err),
        };
        self.pending = None;
        self.queue(&refusal);
        self.answer_input(me, session);
        let stream = Rc::clone(&self.stream);
        // A failed write shows again on the client's next event, which
        // ends it.
        self.flush(&stream).ok();
    }

    /// Write `snapshot` to `dir` on a thread, then reply with the file's
    /// path. The event loop never waits on the file: recording goes on
    /// while the thread writes, and the reply comes on a later turn. The
    /// replies to the lines after the request wait for it, so they keep
    /// the order of the requests. Once it replies, the oldest dump that
    /// waits for it starts. A dump that cannot start returns its refusal.
    fn start_dump(
        &mut self,
        me: &Weak<RefCell<Self>>,
        snapshot: TraceSnapshot,
        dir: PathBuf,
        session: &mut Session,
    ) -> Result<(), Value> {
        let (sender, receiver) = channel::sync_channel(1);
        let me = Weak::clone(me);
        let mut answered = false;
        let inserted = self.handle.insert_source(
            receiver,
            move |event: channel::Event<Result<PathBuf, TraceError>>, (), later: &mut Session| {
                let Some(written) = dump_answer(event, &mut answered) else {
                    return;
                };
                later.comp.trace.writing = false;
                // The next dump starts before this client's later lines
                // are read, so a dump they ask for waits behind it.
                start_waiting_dump(later);
                let reply = match written {
                    Ok(path) => {
                        info!(path = %path.display(), "wrote a flight-recorder trace");
                        json!({"reply": "dump-trace", "path": path.to_string_lossy()})
                    }
                    Err(err) => {
                        warn!(%err, "could not write a flight-recorder trace");
                        trace_refusal(&err)
                    }
                };
                let Some(client) = me.upgrade() else {
                    return;
                };
                let mut client = client.borrow_mut();
                client.pending = None;
                client.queue(&reply);
                client.answer_input(&me, later);
                // This source runs apart from the client's own, so flush
                // what was queued instead of waiting for its next event.
                let stream = Rc::clone(&client.stream);
                client.flush(&stream).ok();
            },
        );
        if let Err(err) = inserted {
            session.comp.trace.writing = false;
            return Err(trace_refusal(&TraceError::Write {
                path: dir,
                source: io::Error::other(err.error.to_string()),
            }));
        }
        self.pending = Some(Pending::Dump);
        let writer = std::thread::Builder::new()
            .name("wmonad-trace".to_owned())
            .spawn(move || {
                // The reply's source is gone only when the compositor is.
                let _sent = sender.send(write_trace_file(&dir, &snapshot));
            });
        // A writer that never started drops its sender, and the reply's
        // source answers the dump as stopped.
        if let Err(err) = writer {
            warn!(%err, "could not start the flight-recorder trace's writer");
        }
        Ok(())
    }

    /// Queue `reply` as one line.
    fn queue(&mut self, reply: &Value) {
        self.output.extend_from_slice(reply.to_string().as_bytes());
        self.output.push(b'\n');
    }

    /// Write queued replies until the socket is full.
    fn flush(&mut self, stream: &UnixStream) -> io::Result<()> {
        while !self.output.is_empty() {
            match nonblocking::write(stream, &self.output) {
                Ok(Sent::Bytes(written)) => {
                    self.output.drain(..written);
                }
                Ok(Sent::Nothing) => return Ok(()),
                Err(err) => {
                    debug!(%err, "control client write failed");
                    return Err(err);
                }
            }
        }
        Ok(())
    }
}

/// Watch a log follower's client on `handle` until it hangs up, then end
/// follower `id`. With a filter of its own, `filtered`, the WM gets the new
/// effective filter now and once it ends. A follower that cannot be
/// watched is ended at once, so its filter never outlives its client.
fn watch_follower(
    handle: &LoopHandle<'static, Session>,
    stream: UnixStream,
    id: FollowerId,
    filtered: bool,
    session: &mut Session,
) {
    // With no interest, the event loop wakes only when the socket hangs up
    // or fails. A client that shut down only its writing still reads, and
    // whatever it sends after the request stays unread.
    let watched = handle.insert_source(
        Generic::new(stream, Interest::EMPTY, Mode::Level),
        move |_, _, state| {
            debug!(filtered, "a log follower's client hung up");
            unfollow(state, id, filtered);
            Ok(PostAction::Remove)
        },
    );
    if let Err(err) = watched {
        warn!(err = %err.error, "could not watch a log follower's client, so it ends");
        unfollow(session, id, filtered);
        return;
    }
    if filtered {
        session.comp.send_wm_log_filter();
    }
}

/// End log follower `id`, and send the WM the effective filter without it
/// when it had a filter of its own.
fn unfollow(session: &mut Session, id: FollowerId, filtered: bool) {
    if let Some(hub) = &session.comp.log_hub {
        hub.unfollow(id);
    }
    if filtered {
        session.comp.send_wm_log_filter();
    }
}

/// Whether the client closed its socket for good, so no reply can reach
/// it. One that only shut down its writing still reads.
fn hung_up(stream: &UnixStream) -> bool {
    let mut fds = [PollFd::new(stream, PollFlags::empty())];
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut fds, Some(&now)).is_ok() && fds[0].revents().contains(PollFlags::HUP)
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

/// What a dump's reply source answers for `event`, once: the writer's
/// result, or a refusal when the writer ended with none, as one that never
/// started or that panicked leaves. `answered` says a reply went out.
fn dump_answer(
    event: channel::Event<Result<PathBuf, TraceError>>,
    answered: &mut bool,
) -> Option<Result<PathBuf, TraceError>> {
    let written = match event {
        channel::Event::Msg(written) => written,
        channel::Event::Closed if !*answered => Err(TraceError::Stopped),
        channel::Event::Closed => return None,
    };
    *answered = true;
    Some(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::calloop::EventLoop;
    use test_assert::{assert_matches, assert_ok};

    #[test]
    fn a_dump_whose_writer_ends_with_no_result_is_answered_once() {
        let mut answered = false;
        let first = dump_answer(channel::Event::Closed, &mut answered);
        test_assert::assert_matches!(
            "the answer to a writer that never sent",
            first,
            Some(Err(TraceError::Stopped))
        );
        assert_eq!(
            dump_answer(channel::Event::Closed, &mut answered).map(|_| ()),
            None
        );
        // The positive control: a writer that sent is answered with what it
        // sent, and its end after that answers nothing.
        let mut sent = false;
        let path = PathBuf::from("/traces/trace-1.wmtrace");
        let reply = dump_answer(channel::Event::Msg(Ok(path.clone())), &mut sent);
        assert_eq!(reply.map(Result::ok), Some(Some(path)));
        assert_eq!(
            dump_answer(channel::Event::Closed, &mut sent).map(|_| ()),
            None
        );
    }

    /// A connected client end, with the server end admitted for `uid`.
    /// Returns the client end and the client count.
    #[track_caller]
    fn admitted(uid: u32) -> (UnixStream, Arc<AtomicUsize>, EventLoop<'static, Session>) {
        let event_loop: EventLoop<'static, Session> =
            assert_ok!("the new event loop", EventLoop::try_new());
        let (client, server) = assert_ok!("the socket pair", UnixStream::pair());
        let clients = Arc::new(AtomicUsize::new(0));
        admit(&event_loop.handle(), server, uid, &clients);
        (client, clients, event_loop)
    }

    fn own_uid() -> u32 {
        rustix::process::getuid().as_raw()
    }

    #[test]
    fn a_client_of_this_user_is_admitted() {
        let (client, clients, _loop) = admitted(own_uid());
        assert_eq!(clients.load(Ordering::Relaxed), 1);
        client
            .set_nonblocking(true)
            .unwrap_or_else(|err| panic!("{err}"));
        let mut buf = [0; 1];
        let read = (&client).read(&mut buf);
        assert_matches!(
            "the read on a connection that stays open",
            &read,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn a_client_of_another_user_is_closed() {
        let (client, clients, _loop) = admitted(own_uid().wrapping_add(1));
        assert_eq!(clients.load(Ordering::Relaxed), 0);
        let mut buf = [0; 1];
        let read = (&client).read(&mut buf);
        assert_matches!("the read on a connection that is closed", read, Ok(0));
    }
}
