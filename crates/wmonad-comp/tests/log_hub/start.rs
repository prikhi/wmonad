//! Picking the sinks for a run, and color.

use std::ffi::{OsStr, OsString};
use std::fs;

use jiff::tz::TimeZone;
use test_assert::{assert_len, assert_one, assert_some, assert_starts_with, assert_that};
use wmonad_comp::log::{LogEnv, LogTo, session_sinks, use_color, zone_or_utc};

#[test]
fn color_only_on_a_terminal_without_no_color() {
    let cases: [(bool, Option<&OsStr>, bool); 6] = [
        (true, None, true),
        (true, Some(OsStr::new("")), true),
        (true, Some(OsStr::new("1")), false),
        (true, Some(OsStr::new("0")), false),
        (false, None, false),
        (false, Some(OsStr::new("1")), false),
    ];
    for (terminal, no_color, want) in cases {
        assert_eq!(
            use_color(terminal, no_color),
            want,
            "{terminal} {no_color:?}"
        );
    }
}

fn env_with_state(state: &std::path::Path) -> LogEnv {
    LogEnv {
        xdg_state_home: Some(state.as_os_str().to_owned()),
        home: Some(OsString::from("/nonexistent")),
        ..LogEnv::default()
    }
}

fn sink_names(to: LogTo, env: &LogEnv) -> (Vec<String>, Vec<String>) {
    let sinks = session_sinks(to, env);
    let names = sinks.sinks.iter().map(|s| s.name().to_owned()).collect();
    (names, sinks.notes)
}

#[test]
fn a_headless_run_logs_to_stderr_and_leaves_the_state_dir_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (names, notes) = sink_names(LogTo::Stderr, &env_with_state(tmp.path()));
    assert_eq!(names, ["stderr"]);
    assert_eq!(notes, Vec::<String>::new());
    let entries: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
    assert_len!("the entries of the state folder", 0, &entries);
}

#[test]
fn a_nested_run_logs_to_stderr_and_the_session_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (names, notes) = sink_names(LogTo::StderrAndFile, &env_with_state(tmp.path()));
    assert_eq!(names, ["stderr", "file"]);
    assert_eq!(notes, Vec::<String>::new());
    assert_that!(
        "the session file's path",
        "a path that exists",
        &tmp.path().join("wmonad/logs/wmonad-1.jsonl"),
        |path| path.exists()
    );
}

#[test]
fn an_unusable_log_dir_leaves_stderr_only_and_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("not-a-dir");
    fs::write(&file, "").unwrap();
    let (names, notes) = sink_names(LogTo::StderrAndFile, &env_with_state(&file));
    assert_eq!(names, ["stderr"]);
    let note = assert_one!("the notes of an unusable log folder", &notes);
    assert_starts_with!("the note of an unusable log folder", "no log file: ", note);
}

#[test]
fn no_usable_state_path_leaves_stderr_only_and_says_why() {
    let env = LogEnv {
        xdg_state_home: Some(OsString::from("relative")),
        ..LogEnv::default()
    };
    let (names, notes) = sink_names(LogTo::StderrAndFile, &env);
    assert_eq!(names, ["stderr"]);
    assert_len!("the notes without a usable state path", 1, &notes);
}

#[test]
fn a_missing_time_zone_falls_back_to_utc_and_says_so() {
    let (zone, note) = zone_or_utc(TimeZone::get("Nowhere/Never"));
    assert_eq!(zone, TimeZone::UTC);
    let note = assert_some!("the note of a missing time zone", note);
    assert_starts_with!(
        "the note of a missing time zone",
        "stderr shows UTC: ",
        &note
    );
}

#[test]
fn a_found_time_zone_is_used_without_a_note() {
    let fixed = TimeZone::fixed(jiff::tz::Offset::from_hours(2).unwrap());
    let (zone, note) = zone_or_utc(Ok(fixed.clone()));
    assert_eq!(zone, fixed);
    assert_eq!(note, None);
}

#[test]
fn a_zone_note_is_passed_on() {
    let env = LogEnv {
        zone_note: Some("stderr shows UTC: no zone".to_owned()),
        ..LogEnv::default()
    };
    let (names, notes) = sink_names(LogTo::Stderr, &env);
    assert_eq!(names, ["stderr"]);
    assert_eq!(notes, ["stderr shows UTC: no zone"]);
}
