//! What `wmonad log` shows of a running session: its ring over the
//! control socket, then, with `--follow`, each new record, one session
//! after another.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use jiff::SignedDuration;
use test_assert::{assert_matches, assert_ok, assert_some};
use wmonad_comp::log::{
    Change, Ended, Found, Level, LogEnv, LogError, Note, Query, SessionWatch, find_session,
    follow_sessions, show_live, show_log,
};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::FakeSession;
use wmonad_test_support::fs::make_dir;
use wmonad_test_support::log::{PLAIN, bare, json_text, plain_text, write_session_log};
use wmonad_test_support::socket::{connect_at, listen_at, short_temp_dir};
use wmonad_test_support::turns::finished;

use crate::show::about;
use crate::wall0;

/// The line a follower sends once the ring's records are out.
const CAUGHT_UP: &str = "{\"log\":\"caught-up\"}\n";

/// A record's line, as the session sends it, with the message `message`.
fn line(message: &str) -> String {
    json_text(&bare(Level::Info, message), Some(wall0()))
}

/// The text `wmonad log` shows for `line(message)`.
fn shown(message: &str) -> String {
    plain_text(&bare(Level::Info, message), wall0())
}

/// The environment of a terminal whose runtime folder is `runtime` and
/// whose display is `display`.
fn env(runtime: &Path, display: Option<&str>) -> LogEnv {
    LogEnv {
        xdg_runtime_dir: Some(runtime.as_os_str().to_owned()),
        wayland_display: display.map(OsString::from),
        ..LogEnv::default()
    }
}

/// Connect to `session`, show what it sends as `query` asks, and return
/// the output, the notes and the request it got.
#[track_caller]
fn live(
    session: FakeSession,
    query: &Query,
) -> (String, Vec<Note>, String, Result<Ended, LogError>) {
    let stream = assert_ok!("the connection", connect_at(session.path()));
    let mut out = Vec::new();
    let mut notes = Vec::new();
    let result = show_live(&stream, query, wall0(), &PLAIN, &mut out, &mut |note| {
        notes.push(note);
    });
    let request = session.request();
    (
        String::from_utf8_lossy(&out).into_owned(),
        notes,
        request,
        result,
    )
}

#[test]
fn waits_the_ring_shows_as_text_cut_to_the_newest() {
    let runtime = short_temp_dir();
    let script = [line("a"), line("b"), line("c")].concat();
    let session = FakeSession::start(&runtime.path().join("wmonad"), "wayland-1", script.into());
    let query = Query {
        last: Some(2),
        ..Query::default()
    };
    let (out, notes, request, result) = live(session, &query);
    assert_eq!(assert_ok!("the live log", result), Ended::Session);
    assert_eq!(out, [shown("b"), shown("c")].concat());
    assert_eq!(notes, []);
    assert_eq!(request, "{\"request\":\"log\"}\n");
}

/// Follow a session that plays `script` until it ends, as a plain
/// `--follow` does: what it showed, its notes and the request it sent.
#[track_caller]
fn followed(script: &[String]) -> (String, Vec<Note>, String) {
    let runtime = short_temp_dir();
    let session = FakeSession::start(
        &runtime.path().join("wmonad"),
        "wayland-1",
        script.concat().into(),
    );
    let query = Query {
        follow: true,
        ..Query::default()
    };
    let (out, notes, request, result) = live(session, &query);
    assert_eq!(assert_ok!("the followed log", result), Ended::Session);
    (out, notes, request)
}

#[test]
fn waits_following_shows_the_ring_then_each_new_record_and_notes_drops() {
    let (out, notes, request) = followed(&[
        line("a"),
        CAUGHT_UP.to_owned(),
        "{\"log\":\"dropped\",\"count\":2}\n".to_owned(),
        line("b"),
    ]);
    assert_eq!(out, [shown("a"), shown("b")].concat());
    assert_eq!(
        notes,
        [Note::Warning(
            "2 records were dropped: wmonad log read too slowly to keep up".to_owned()
        )]
    );
    assert_eq!(request, "{\"request\":\"log\",\"follow\":true}\n");
}

