//! What `wmonad log` shows of a running session: the records its ring
//! holds, read over the control socket, and with `--follow` each new one.
//! With no session running, it shows the last session's file instead
//! (`show_latest`).

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use rustix::fd::OwnedFd;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use serde_json::Value;
use thiserror::Error;

use super::format::TextStyle;
use super::read::read_line;
use super::show::{EventStart, LatestError, Query, ShowError, show_from, show_latest, write_one};
use super::start::LogEnv;
use super::stderr::use_color;
use crate::clock::Clock;

/// The line a follower sends once the ring's records are out.
const CAUGHT_UP: &str = r#"{"log":"caught-up"}"#;

/// A note for the person who runs `wmonad log`, with its severity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// Something was left out or could not be done as asked.
    Warning(String),
    /// How the command went, such as that the session ended.
    Notice(String),
}

/// Why `wmonad log` could not show the log.
#[derive(Debug, Error)]
pub enum LogError {
    /// No session runs, and the last session's file cannot be shown.
    #[error(transparent)]
    Latest(#[from] LatestError),
    /// The session's control socket is there, but it cannot be reached.
    #[error("cannot reach the running session at {}: {source}", path.display())]
    Connect {
        /// The control socket's path.
        path: PathBuf,
        /// Why the connection failed.
        #[source]
        source: io::Error,
    },
    /// The session refused the request, in its own words.
    #[error("the running session refused to show its log: {0}")]
    Refused(String),
    /// The connection to the session failed while it was read.
    #[error("lost the running session's log: {0}")]
    Lost(#[source] io::Error),
    /// The output could not be written, and not because the reader left.
    #[error("cannot write the log to stdout: {0}")]
    Write(#[source] io::Error),
    /// The wait for a session failed.
    #[error("cannot watch for a session to start: {0}")]
    Watch(#[source] io::Error),
}

/// The running session `wmonad log` found.
#[derive(Debug)]
pub enum Found {
    /// A connection to the one running session: the one
    /// `$XDG_RUNTIME_DIR/wmonad/$WAYLAND_DISPLAY.sock` names, as for
    /// `wmonad msg`, or else the only one there is, such as a nested
    /// session's seen from a terminal of the session around it.
    One(UnixStream),
    /// Two or more sessions run, and `WAYLAND_DISPLAY` names none of them:
    /// their displays.
    Several(Vec<String>),
    /// No session runs.
    None,
}

/// Find the running session among the control sockets: the display's,
/// else the only one that a session listens on. A socket left from a
/// session that ended is none.
///
/// # Errors
///
/// When a socket is there but cannot be reached for another reason, such
/// as its mode.
pub fn find_session(env: &LogEnv) -> Result<Found, LogError> {
    let Some(dir) = control_dir(env) else {
        return Ok(Found::None);
    };
    let own = env.wayland_display.as_deref().and_then(socket_name);
    if let Some(name) = &own
        && let Some(stream) = connect(&dir.join(name))?
    {
        return Ok(Found::One(stream));
    }
    let names: Vec<OsString> = std::fs::read_dir(&dir).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name())
                .filter(|name| is_socket_name(name) && Some(name) != own.as_ref())
                .collect()
        },
    );
    let mut live = Vec::new();
    for name in names {
        if let Some(stream) = connect(&dir.join(&name))? {
            live.push((name, stream));
        }
    }
    if live.len() > 1 {
        let mut displays: Vec<String> = live
            .iter()
            .map(|(name, _)| {
                let name = name.to_string_lossy();
                name.strip_suffix(".sock").unwrap_or(&name).to_owned()
            })
            .collect();
        displays.sort();
        return Ok(Found::Several(displays));
    }
    Ok(live
        .pop()
        .map_or(Found::None, |(_, stream)| Found::One(stream)))
}

/// The folder of the control sockets, `$XDG_RUNTIME_DIR/wmonad`.
fn control_dir(env: &LogEnv) -> Option<PathBuf> {
    let runtime = Path::new(env.xdg_runtime_dir.as_deref()?);
    runtime.is_absolute().then(|| runtime.join("wmonad"))
}

/// The control socket's file name for `display`, which must be a plain
/// name.
fn socket_name(display: &std::ffi::OsStr) -> Option<OsString> {
    let bytes = display.as_bytes();
    if bytes.is_empty() || bytes.contains(&b'/') || bytes.starts_with(b".") {
        return None;
    }
    let mut name = display.to_owned();
    name.push(".sock");
    Some(name)
}

/// Whether `name` is a control socket's: `<display>.sock`. A socket the
/// compositor still sets up has a name that starts with a dot.
fn is_socket_name(name: &std::ffi::OsStr) -> bool {
    let bytes = name.as_bytes();
    bytes.ends_with(b".sock") && bytes.len() > ".sock".len() && !bytes.starts_with(b".")
}

/// Connect to the control socket at `path`. `None` when nothing listens
/// there.
fn connect(path: &Path) -> Result<Option<UnixStream>, LogError> {
    match UnixStream::connect(path) {
        Ok(stream) => Ok(Some(stream)),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(source) => Err(LogError::Connect {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Show the log for `wmonad log` on `out`, as `query` asks.
///
/// It shows the running session's log, or the last session's file when
/// none runs, or two or more and none is the display's. With `follow`,
/// it waits for a session when none runs, and for the next one each time
/// one ends, until it is stopped or its reader goes. Each note for a
/// person goes to `note` as it comes, such as records dropped while
/// following, or that the session ended.
///
/// # Errors
///
/// When neither log can be shown, the session refuses, or `out` cannot
/// be written. A reader that closes `out` early ends the output with no
/// error.
pub fn show_log(
    query: &Query,
    env: &LogEnv,
    out_is_terminal: bool,
    out: &mut impl Write,
    note: &mut impl FnMut(Note),
    clock: &dyn Clock,
) -> Result<(), LogError> {
    let style = TextStyle {
        color: use_color(out_is_terminal, env.no_color.as_deref()),
        zone: env.zone.clone(),
    };
    let found = find_session(env)?;
    match (found, query.follow, control_dir(env)) {
        (Found::One(stream), false, _) => {
            note_zone(env, note);
            return show_live(&stream, query, clock.wall(), &style, out, note).map(drop);
        }
        (Found::One(stream), true, Some(dir)) => {
            note_zone(env, note);
            let mut watch = SessionWatch::new(&dir).map_err(LogError::Watch)?;
            return follow_sessions(
                Some(stream),
                &mut watch,
                query,
                &style,
                out,
                note,
                clock,
                &mut || true,
            );
        }
        (Found::None, true, Some(dir)) => {
            note_zone(env, note);
            let mut watch = SessionWatch::new(&dir).map_err(LogError::Watch)?;
            return follow_sessions(
                None,
                &mut watch,
                query,
                &style,
                out,
                note,
                clock,
                &mut || true,
            );
        }
        (Found::Several(displays), _, _) => note(Note::Warning(format!(
            "{} sessions are running and WAYLAND_DISPLAY names none of them, so this is the last session's log; to show one, set WAYLAND_DISPLAY to its display: {}",
            displays.len(),
            displays.join(", ")
        ))),
        (Found::One(_) | Found::None, true, None) => note(Note::Notice(
            "XDG_RUNTIME_DIR is not an absolute folder, so no session can be found; this is the last session's log".to_owned(),
        )),
        (Found::None, false, _) => {}
    }
    for line in show_latest(query, env, out_is_terminal, out, clock)? {
        note(Note::Warning(line));
    }
    Ok(())
}

/// Note that times show in UTC, when the system's zone was not found.
fn note_zone(env: &LogEnv, note: &mut impl FnMut(Note)) {
    if let Some(zone) = &env.zone_note {
        note(Note::Warning(format!("{zone}; wmonad log shows UTC too")));
    }
}

/// Follow one session after another.
///
/// It follows `first`, or the first session to start when it is `None`,
/// then, each time one ends, the next. It stops when its reader goes, or,
/// as only tests ask, when `more` says no after a session ends.
///
/// # Errors
///
/// As [`show_live`], or when the wait for a session fails.
#[expect(
    clippy::too_many_arguments,
    reason = "a follow reads one session at a time, and each session needs its own stream, watch, query, style, output, notes, clock and stop"
)]
pub fn follow_sessions(
    first: Option<UnixStream>,
    watch: &mut SessionWatch,
    query: &Query,
    style: &TextStyle,
    out: &mut impl Write,
    note: &mut impl FnMut(Note),
    clock: &dyn Clock,
    more: &mut impl FnMut() -> bool,
) -> Result<(), LogError> {
    let mut stream = if let Some(stream) = first {
        stream
    } else {
        note(Note::Notice(
            "no session is running; waiting for one to start".to_owned(),
        ));
        watch.next_session()?
    };
    loop {
        watch.forget_pending();
        if show_live(&stream, query, clock.wall(), style, out, note)? == Ended::Reader || !more() {
            return Ok(());
        }
        note(Note::Notice(
            "the session ended; waiting for the next one".to_owned(),
        ));
        stream = watch.next_session()?;
    }
}

/// A watch on the control sockets' folder, for the next session to start.
#[derive(Debug)]
pub struct SessionWatch {
    fd: OwnedFd,
    /// The control sockets' folder, `$XDG_RUNTIME_DIR/wmonad`.
    dir: PathBuf,
    /// Whether `dir` is watched yet: from the first wait or the first
    /// session reached, once it exists. Until then its parent is watched
    /// for it.
    watching_dir: bool,
}

impl SessionWatch {
    /// Watch for `dir` to appear. The first wait starts the watch of `dir`
    /// and looks through it. When a session is reached first, the watch
    /// starts then, and what `dir` holds counts as seen.
    ///
    /// # Errors
    ///
    /// When the watch cannot be made.
    pub fn new(dir: &Path) -> io::Result<Self> {
        let fd = inotify::init(CreateFlags::CLOEXEC)?;
        let watch = Self {
            fd,
            dir: dir.to_owned(),
            watching_dir: false,
        };
        if let Some(parent) = dir.parent() {
            inotify::add_watch(&watch.fd, parent, WatchFlags::CREATE | WatchFlags::MOVED_TO)?;
        }
        Ok(watch)
    }

    /// Start watching `dir` once it exists. True when the watch starts
    /// here: a socket made before it has no event, so the caller looks.
    fn watch_dir(&mut self) -> bool {
        if !self.watching_dir
            && inotify::add_watch(
                &self.fd,
                &self.dir,
                WatchFlags::CREATE | WatchFlags::MOVED_TO,
            )
            .is_ok()
        {
            self.watching_dir = true;
            return true;
        }
        false
    }

    /// Drop the events so far, and start watching the folder if it is not
    /// watched yet. The session just reached is not a new one. No other
    /// socket in the folder now is a new one either.
    fn forget_pending(&mut self) {
        self.watch_dir();
        // A watch that cannot be read now fails the next wait instead.
        rustix::fs::fcntl_setfl(&self.fd, rustix::fs::OFlags::NONBLOCK).unwrap_or_default();
        let mut buf = [MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.fd, &mut buf);
        while events.next().is_ok() {}
        rustix::fs::fcntl_setfl(&self.fd, rustix::fs::OFlags::empty()).unwrap_or_default();
    }

    /// Wait until a control socket appears that a session listens on, and
    /// return a connection to it.
    ///
    /// # Errors
    ///
    /// When the watch cannot be read.
    pub fn next_session(&mut self) -> Result<UnixStream, LogError> {
        loop {
            let mut appeared = self.scan_if_newly_watched();
            if appeared.is_empty() {
                appeared = self.read_events()?;
                appeared.extend(self.scan_if_newly_watched());
            }
            for name in appeared.iter().filter(|name| is_socket_name(name)) {
                if let Some(stream) = connect(&self.dir.join(name))? {
                    return Ok(stream);
                }
            }
        }
    }

    /// The names in the folder once its watch starts here: a socket made
    /// before the watch has no event. Empty while the folder is missing or
    /// was watched already.
    fn scan_if_newly_watched(&mut self) -> Vec<OsString> {
        if !self.watch_dir() {
            return Vec::new();
        }
        std::fs::read_dir(&self.dir).map_or_else(
            |_| Vec::new(),
            |entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name())
                    .collect()
            },
        )
    }

    /// Wait for the next events, and return the names they are about.
    fn read_events(&self) -> Result<Vec<OsString>, LogError> {
        let mut buf = [MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.fd, &mut buf);
        let mut names = Vec::new();
        loop {
            match events.next() {
                Ok(event) => {
                    if let Some(name) = event.file_name() {
                        names.push(OsString::from(std::ffi::OsStr::from_bytes(name.to_bytes())));
                    }
                }
                Err(rustix::io::Errno::INTR) => {}
                Err(errno) => return Err(LogError::Watch(errno.into())),
            }
            if events.is_buffer_empty() {
                return Ok(names);
            }
        }
    }
}

/// Ask the session on `stream` for its log and show it on `out`.
///
/// As `query` asks, it shows the ring's records cut to its window and
/// count, then, with `follow`, each new record until the session ends.
/// `now` ends the time window.
///
/// # Errors
///
/// When the session refuses, the connection fails, or `out` cannot be
/// written. A reader that closes `out` early ends the output with no error.
pub fn show_live(
    stream: &UnixStream,
    query: &Query,
    now: Timestamp,
    style: &TextStyle,
    out: &mut impl Write,
    note: &mut impl FnMut(Note),
) -> Result<Ended, LogError> {
    let mut writer = stream;
    writer
        .write_all(request(query).as_bytes())
        .map_err(LogError::Lost)?;
    let mut reader = BufReader::new(stream);
    let mut ring = Vec::new();
    let mut line = Vec::new();
    let mut caught_up = false;
    let mut first = true;
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {}
            // A session that ends mid-ring, such as one that crashed, ends
            // it for a follower, which waits for the next one.
            Err(_) if query.follow => break,
            Err(err) => return Err(LogError::Lost(err)),
        }
        match control(&line) {
            Some(Control::Refused(message)) if first => return Err(LogError::Refused(message)),
            Some(Control::CaughtUp) => {
                caught_up = true;
                break;
            }
            Some(Control::Dropped(count)) => note(Note::Warning(dropped(count))),
            Some(Control::Notice(text)) => note(Note::Notice(text)),
            Some(Control::Refused(_)) | None => ring.extend_from_slice(&line),
        }
        first = false;
    }
    // The ring and the records after it are one stream to `--since-event`.
    let mut event_start = EventStart::of(query);
    match show_from(ring.as_slice(), query, &mut event_start, now, style, out) {
        Ok(shown) => {
            if shown.unreadable > 0 {
                note(Note::Warning(unreadable(shown.unreadable)));
            }
        }
        Err(ShowError::Write(err)) => return written(err),
        Err(ShowError::Read(err)) => return Err(LogError::Lost(err)),
    }
    if query.follow
        && caught_up
        && let Err(err) = follow(&mut reader, query, &mut event_start, style, out, note)
    {
        return written(err);
    }
    Ok(Ended::Session)
}

