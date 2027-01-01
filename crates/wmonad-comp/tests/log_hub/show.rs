//! What `wmonad log` shows of a session file: every record by default,
//! cut by `--since` and `--last`, as text or JSON, with the lines that are
//! not records counted.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use test_assert::{assert_contains, assert_matches, assert_ok, assert_one};
use wmonad_comp::log::{
    Change, Draft, Hub, LatestError, Level, LogEnv, LogRecord, Process, Query, Shown, SinceError,
    Target, parse_since, show, show_latest,
};

use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::{
    PLAIN, bare, json_text, plain_text, session_log_file, write_session_log,
};

use crate::wall0;

/// `wall0` and `minutes` later.
#[track_caller]
fn at(minutes: u64) -> Timestamp {
    wall0()
        .checked_add(Duration::from_secs(minutes * 60))
        .unwrap()
}

/// A session file with records `a`, `b` and `c` at 0, 1 and 10
/// minutes, a half-written line after `b`, and a line that is not UTF-8
/// at its end.
fn file() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(json_text(&bare(Level::Info, "a"), Some(at(0))).into_bytes());
    out.extend(json_text(&bare(Level::Info, "b"), Some(at(1))).into_bytes());
    out.extend(b"{\"seq\":3,\"mono\n");
    out.extend(json_text(&bare(Level::Warn, "c"), Some(at(10))).into_bytes());
    out.extend(b"\xff\xfe\n");
    out
}

/// What `show` writes for `query` at 12 minutes, and what it left out.
#[track_caller]
fn run(query: &Query) -> (String, Shown) {
    let mut out = Vec::new();
    let shown = assert_ok!(
        "the records shown",
        show(file().as_slice(), query, at(12), &PLAIN, &mut out)
    );
    (String::from_utf8(out).unwrap(), shown)
}

/// The text line of a record `message` at `minutes`.
fn text(level: Level, message: &str, minutes: u64) -> String {
    plain_text(&bare(level, message), at(minutes))
}

/// The text lines of `b` and `c`, the newest two records.
fn b_and_c() -> String {
    [text(Level::Info, "b", 1), text(Level::Warn, "c", 10)].concat()
}

#[test]
fn every_record_shows_as_text_and_the_rest_is_counted() {
    let (out, shown) = run(&Query::default());
    let want = [
        text(Level::Info, "a", 0),
        text(Level::Info, "b", 1),
        text(Level::Warn, "c", 10),
    ]
    .concat();
    assert_eq!(out, want);
    assert_eq!(
        shown,
        Shown {
            unreadable: 2,
            first_unreadable: Some(3),
        }
    );
}

#[test]
fn a_filter_shows_only_what_it_lets_through() {
    let filter: Change = "warn".parse().unwrap();
    let (out, _) = run(&Query {
        filter: Some(filter.interest()),
        ..Query::default()
    });
    assert_eq!(out, text(Level::Warn, "c", 10));
}

#[test]
fn json_shows_the_lines_as_written() {
    let (out, _) = run(&Query {
        json: true,
        ..Query::default()
    });
    let want = [
        json_text(&bare(Level::Info, "a"), Some(at(0))),
        json_text(&bare(Level::Info, "b"), Some(at(1))),
        json_text(&bare(Level::Warn, "c"), Some(at(10))),
    ]
    .concat();
    assert_eq!(out, want);
}

#[test]
fn last_keeps_the_newest() {
    let (out, _) = run(&Query {
        last: Some(2),
        ..Query::default()
    });
    assert_eq!(out, b_and_c());
    let (none, _) = run(&Query {
        last: Some(0),
        ..Query::default()
    });
    assert_eq!(none, "");
}

#[test]
fn since_keeps_what_was_written_within_it() {
    let (out, _) = run(&Query {
        since: Some(SignedDuration::from_mins(11)),
        ..Query::default()
    });
    assert_eq!(out, b_and_c());
    let (edge, _) = run(&Query {
        since: Some(SignedDuration::from_mins(2)),
        ..Query::default()
    });
    assert_eq!(edge, text(Level::Warn, "c", 10));
}

#[test]
fn last_counts_after_since() {
    // Wall times out of order, as a clock change leaves them: `--since`
    // keeps only `b`, and `--last 1` of what it kept is `b`, not `c`.
    let file = [
        json_text(&bare(Level::Info, "a"), Some(at(0))),
        json_text(&bare(Level::Info, "b"), Some(at(10))),
        json_text(&bare(Level::Info, "c"), Some(at(1))),
    ]
    .concat();
    let query = Query {
        since: Some(SignedDuration::from_mins(5)),
        last: Some(1),
        ..Query::default()
    };
    let mut out = Vec::new();
    assert_ok!(
        "the records shown",
        show(file.as_bytes(), &query, at(12), &PLAIN, &mut out)
    );
    assert_eq!(String::from_utf8(out).unwrap(), text(Level::Info, "b", 10));
}