#[test]
fn waits_following_with_a_filter_sends_it_with_the_request() {
    let runtime = short_temp_dir();
    let script = [line("a"), CAUGHT_UP.to_owned()].concat();
    let session = FakeSession::start(&runtime.path().join("wmonad"), "wayland-1", script.into());
    let change: Change = assert_ok!("the follower's directives", "wm.layout=trace".parse());
    let query = Query {
        follow: true,
        filter: Some(change.interest()),
        ..Query::default()
    };
    let (out, _, request, result) = live(session, &query);
    assert_eq!(assert_ok!("the followed log", result), Ended::Session);
    assert_eq!(out, shown("a"));
    assert_eq!(
        request,
        "{\"request\":\"log\",\"follow\":true,\"filter\":\"off,wm.layout=trace\"}\n"
    );
}

#[test]
fn waits_following_with_a_filter_shows_only_what_it_lets_through() {
    let runtime = short_temp_dir();
    let warn = |message: &str| json_text(&bare(Level::Warn, message), Some(wall0()));
    let script = [
        line("a"),
        warn("w1"),
        CAUGHT_UP.to_owned(),
        line("b"),
        warn("w2"),
    ]
    .concat();
    let session = FakeSession::start(&runtime.path().join("wmonad"), "wayland-1", script.into());
    let change: Change = assert_ok!("the filter's directives", "warn".parse());
    let query = Query {
        follow: true,
        filter: Some(change.interest()),
        ..Query::default()
    };
    let (out, _, _, result) = live(session, &query);
    assert_eq!(assert_ok!("the followed log", result), Ended::Session);
    let shown_warn = |message: &str| plain_text(&bare(Level::Warn, message), wall0());
    assert_eq!(out, [shown_warn("w1"), shown_warn("w2")].concat());
}

#[test]
fn waits_following_since_an_event_starts_at_its_cycle_and_keeps_all_after() {
    let runtime = short_temp_dir();
    let one = about("one", Some(1), &[7]);
    let script = [
        line("before"),
        json_text(&one, Some(wall0())),
        CAUGHT_UP.to_owned(),
        line("after"),
    ]
    .concat();
    let session = FakeSession::start(&runtime.path().join("wmonad"), "wayland-1", script.into());
    let query = Query {
        follow: true,
        since_event: Some(1),
        ..Query::default()
    };
    let (out, _, _, result) = live(session, &query);
    assert_eq!(assert_ok!("the followed log", result), Ended::Session);
    assert_eq!(out, [plain_text(&one, wall0()), shown("after")].concat());
}

#[test]
fn waits_a_notice_from_the_session_is_noted() {
    let notice = |text: &str| format!("{{\"log\":\"notice\",\"message\":\"{text}\"}}\n");
    let (out, notes, _) = followed(&[
        notice("in the ring"),
        line("a"),
        CAUGHT_UP.to_owned(),
        notice("while following"),
        line("b"),
    ]);
    assert_eq!(out, [shown("a"), shown("b")].concat());
    assert_eq!(
        notes,
        [
            Note::Notice("in the ring".to_owned()),
            Note::Notice("while following".to_owned())
        ]
    );
}

#[test]
fn waits_a_drop_and_a_stray_line_in_the_ring_are_noted() {
    let runtime = short_temp_dir();
    let script = [
        line("a"),
        "{\"log\":\"dropped\",\"count\":1}\n".to_owned(),
        "not a record\n".to_owned(),
        line("b"),
    ]
    .concat();
    let session = FakeSession::start(&runtime.path().join("wmonad"), "wayland-1", script.into());
    let (out, notes, _, result) = live(session, &Query::default());
    assert_eq!(assert_ok!("the live log", result), Ended::Session);
    assert_eq!(out, [shown("a"), shown("b")].concat());
    assert_eq!(
        notes,
        [
            Note::Warning("1 record was dropped: wmonad log read too slowly to keep up".to_owned()),
            Note::Warning(
                "a line from the session is not a log record and was left out".to_owned()
            ),
        ]
    );
}

#[test]
fn waits_a_refusal_is_an_error_in_the_sessions_words() {
    let runtime = short_temp_dir();
    let script = "{\"error\":\"no-log\",\"message\":\"this compositor keeps no log ring\"}\n";
    let session = FakeSession::start(&runtime.path().join("wmonad"), "wayland-1", script.into());
    let (out, _, _, result) = live(session, &Query::default());
    let message = assert_matches!(
        "the outcome of a refused request",
        result,
        Err(LogError::Refused(message)) => message
    );
    assert_eq!(message, "this compositor keeps no log ring");
    assert_eq!(out, "");
}