/// The `log` request line for `query`.
fn request(query: &Query) -> String {
    let follow = if query.follow { ",\"follow\":true" } else { "" };
    let filter = query.filter.as_ref().map_or_else(String::new, |filter| {
        format!(",\"filter\":{}", Value::String(filter.to_string()))
    });
    format!("{{\"request\":\"log\"{follow}{filter}}}\n")
}

/// How a session's log ended for `wmonad log`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The session sent all it had to send, or ended.
    Session,
    /// The reader of the output went, as `| head` does.
    Reader,
}

/// Show each new record from `reader` on `out` until the session closes
/// the connection, with `event_start` carried on from the ring before it.
fn follow(
    reader: &mut impl BufRead,
    query: &Query,
    event_start: &mut EventStart,
    style: &TextStyle,
    out: &mut impl Write,
    note: &mut impl FnMut(Note),
) -> io::Result<()> {
    let mut line = Vec::new();
    let mut shown = String::new();
    loop {
        line.clear();
        // A session that ended mid-line has closed the connection too.
        let Ok(read) = reader.read_until(b'\n', &mut line) else {
            return Ok(());
        };
        if read == 0 {
            return Ok(());
        }
        match control(&line) {
            Some(Control::Dropped(count)) => {
                note(Note::Warning(dropped(count)));
                continue;
            }
            Some(Control::Notice(text)) => {
                note(Note::Notice(text));
                continue;
            }
            Some(Control::CaughtUp | Control::Refused(_)) | None => {}
        }
        let stored = std::str::from_utf8(&line)
            .ok()
            .and_then(|text| read_line(text).ok());
        match stored {
            Some(stored) if !(event_start.reached(&stored) && query.shows(&stored)) => {}
            Some(stored) => match write_one(&mut shown, &stored, query, style, out) {
                Ok(()) => out.flush()?,
                Err(ShowError::Write(err) | ShowError::Read(err)) => return Err(err),
            },
            None => note(Note::Warning(unreadable(1))),
        }
    }
}