#[test]
fn a_record_with_no_wall_time_is_outside_every_window() {
    let line = json_text(&bare(Level::Info, "golden"), None);
    let mut out = Vec::new();
    let query = Query {
        since: Some(SignedDuration::from_hours(24)),
        ..Query::default()
    };
    assert_ok!(
        "a file of one record with no wall time, shown",
        show(line.as_bytes(), &query, at(12), &PLAIN, &mut out)
    );
    assert_eq!(out, b"");
}

#[test]
fn since_reads_spans_with_units() {
    for (text, want) in [
        ("5m", SignedDuration::from_mins(5)),
        ("1h30m", SignedDuration::from_mins(90)),
        ("90s", SignedDuration::from_secs(90)),
        ("2 hours", SignedDuration::from_hours(2)),
        ("2d", SignedDuration::from_hours(48)),
        ("1w", SignedDuration::from_hours(168)),
    ] {
        let since = assert_ok!("a --since value", parse_since(text));
        assert_eq!(since, want, "{text}");
    }
}

#[test]
fn since_refuses_a_bare_number_a_month_and_a_negative_span() {
    for text in ["5", "1 month", "soon", ""] {
        assert_matches!(
            "a --since value that is no span",
            parse_since(text),
            Err(SinceError::Unparsed { .. })
        );
    }
    assert_matches!(
        "a negative --since value",
        parse_since("-5m"),
        Err(SinceError::Negative(_))
    );
}

/// A log environment whose state folder is `state`, with no color.
fn env(state: &Path) -> LogEnv {
    LogEnv {
        xdg_state_home: Some(OsString::from(state)),
        ..LogEnv::default()
    }
}

/// Show the latest log at a fixed clock, `wall0()` plus 12 minutes, as
/// `run` uses for `show`.
#[track_caller]
fn latest(
    query: &Query,
    env: &LogEnv,
    terminal: bool,
    out: &mut impl Write,
) -> Result<Vec<String>, LatestError> {
    show_latest(query, env, terminal, out, &FakeClock::at(at(12)))
}

#[test]
fn the_latest_log_shows_with_a_note_on_its_unreadable_lines() {
    let state = tempfile::tempdir().unwrap();
    write_session_log(state.path(), &file());
    let mut out = Vec::new();
    let notes = assert_ok!(
        "the latest log shown",
        latest(&Query::default(), &env(state.path()), false, &mut out)
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        [
            text(Level::Info, "a", 0),
            text(Level::Info, "b", 1),
            text(Level::Warn, "c", 10)
        ]
        .concat()
    );
    let note = assert_one!("the notes", notes);
    assert_contains!("the note", "2 lines of ", &note);
    assert_contains!(
        "the note",
        "wmonad/logs/latest.jsonl are not log records and were left out; the first is line 3",
        &note
    );
}

#[test]
fn one_unreadable_line_is_named_alone() {
    let state = tempfile::tempdir().unwrap();
    let mut contents = json_text(&bare(Level::Info, "a"), Some(at(0))).into_bytes();
    contents.extend(b"{\"seq\"\n");
    write_session_log(state.path(), &contents);
    let notes = assert_ok!(
        "the latest log shown",
        latest(
            &Query::default(),
            &env(state.path()),
            false,
            &mut Vec::new()
        )
    );
    let note = assert_one!("the notes", notes);
    assert_contains!("the note", "line 2 of ", &note);
    assert_contains!("the note", " is not a log record and was left out", &note);
}

#[test]
fn a_terminal_gets_color_unless_no_color_is_set() {
    let state = tempfile::tempdir().unwrap();
    write_session_log(
        state.path(),
        json_text(&bare(Level::Info, "a"), Some(at(0))).as_bytes(),
    );
    let mut colored = Vec::new();
    assert_ok!(
        "the log shown to a terminal",
        latest(&Query::default(), &env(state.path()), true, &mut colored)
    );
    assert!(colored.contains(&0x1b), "no escape in {colored:?}");
    let plain_env = LogEnv {
        no_color: Some(OsString::from("1")),
        ..env(state.path())
    };
    let mut plain = Vec::new();
    assert_ok!(
        "the log shown to a terminal with NO_COLOR",
        latest(&Query::default(), &plain_env, true, &mut plain)
    );
    assert!(!plain.contains(&0x1b), "an escape in {plain:?}");
}

#[test]
fn a_utc_fallback_is_noted() {
    let state = tempfile::tempdir().unwrap();
    write_session_log(state.path(), b"");
    let utc = LogEnv {
        zone_note: Some("stderr shows UTC: no zone".to_owned()),
        ..env(state.path())
    };
    let notes = assert_ok!(
        "an empty log shown in UTC",
        latest(&Query::default(), &utc, false, &mut Vec::new())
    );
    assert_eq!(
        notes,
        ["stderr shows UTC: no zone; wmonad log shows UTC too"]
    );
}

#[test]
fn a_missing_log_names_where_it_looked() {
    let state = tempfile::tempdir().unwrap();
    let err = assert_matches!(
        "the latest log of a state folder with none",
        latest(&Query::default(), &env(state.path()), false, &mut Vec::new()),
        Err(err @ LatestError::Missing(_)) => err
    );
    assert_contains!(
        "the error",
        "wmonad/logs/latest.jsonl yet",
        &err.to_string()
    );
    assert_contains!("the error", "wmonad --nested", &err.to_string());
}