/// What `find_session` finds from a terminal of `display`: the display
/// of the session it connects to, or `several: <displays>` or `none`.
#[track_caller]
fn found(runtime: &Path, display: Option<&str>, listening: &[(&str, &UnixListener)]) -> String {
    match assert_ok!(
        "the search for a session",
        find_session(&env(runtime, display))
    ) {
        Found::One(stream) => {
            let peer = assert_ok!("the connection's peer", stream.peer_addr());
            let path = assert_some!("the peer's path", peer.as_pathname());
            listening
                .iter()
                .find(|(_, listener)| {
                    listener
                        .local_addr()
                        .ok()
                        .and_then(|addr| addr.as_pathname().map(Path::to_owned))
                        .as_deref()
                        == Some(path)
                })
                .map_or_else(
                    || format!("unknown {}", path.display()),
                    |(name, _)| (*name).to_owned(),
                )
        }
        Found::Several(displays) => format!("several: {}", displays.join(", ")),
        Found::None => "none".to_owned(),
    }
}

/// A socket at `<dir>/<display>.sock` that a session listens on.
#[track_caller]
fn listening(dir: &Path, display: &str) -> UnixListener {
    assert_ok!(
        "a session's socket",
        listen_at(&dir.join(format!("{display}.sock")))
    )
}

#[test]
fn the_session_is_the_displays_else_the_only_one_that_listens() {
    let runtime = short_temp_dir();
    let dir = runtime.path().join("wmonad");
    make_dir(&dir, 0o700);
    let rt = runtime.path();
    assert_eq!(found(rt, Some("wayland-1"), &[]), "none");
    // A socket the compositor still sets up, and one a crashed session
    // left, are no sessions.
    assert_ok!(
        "a staged socket",
        std::fs::write(dir.join(".wayland-2.sock.new"), "")
    );
    drop(listening(&dir, "wayland-1"));
    assert_eq!(found(rt, Some("wayland-1"), &[]), "none");
    let two = listening(&dir, "wayland-2");
    let one = [("wayland-2", &two)];
    assert_eq!(found(rt, Some("wayland-1"), &one), "wayland-2");
    assert_eq!(found(rt, None, &one), "wayland-2");
    let three = listening(&dir, "wayland-3");
    let all = [("wayland-2", &two), ("wayland-3", &three)];
    assert_eq!(
        found(rt, Some("wayland-1"), &all),
        "several: wayland-2, wayland-3"
    );
    assert_eq!(found(rt, Some("wayland-3"), &all), "wayland-3");
    let relative = LogEnv {
        xdg_runtime_dir: Some("run".into()),
        wayland_display: Some("wayland-3".into()),
        ..LogEnv::default()
    };
    assert_matches!(
        "the search from a relative runtime folder",
        find_session(&relative),
        Ok(Found::None)
    );
}

#[test]
fn a_dead_socket_beside_a_live_one_is_not_a_session() {
    let runtime = short_temp_dir();
    let dir = runtime.path().join("wmonad");
    make_dir(&dir, 0o700);
    // A socket file whose listener is gone, beside one that still listens.
    let dead = listening(&dir, "wayland-1");
    let keeper = listening(&dir, "wayland-2");
    drop(dead);
    let only = [("wayland-2", &keeper)];
    assert_eq!(found(runtime.path(), None, &only), "wayland-2");
    assert_eq!(found(runtime.path(), Some("wayland-1"), &only), "wayland-2");
    drop(keeper);
    assert_eq!(found(runtime.path(), None, &[]), "none");
}