/// The end of a show whose write failed with `err`: the reader went, as
/// `| head` leaves it, or the output failed.
fn written(err: io::Error) -> Result<Ended, LogError> {
    if err.kind() == io::ErrorKind::BrokenPipe {
        Ok(Ended::Reader)
    } else {
        Err(LogError::Write(err))
    }
}

/// A line of the session's that is not a record.
enum Control {
    /// The ring's records are out.
    CaughtUp,
    /// This many records were dropped before the next one.
    Dropped(u64),
    /// A notice about the log, in the session's words.
    Notice(String),
    /// An error reply, with its message.
    Refused(String),
}

/// What `line` says, when it is not a record. A record's line starts with
/// its `seq`, so only these start with `{"log"` or `{"error"`.
fn control(line: &[u8]) -> Option<Control> {
    let trimmed = line.trim_ascii_end();
    if !(trimmed.starts_with(b"{\"log\"") || trimmed.starts_with(b"{\"error\"")) {
        return None;
    }
    if trimmed == CAUGHT_UP.as_bytes() {
        return Some(Control::CaughtUp);
    }
    let value: Value = serde_json::from_slice(trimmed).ok()?;
    if let Some(count) = value.get("count").and_then(Value::as_u64)
        && value.get("log").and_then(Value::as_str) == Some("dropped")
    {
        return Some(Control::Dropped(count));
    }
    if value.get("log").and_then(Value::as_str) == Some("notice")
        && let Some(text) = value.get("message").and_then(Value::as_str)
    {
        return Some(Control::Notice(text.to_owned()));
    }
    value.get("error").map(|_| {
        Control::Refused(
            value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no reason given")
                .to_owned(),
        )
    })
}