#[test]
fn a_log_that_cannot_be_read_names_its_path() {
    let state = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(session_log_file(state.path())).unwrap();
    let err = assert_matches!(
        "the latest log when it is a folder",
        latest(&Query::default(), &env(state.path()), false, &mut Vec::new()),
        Err(err @ LatestError::Read { .. }) => err
    );
    assert_contains!("the error", "cannot read ", &err.to_string());
    assert_contains!("the error", "wmonad/logs/latest.jsonl", &err.to_string());
}

#[test]
fn no_state_folder_is_refused() {
    assert_matches!(
        "the latest log with no state folder",
        latest(
            &Query::default(),
            &LogEnv::default(),
            false,
            &mut Vec::new()
        ),
        Err(LatestError::NoFolder)
    );
}

/// A writer that fails every write with `kind`.
struct Failing(io::ErrorKind);

impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(self.0.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_closed_pipe_ends_the_output_quietly_and_another_write_error_fails() {
    let state = tempfile::tempdir().unwrap();
    write_session_log(state.path(), &file());
    let notes = assert_ok!(
        "the latest log shown to a closed pipe",
        latest(
            &Query::default(),
            &env(state.path()),
            false,
            &mut Failing(io::ErrorKind::BrokenPipe)
        )
    );
    assert_eq!(notes, Vec::<String>::new());
    assert_matches!(
        "the latest log shown to a full disk",
        latest(
            &Query::default(),
            &env(state.path()),
            false,
            &mut Failing(io::ErrorKind::StorageFull)
        ),
        Err(LatestError::Write(_))
    );
}

#[test]
fn a_span_back_in_time_is_refused_with_how_to_write_it() {
    let err = assert_matches!(
        "a --since value with ago",
        parse_since("5m ago"),
        Err(err @ SinceError::Negative(_)) => err
    );
    assert_contains!("the error", "without \"ago\" or a minus", &err.to_string());
}

/// A WM record `message` of the cycle `event` about `windows`.
#[track_caller]
pub(crate) fn about(
    message: &str,
    event: Option<u64>,
    windows: &[u64],
) -> std::sync::Arc<LogRecord> {
    let hub = Hub::new(FakeClock::at(wall0()));
    let mut draft = Draft::new(
        Level::Info,
        Target::new("wm.layout").unwrap(),
        message.to_owned(),
    );
    draft.event = event;
    draft.windows = windows.to_vec();
    hub.record(Process::Wm, draft);
    assert_one!("the ring after one record", hub.ring())
}

/// The messages `show` gives for `query` of five records: one with no
/// cycle, one of cycle 1 about window 7, one of cycle 2 about window 8,
/// one with no cycle, and one of cycle 2 about windows 7 and 8.
#[track_caller]
fn ids_shown(query: Query) -> Vec<String> {
    let file: String = [
        about("between", None, &[]),
        about("one", Some(1), &[7]),
        about("two", Some(2), &[8]),
        about("between cycles", None, &[]),
        about("two again", Some(2), &[7, 8]),
    ]
    .iter()
    .map(|record| json_text(record, Some(at(0))))
    .collect();
    let mut out = Vec::new();
    let query = Query {
        json: true,
        ..query
    };
    assert_ok!(
        "the records shown",
        show(file.as_bytes(), &query, at(12), &PLAIN, &mut out)
    );
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            value["msg"].as_str().unwrap().to_owned()
        })
        .collect()
}

#[test]
fn event_shows_the_records_of_one_cycle() {
    assert_eq!(
        ids_shown(Query {
            event: Some(2),
            ..Query::default()
        }),
        ["two", "two again"]
    );
}

#[test]
fn since_event_shows_every_record_from_that_cycle_on() {
    // A record outside any cycle shows once the start is past, as with
    // `--since`, and none before the start does.
    assert_eq!(
        ids_shown(Query {
            since_event: Some(1),
            ..Query::default()
        }),
        ["one", "two", "between cycles", "two again"]
    );
    assert_eq!(
        ids_shown(Query {
            since_event: Some(2),
            ..Query::default()
        }),
        ["two", "between cycles", "two again"]
    );
    // A cycle no record has yet shows nothing.
    assert_eq!(
        ids_shown(Query {
            since_event: Some(3),
            ..Query::default()
        }),
        Vec::<String>::new()
    );
}

#[test]
fn since_event_starts_at_its_cycle_whatever_the_other_filters_drop() {
    // The window filter drops cycle 2's first record, yet the start is
    // there, so the later record about window 7 still shows.
    assert_eq!(
        ids_shown(Query {
            since_event: Some(2),
            window: Some(7),
            ..Query::default()
        }),
        ["two again"]
    );
}

#[test]
fn window_shows_the_records_about_it() {
    assert_eq!(
        ids_shown(Query {
            window: Some(7),
            ..Query::default()
        }),
        ["one", "two again"]
    );
}

#[test]
fn the_id_filters_and_together() {
    assert_eq!(
        ids_shown(Query {
            event: Some(2),
            window: Some(7),
            ..Query::default()
        }),
        ["two again"]
    );
}