#[test]
fn several_sessions_and_no_match_show_the_last_file_and_say_how_to_pick() {
    let runtime = short_temp_dir();
    let state = assert_ok!("the state folder", tempfile::tempdir());
    let dir = runtime.path().join("wmonad");
    make_dir(&dir, 0o700);
    let _two = listening(&dir, "wayland-2");
    let _three = listening(&dir, "wayland-3");
    write_session_log(state.path(), line("from the file").as_bytes());
    let env = LogEnv {
        xdg_state_home: Some(state.path().as_os_str().to_owned()),
        ..env(runtime.path(), Some("wayland-1"))
    };
    let mut out = Vec::new();
    let mut notes = Vec::new();
    for follow in [false, true] {
        let query = Query {
            follow,
            ..Query::default()
        };
        assert_ok!(
            "the log with two sessions",
            show_log(
                &query,
                &env,
                false,
                &mut out,
                &mut |note| notes.push(note),
                &FakeClock::at(wall0())
            )
        );
    }
    assert_eq!(
        String::from_utf8_lossy(&out),
        [shown("from the file"), shown("from the file")].concat()
    );
    let how = Note::Warning(
        "2 sessions are running and WAYLAND_DISPLAY names none of them, so this is the last session's log; to show one, set WAYLAND_DISPLAY to its display: wayland-2, wayland-3".to_owned(),
    );
    assert_eq!(notes, [how.clone(), how]);
}

/// An output whose reader has gone, as `| head` leaves it.
struct Gone;

impl Write for Gone {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn waits_following_stops_when_its_reader_goes() {
    let (runtime, dir, mut watch) = watched();
    let session = FakeSession::start(
        &dir,
        "wayland-1",
        [line("a"), CAUGHT_UP.to_owned(), line("b")].concat().into(),
    );
    let first = match assert_ok!(
        "the search for a session",
        find_session(&env(runtime.path(), Some("wayland-1")))
    ) {
        Found::One(stream) => Some(stream),
        other => panic!("one session, not {other:?}"),
    };
    let mut notes = Vec::new();
    let query = Query {
        follow: true,
        ..Query::default()
    };
    let result = follow_sessions(
        first,
        &mut watch,
        &query,
        &PLAIN,
        &mut Gone,
        &mut |note| notes.push(note),
        &FakeClock::at(wall0()),
        &mut || true,
    );
    assert_ok!("following for a reader that went", result);
    assert_eq!(notes, []);
    drop(session);
}

/// A runtime folder with no control folder yet, the control folder's
/// path, and a watch for sessions to start in it.
#[track_caller]
fn watched() -> (tempfile::TempDir, std::path::PathBuf, SessionWatch) {
    let runtime = short_temp_dir();
    let dir = runtime.path().join("wmonad");
    let watch = assert_ok!("the watch", SessionWatch::new(&dir));
    (runtime, dir, watch)
}

/// What a follower on a thread of its own did, in order, as it told the
/// test.
enum Step {
    /// A note it gave.
    Noted(Note),
    /// Output it wrote, as text.
    Shown(String),
}

/// A follower's output: kept for the test, and told as a step.
struct Reporting {
    kept: Vec<u8>,
    tell: mpsc::Sender<Step>,
}

impl Write for Reporting {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.kept.extend_from_slice(buf);
        self.tell
            .send(Step::Shown(String::from_utf8_lossy(buf).into_owned()))
            .unwrap_or_default();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How a follower on a thread of its own ended.
struct Followed {
    /// What it showed.
    out: String,
    /// How it ended.
    result: Result<(), LogError>,
    /// Its notes, in order.
    notes: Vec<Note>,
}

/// Follow sessions on a thread of its own, as `watch` sees them start,
/// until `more` says no. After [`wmonad_test_support::turns::GIVE_UP`] it
/// fails the test with every note and piece of output so far. Given
/// `search`, a runtime folder and a terminal's display, it first looks for
/// the running session as `wmonad log` does. Else it starts with none
/// found. `heard` sees each note as it comes. `beside` adds what the test's
/// other threads did to a failure's message.
#[track_caller]
#[expect(
    clippy::too_many_arguments,
    reason = "a follower test names its session, its watch, its clock and its window"
)]
fn followed_on_a_thread(
    what: &str,
    search: Option<(std::path::PathBuf, &'static str)>,
    mut watch: SessionWatch,
    mut heard: impl FnMut(&Note) + Send + 'static,
    mut more: impl FnMut() -> bool + Send + 'static,
    clock: FakeClock,
    since: Option<SignedDuration>,
    beside: impl FnOnce() -> String,
) -> Followed {
    let (tell, steps) = mpsc::channel();
    let (kept, result) = finished(
        what,
        move || {
            let first = search.and_then(|(runtime, display)| {
                match assert_ok!(
                    "the search for a session",
                    find_session(&env(&runtime, Some(display)))
                ) {
                    Found::One(stream) => Some(stream),
                    Found::None => None,
                    Found::Several(displays) => panic!("one session or none, not {displays:?}"),
                }
            });
            let query = Query {
                follow: true,
                since,
                ..Query::default()
            };
            let mut out = Reporting {
                kept: Vec::new(),
                tell: tell.clone(),
            };
            let result = follow_sessions(
                first,
                &mut watch,
                &query,
                &PLAIN,
                &mut out,
                &mut |note| {
                    heard(&note);
                    tell.send(Step::Noted(note)).unwrap_or_default();
                },
                &clock,
                &mut more,
            );
            (out.kept, result)
        },
        || {
            let told: Vec<String> = steps
                .try_iter()
                .map(|step| match step {
                    Step::Noted(note) => format!("noted {note:?}"),
                    Step::Shown(text) => format!("showed {text:?}"),
                })
                .collect();
            let follower = if told.is_empty() {
                "the follower told nothing".to_owned()
            } else {
                format!("the follower {}", told.join(", then "))
            };
            let others = beside();
            if others.is_empty() {
                follower
            } else {
                format!("{follower}; {others}")
            }
        },
    );
    let notes = steps
        .try_iter()
        .filter_map(|step| match step {
            Step::Noted(note) => Some(note),
            Step::Shown(_) => None,
        })
        .collect();
    Followed {
        out: String::from_utf8_lossy(&kept).into_owned(),
        result,
        notes,
    }
}

/// Whether the second fake session listens yet, for a failure's message.
fn listens(listening: &AtomicBool) -> String {
    if listening.load(Ordering::SeqCst) {
        "the second session listens".to_owned()
    } else {
        "the second session has not started".to_owned()
    }
}

/// Start a successor session on a thread of its own: it waits for
/// `first`'s request, then starts a session on `dir` with `script`
/// and tells `listening` it is up. The thread yields its request.
#[track_caller]
fn successor(
    dir: std::path::PathBuf,
    first: FakeSession,
    script: Vec<u8>,
    listening: Arc<AtomicBool>,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        assert_eq!(first.request(), "{\"request\":\"log\",\"follow\":true}\n");
        let next = FakeSession::start(&dir, "wayland-1", script);
        listening.store(true, Ordering::SeqCst);
        next.request()
    })
}