/// The note on `count` dropped records.
fn dropped(count: u64) -> String {
    if count == 1 {
        "1 record was dropped: wmonad log read too slowly to keep up".to_owned()
    } else {
        format!("{count} records were dropped: wmonad log read too slowly to keep up")
    }
}

/// The note on `count` lines from the session that are not records.
fn unreadable(count: usize) -> String {
    if count == 1 {
        "a line from the session is not a log record and was left out".to_owned()
    } else {
        format!("{count} lines from the session are not log records and were left out")
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use test_assert::assert_ok;
    use wmonad_test_support::fs::make_dir;
    use wmonad_test_support::socket::{listen_at, short_temp_dir};
    use wmonad_test_support::turns::finished;

    use super::SessionWatch;

    /// A session whose socket appears in a folder that did not exist when
    /// its watch started. `reached` says whether the follower reached it
    /// before it waits.
    #[track_caller]
    fn waits_after(reached: bool) -> Vec<OsString> {
        let runtime = short_temp_dir();
        let (dir, mut watch) = watched_before_its_folder(runtime.path());
        let _session = assert_ok!(
            "the session's socket",
            listen_at(&dir.join("wayland-1.sock"))
        );
        if reached {
            watch.forget_pending();
        }
        watch.scan_if_newly_watched()
    }

    #[test]
    fn a_session_in_the_folder_before_its_watch_is_found_by_the_first_wait() {
        let runtime = short_temp_dir();
        let dir = runtime.path().join("wmonad");
        make_dir(&dir, 0o700);
        // A session that started after the search for one, but before the
        // watch.
        let _session = assert_ok!(
            "the session's socket",
            listen_at(&dir.join("wayland-1.sock"))
        );
        let mut watch = assert_ok!("the watch", SessionWatch::new(&dir));
        assert_eq!(
            watch.scan_if_newly_watched(),
            [OsString::from("wayland-1.sock")]
        );
    }

    #[test]
    fn waits_next_session_reads_two_sockets_made_after_the_watch_started() {
        // Both sockets are made before the wait reads, so the wait's one
        // read holds both events. The first is stale, nothing listens on
        // it, so the wait finds a session only by reading past it to the
        // second. The wait blocks, so it runs under the test's own deadline.
        finished(
            "the next session after two sockets",
            || {
                let runtime = short_temp_dir();
                let (dir, mut watch) = watched_before_its_folder(runtime.path());
                assert_eq!(watch.scan_if_newly_watched(), Vec::<OsString>::new());
                drop(assert_ok!(
                    "the stale session's socket",
                    listen_at(&dir.join("wayland-1.sock"))
                ));
                let _live = assert_ok!(
                    "the live session's socket",
                    listen_at(&dir.join("wayland-2.sock"))
                );
                let _stream = assert_ok!("the next session", watch.next_session());
            },
            || "the watch had found no session".to_owned(),
        );
    }

    /// The control folder under `runtime` and a watch on it, started
    /// before the folder existed, with the folder made after it.
    #[track_caller]
    fn watched_before_its_folder(runtime: &std::path::Path) -> (std::path::PathBuf, SessionWatch) {
        let dir = runtime.join("wmonad");
        let watch = assert_ok!("the watch", SessionWatch::new(&dir));
        make_dir(&dir, 0o700);
        (dir, watch)
    }

    #[test]
    fn a_session_reached_before_its_folder_was_watched_is_no_new_one() {
        // The positive control: a socket made before the folder's watch has
        // no event, so the first wait looks for it.
        assert_eq!(waits_after(false), [OsString::from("wayland-1.sock")]);
        // A session the follower reached is not the next one, even when the
        // folder's watch starts only after it.
        assert_eq!(waits_after(true), Vec::<OsString>::new());
    }
}
