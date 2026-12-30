//! What `wmonad log` shows of a running session: its ring over the
//! control socket, then, with `--follow`, each new record, one session
//! after another.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};

use test_assert::{assert_matches, assert_ok, assert_some};
use wmonad_comp::log::{
    Change, Ended, Found, Level, LogEnv, LogError, Note, Query, SessionWatch, find_session,
    follow_sessions, show_live, show_log,
};
use wmonad_test_support::control::FakeSession;
use wmonad_test_support::fs::make_dir;
use wmonad_test_support::log::{PLAIN, bare, json_text, plain_text, write_session_log};
use wmonad_test_support::turns::{GIVE_UP, finished};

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
    let stream = assert_ok!("the connection", UnixStream::connect(session.path()));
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
        UnixListener::bind(dir.join(format!("{display}.sock")))
    )
}

#[test]
fn the_session_is_the_displays_else_the_only_one_that_listens() {
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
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
            show_log(&query, &env, false, &mut out, &mut |note| notes.push(note))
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
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
    let dir = runtime.path().join("wmonad");
    let watch = assert_ok!("the watch", SessionWatch::new(&dir));
    (runtime, dir, watch)
}

/// Follow sessions from a terminal of `display` whose runtime folder is
/// `runtime`, as `watch` sees them start, until `more` says no. Returns
/// what it showed and how it ended.
fn follow(
    runtime: &Path,
    display: &str,
    watch: &mut SessionWatch,
    note: &mut impl FnMut(Note),
    more: &mut impl FnMut() -> bool,
) -> (String, Result<(), LogError>) {
    let mut out = Vec::new();
    let query = Query {
        follow: true,
        ..Query::default()
    };
    let first = match assert_ok!(
        "the search for a session",
        find_session(&env(runtime, Some(display)))
    ) {
        Found::One(stream) => Some(stream),
        Found::None => None,
        Found::Several(displays) => panic!("one session or none, not {displays:?}"),
    };
    let result = follow_sessions(first, watch, &query, &PLAIN, &mut out, note, more);
    (String::from_utf8_lossy(&out).into_owned(), result)
}

#[test]
fn waits_following_goes_on_to_the_next_session() {
    let (runtime, dir, mut watch) = watched();
    let first = FakeSession::start(
        &dir,
        "wayland-1",
        [line("a"), CAUGHT_UP.to_owned(), line("b")].concat().into(),
    );
    // Each side reports to the test as it goes, so a wait that never ends
    // fails at its deadline with how far each got.
    let (tell_second, second) = mpsc::channel();
    std::thread::spawn(move || {
        assert_eq!(first.request(), "{\"request\":\"log\",\"follow\":true}\n");
        let next = FakeSession::start(
            &dir,
            "wayland-1",
            [line("c"), CAUGHT_UP.to_owned(), line("d")].concat().into(),
        );
        tell_second.send(None).unwrap_or_default();
        tell_second.send(Some(next.request())).unwrap_or_default();
    });
    let (tell_note, noted) = mpsc::channel();
    let (tell_end, followed) = mpsc::channel();
    // The test keeps the runtime folder, so a follower that ends early
    // leaves it to the second session.
    let path = runtime.path().to_owned();
    std::thread::spawn(move || {
        let mut sessions = 0;
        let ended = follow(
            &path,
            "wayland-1",
            &mut watch,
            &mut |note| tell_note.send(note).unwrap_or_default(),
            &mut || {
                sessions += 1;
                sessions < 2
            },
        );
        tell_end.send(ended).unwrap_or_default();
    });
    // What the second session reported so far: None once it listens,
    // then its request.
    let mut second_saw: Vec<Option<String>> = Vec::new();
    let so_far = |what: &str, why: RecvTimeoutError, reported: &mut Vec<Option<String>>| -> ! {
        reported.extend(second.try_iter());
        let heard: Vec<Note> = noted.try_iter().collect();
        let when = match why {
            RecvTimeoutError::Timeout => format!("within {GIVE_UP:?}"),
            RecvTimeoutError::Disconnected => "before its thread ended (it panicked)".to_owned(),
        };
        panic!(
            "{what} {when}; the follower's notes: {heard:?}; the second session (None once it listens, then its request): {reported:?}"
        )
    };
    let (out, result) = followed
        .recv_timeout(GIVE_UP)
        .unwrap_or_else(|why| so_far("the follower did not end", why, &mut second_saw));
    assert_ok!("the followed sessions", result);
    let request = loop {
        match second.recv_timeout(GIVE_UP) {
            Ok(Some(request)) => break request,
            Ok(None) => second_saw.push(None),
            Err(why) => so_far("the second session had no request", why, &mut second_saw),
        }
    };
    assert_eq!(request, "{\"request\":\"log\",\"follow\":true}\n");
    assert_eq!(
        out,
        [shown("a"), shown("b"), shown("c"), shown("d")].concat()
    );
    assert_eq!(
        noted.try_iter().collect::<Vec<_>>(),
        [Note::Notice(
            "the session ended; waiting for the next one".to_owned()
        )]
    );
}

#[test]
fn waits_following_with_no_session_waits_for_the_first_to_start() {
    let (runtime, dir, mut watch) = watched();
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
    let path = runtime.path().to_owned();
    let (tell_note, noted) = mpsc::channel();
    let (out, result) = finished(
        "the follower's wait for the first session",
        move || {
            follow(
                &path,
                "wayland-1",
                &mut watch,
                &mut |note| {
                    if matches!(&note, Note::Notice(text) if text.contains("waiting for one")) {
                        waiting.send(()).unwrap_or_default();
                    }
                    tell_note.send(note).unwrap_or_default();
                },
                &mut || false,
            )
        },
        || {
            format!(
                "the follower's notes: {:?}",
                noted.try_iter().collect::<Vec<_>>()
            )
        },
    );
    assert_ok!("the followed session", result);
    assert_some!("the session's request", session.join().ok());
    assert_eq!(out, shown("a"));
    assert_eq!(
        noted.try_iter().collect::<Vec<_>>(),
        [Note::Notice(
            "no session is running; waiting for one to start".to_owned()
        )]
    );
}

#[test]
fn waits_following_finds_a_session_that_started_before_its_watch() {
    let runtime = assert_ok!("the runtime folder", tempfile::tempdir());
    let dir = runtime.path().join("wmonad");
    // The session starts after the search for one found none, and before
    // the follower's watch: it makes no event the watch could see.
    let session = FakeSession::start(
        &dir,
        "wayland-1",
        [line("a"), CAUGHT_UP.to_owned()].concat().into(),
    );
    let mut watch = assert_ok!("the watch", SessionWatch::new(&dir));
    let (tell_note, noted) = mpsc::channel();
    let (out, result) = finished(
        "the follower's wait for the session",
        move || {
            let mut out = Vec::new();
            let query = Query {
                follow: true,
                ..Query::default()
            };
            let result = follow_sessions(
                None,
                &mut watch,
                &query,
                &PLAIN,
                &mut out,
                &mut |note| tell_note.send(note).unwrap_or_default(),
                &mut || false,
            );
            (String::from_utf8_lossy(&out).into_owned(), result)
        },
        || {
            format!(
                "the follower's notes: {:?}",
                noted.try_iter().collect::<Vec<_>>()
            )
        },
    );
    assert_ok!("the followed session", result);
    assert_eq!(out, shown("a"));
    assert_eq!(
        noted.try_iter().collect::<Vec<_>>(),
        [Note::Notice(
            "no session is running; waiting for one to start".to_owned()
        )]
    );
    assert_eq!(session.request(), "{\"request\":\"log\",\"follow\":true}\n");
}