/// Join a [`successor`] thread and check its request.
#[track_caller]
fn join_second(second: std::thread::JoinHandle<String>, listening: &Arc<AtomicBool>) {
    let request = finished(
        "the second session's wait for its request",
        move || second.join().expect("the sessions' thread ran"),
        || listens(listening),
    );
    assert_eq!(request, "{\"request\":\"log\",\"follow\":true}\n");
}

#[test]
fn waits_following_goes_on_to_the_next_session() {
    let (runtime, dir, watch) = watched();
    let first = FakeSession::start(
        &dir,
        "wayland-1",
        [line("a"), CAUGHT_UP.to_owned(), line("b")].concat().into(),
    );
    let listening = Arc::new(AtomicBool::new(false));
    let second = successor(
        dir.clone(),
        first,
        [line("c"), CAUGHT_UP.to_owned(), line("d")].concat().into(),
        Arc::clone(&listening),
    );
    let mut sessions = 0;
    let Followed { out, result, notes } = followed_on_a_thread(
        "the follower of two sessions",
        Some((runtime.path().to_owned(), "wayland-1")),
        watch,
        |_| {},
        move || {
            sessions += 1;
            sessions < 2
        },
        FakeClock::at(wall0()),
        None,
        || listens(&listening),
    );
    assert_ok!("the followed sessions", result);
    join_second(second, &listening);
    assert_eq!(
        out,
        [shown("a"), shown("b"), shown("c"), shown("d")].concat()
    );
    assert_eq!(
        notes,
        [Note::Notice(
            "the session ended; waiting for the next one".to_owned()
        )]
    );
}

/// A record line at `minutes` after `wall0`.
fn line_at(message: &str, minutes: u64) -> String {
    json_text(
        &bare(Level::Info, message),
        Some(
            wall0()
                .checked_add(Duration::from_secs(minutes * 60))
                .unwrap(),
        ),
    )
}

/// The text `wmonad log` shows for `line_at(message, minutes)`.
fn shown_at(message: &str, minutes: u64) -> String {
    plain_text(
        &bare(Level::Info, message),
        wall0()
            .checked_add(Duration::from_secs(minutes * 60))
            .unwrap(),
    )
}

#[test]
fn waits_following_reads_the_clock_once_per_session() {
    let (runtime, dir, watch) = watched();
    let first = FakeSession::start(
        &dir,
        "wayland-1",
        [line_at("a", 0), CAUGHT_UP.to_owned()].concat().into(),
    );
    let listening = Arc::new(AtomicBool::new(false));
    let second = successor(
        dir.clone(),
        first,
        [line_at("b", 60), CAUGHT_UP.to_owned()].concat().into(),
        Arc::clone(&listening),
    );
    // The clock starts 30 minutes after wall0, so the hour window
    // keeps the first session's record at wall0. After it ends it
    // moves two hours on, so the second session's record at wall0
    // plus an hour falls out of the window: each session is read
    // with the clock as it stands when that session is read.
    let clock = FakeClock::at(wall0().checked_add(Duration::from_mins(30)).unwrap());
    let advancing = clock.clone();
    let mut sessions = 0;
    let Followed { out, result, notes } = followed_on_a_thread(
        "the follower of two sessions with a moving clock",
        Some((runtime.path().to_owned(), "wayland-1")),
        watch,
        |_| {},
        move || {
            sessions += 1;
            if sessions == 1 {
                advancing.advance(Duration::from_hours(2));
            }
            sessions < 2
        },
        clock,
        Some(SignedDuration::from_secs(3600)),
        || listens(&listening),
    );
    assert_ok!("the followed sessions", result);
    join_second(second, &listening);
    assert_eq!(out, shown_at("a", 0));
    assert_eq!(
        notes,
        [Note::Notice(
            "the session ended; waiting for the next one".to_owned()
        )]
    );
}

#[test]
fn waits_following_with_no_session_waits_for_the_first_to_start() {
    let (runtime, dir, watch) = watched();
    let (waiting, heard) = mpsc::channel();
    // The session starts once the follower says it waits, with a name that
    // is not the terminal's display, as a nested session's seen from the
    // session around it.
    let session = std::thread::spawn(move || {
        assert_ok!("the follower's wait", heard.recv());
        FakeSession::start(
            &dir,
            "wayland-9",
            [line("a"), CAUGHT_UP.to_owned()].concat().into(),
        )
        .request()
    });
    let Followed { out, result, notes } = followed_on_a_thread(
        "the follower's wait for the first session",
        Some((runtime.path().to_owned(), "wayland-1")),
        watch,
        move |note| {
            if matches!(note, Note::Notice(text) if text.contains("waiting for one")) {
                waiting.send(()).unwrap_or_default();
            }
        },
        || false,
        FakeClock::at(wall0()),
        None,
        String::new,
    );
    assert_ok!("the followed session", result);
    assert_some!("the session's request", session.join().ok());
    assert_eq!(out, shown("a"));
    assert_eq!(
        notes,
        [Note::Notice(
            "no session is running; waiting for one to start".to_owned()
        )]
    );
}

#[test]
fn waits_following_finds_a_session_that_started_before_its_watch() {
    let runtime = short_temp_dir();
    let dir = runtime.path().join("wmonad");
    // The session starts after the search for one found none, and before
    // the follower's watch: it makes no event the watch could see.
    let session = FakeSession::start(
        &dir,
        "wayland-1",
        [line("a"), CAUGHT_UP.to_owned()].concat().into(),
    );
    let watch = assert_ok!("the watch", SessionWatch::new(&dir));
    let Followed { out, result, notes } = followed_on_a_thread(
        "the follower's wait for the session",
        None,
        watch,
        |_| {},
        || false,
        FakeClock::at(wall0()),
        None,
        String::new,
    );
    assert_ok!("the followed session", result);
    assert_eq!(out, shown("a"));
    assert_eq!(
        notes,
        [Note::Notice(
            "no session is running; waiting for one to start".to_owned()
        )]
    );
    assert_eq!(session.request(), "{\"request\":\"log\",\"follow\":true}\n");
}
