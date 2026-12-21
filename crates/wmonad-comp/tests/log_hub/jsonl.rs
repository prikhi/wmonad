//! The session file sink.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use wmonad_comp::log::{
    Hub, JsonlCaps, JsonlSink, KEEP_FILES, LATEST, Process, ROTATE_BYTES, Sink, log_dir,
};

use crate::{FakeClock, draft, wall0};

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Write one record with `message` through `sink`.
fn write(sink: &mut JsonlSink, message: &str) -> std::io::Result<()> {
    let hub = Hub::new(FakeClock::at(wall0()));
    hub.record(Process::Comp, draft(message));
    sink.write(&hub.ring()[0], wall0())
}

#[test]
fn the_defaults_are_twenty_mebibytes_and_five_files() {
    assert_eq!(ROTATE_BYTES, 20 * 1024 * 1024);
    assert_eq!(KEEP_FILES, 5);
    assert_eq!(
        JsonlCaps::default(),
        JsonlCaps {
            rotate_bytes: ROTATE_BYTES,
            keep: KEEP_FILES
        }
    );
}

#[test]
fn the_log_dir_follows_xdg_then_home() {
    let some = |s: &'static str| Some(OsStr::new(s));
    let cases: [(Option<&OsStr>, Option<&OsStr>, Option<&str>); 6] = [
        (some("/state"), some("/home/u"), Some("/state/wmonad/logs")),
        (
            None,
            some("/home/u"),
            Some("/home/u/.local/state/wmonad/logs"),
        ),
        (
            some("rel"),
            some("/home/u"),
            Some("/home/u/.local/state/wmonad/logs"),
        ),
        (
            some(""),
            some("/home/u"),
            Some("/home/u/.local/state/wmonad/logs"),
        ),
        (None, some("rel"), None),
        (None, None, None),
    ];
    for (xdg, home, want) in cases {
        assert_eq!(
            log_dir(xdg, home),
            want.map(PathBuf::from),
            "{xdg:?} {home:?}"
        );
    }
}

#[test]
fn opening_makes_a_private_dir_a_private_file_and_the_latest_link() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("state/wmonad/logs");
    let mut sink = JsonlSink::open(&dir, JsonlCaps::default()).unwrap();
    write(&mut sink, "hello").unwrap();
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(sink.path(), dir.join("wmonad-1.jsonl"));
    assert_eq!(mode(&sink.path()), 0o600);
    assert_eq!(
        fs::read_link(dir.join(LATEST)).unwrap(),
        PathBuf::from("wmonad-1.jsonl")
    );
    let text = fs::read_to_string(dir.join(LATEST)).unwrap();
    let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
    assert_eq!(value["msg"], "hello");
    assert_eq!(value["wall"], "2026-12-21T08:00:00Z");
}

#[test]
fn an_open_log_dir_is_made_private() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    JsonlSink::open(&dir, JsonlCaps::default()).unwrap();
    assert_eq!(mode(&dir), 0o700);
}

#[test]
fn each_run_gets_the_next_number() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("wmonad-7.jsonl"), "").unwrap();
    fs::write(tmp.path().join("other.jsonl"), "").unwrap();
    let sink = JsonlSink::open(tmp.path(), JsonlCaps::default()).unwrap();
    assert_eq!(sink.path(), tmp.path().join("wmonad-8.jsonl"));
}

#[test]
fn a_full_file_rotates_and_old_files_are_pruned() {
    let tmp = tempfile::tempdir().unwrap();
    let caps = JsonlCaps {
        rotate_bytes: 300,
        keep: 3,
    };
    let mut sink = JsonlSink::open(tmp.path(), caps).unwrap();
    for i in 0..20 {
        write(&mut sink, &format!("record {i:02} {}", "x".repeat(60))).unwrap();
    }
    let files = names(tmp.path());
    let numbered: Vec<&String> = files.iter().filter(|n| n.starts_with("wmonad-")).collect();
    assert_eq!(numbered.len(), 3, "{files:?}");
    let newest = sink.path();
    assert_eq!(
        fs::read_link(tmp.path().join(LATEST)).unwrap(),
        PathBuf::from(newest.file_name().unwrap())
    );
    for name in numbered {
        let text = fs::read_to_string(tmp.path().join(name)).unwrap();
        assert!(text.len() <= 300, "{name} has {} bytes", text.len());
        assert!(text.ends_with('\n'));
    }
    let last = fs::read_to_string(&newest).unwrap();
    assert!(last.contains("record 19"));
}

#[test]
fn pruning_spares_another_runs_live_file() {
    let tmp = tempfile::tempdir().unwrap();
    let caps = JsonlCaps {
        rotate_bytes: ROTATE_BYTES,
        keep: 2,
    };
    let mut live = JsonlSink::open(tmp.path(), caps).unwrap();
    write(&mut live, "live").unwrap();
    for n in 2..=4 {
        fs::write(tmp.path().join(format!("wmonad-{n}.jsonl")), "{}\n").unwrap();
    }
    let mut newer = JsonlSink::open(tmp.path(), caps).unwrap();
    write(&mut newer, "newer").unwrap();
    assert_eq!(
        names(tmp.path()),
        [
            "latest.jsonl",
            "wmonad-1.jsonl",
            "wmonad-4.jsonl",
            "wmonad-5.jsonl"
        ]
    );
    drop(live);
    // Positive control: once its run ends, the old file goes too.
    let mut newest = JsonlSink::open(tmp.path(), caps).unwrap();
    write(&mut newest, "newest").unwrap();
    assert_eq!(
        names(tmp.path()),
        ["latest.jsonl", "wmonad-5.jsonl", "wmonad-6.jsonl"]
    );
}

#[test]
fn a_failed_link_leaves_no_staged_link() {
    let tmp = tempfile::tempdir().unwrap();
    // A non-empty directory where the link goes: the rename over it fails.
    fs::create_dir_all(tmp.path().join(LATEST).join("x")).unwrap();
    let mut sink = JsonlSink::open(tmp.path(), JsonlCaps::default()).unwrap();
    write(&mut sink, "first").unwrap();
    assert_eq!(names(tmp.path()), ["latest.jsonl", "wmonad-1.jsonl"]);
    let notes = sink.take_notes();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("could not update latest.jsonl")),
        "{notes:?}"
    );
    write(&mut sink, "still written").unwrap();
    assert_eq!(sink.take_notes(), Vec::<String>::new());
    assert!(
        fs::read_to_string(sink.path())
            .unwrap()
            .contains("still written")
    );
}

#[test]
fn a_stale_staged_link_is_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let staged = tmp.path().join(format!(".{LATEST}.{}", std::process::id()));
    symlink("nowhere", &staged).unwrap();
    let mut sink = JsonlSink::open(tmp.path(), JsonlCaps::default()).unwrap();
    write(&mut sink, "first").unwrap();
    assert_eq!(names(tmp.path()), ["latest.jsonl", "wmonad-1.jsonl"]);
}

#[test]
fn an_unusable_dir_fails_to_open() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("file");
    fs::write(&file, "").unwrap();
    let err = JsonlSink::open(&file.join("logs"), JsonlCaps::default()).unwrap_err();
    assert!(
        err.to_string()
            .starts_with("could not set up the log directory"),
        "{err}"
    );
}

/// The environment variable that tells this test binary it is the child
/// of the full-disk test, and where to write.
const CHILD_DIR: &str = "WMONAD_TEST_FULL_DISK_DIR";

/// The history the full-disk child must keep.
const HISTORY: [&str; 4] = [
    "wmonad-1.jsonl",
    "wmonad-2.jsonl",
    "wmonad-3.jsonl",
    "wmonad-4.jsonl",
];

/// Fill `dir` with the history files.
fn write_history(dir: &Path) {
    for name in HISTORY {
        fs::write(dir.join(name), format!("{{\"history\":\"{name}\"}}\n")).unwrap();
    }
}

/// Check every history file is still there, unchanged.
fn assert_history(dir: &Path) {
    for name in HISTORY {
        let text = fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(text, format!("{{\"history\":\"{name}\"}}\n"), "{name}");
    }
}

/// Run the test `name` of this binary again as a child, with `dir` in
/// [`CHILD_DIR`] and a file size limit of a few KiB standing in for a
/// full disk: writes past it fail with EFBIG once SIGXFSZ is ignored.
fn run_child(name: &str, dir: &Path) {
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg("trap '' XFSZ; ulimit -f 8; exec \"$0\" \"$@\"")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(CHILD_DIR, dir)
        .status()
        .unwrap();
    assert!(status.success(), "the child failed: {status}");
}

/// The last 60 characters of `text`, for a short failure message.
fn tail(text: &str) -> String {
    let mut last: Vec<char> = text.chars().rev().take(60).collect();
    last.reverse();
    last.into_iter().collect()
}

#[test]
fn waits_a_full_disk_keeps_the_history() {
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        full_disk_child(Path::new(&dir));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    write_history(tmp.path());
    run_child("jsonl::waits_a_full_disk_keeps_the_history", tmp.path());
    assert_history(tmp.path());
    assert_eq!(
        names(tmp.path()),
        [
            "latest.jsonl",
            "wmonad-1.jsonl",
            "wmonad-2.jsonl",
            "wmonad-3.jsonl",
            "wmonad-4.jsonl",
            "wmonad-5.jsonl"
        ]
    );
    let live = fs::read_to_string(tmp.path().join("wmonad-5.jsonl")).unwrap();
    assert!(
        !live.is_empty() && live.ends_with('\n'),
        "the live file ends {:?}",
        tail(&live)
    );
    for line in live.lines() {
        serde_json::from_str::<serde_json::Value>(line).unwrap();
    }
}

/// Write until the file size limit refuses, then a few more, and check
/// the sink saw the failure.
fn full_disk_child(dir: &Path) {
    let caps = JsonlCaps {
        rotate_bytes: 64 * 1024,
        keep: KEEP_FILES,
    };
    let mut sink = JsonlSink::open(dir, caps).unwrap();
    let mut failures = 0;
    for i in 0..200 {
        if write(&mut sink, &format!("line {i} {}", "y".repeat(150))).is_err() {
            failures += 1;
        }
    }
    assert!(failures > 100, "only {failures} writes failed");
}

#[test]
fn waits_a_failed_write_after_a_rotation_prunes_nothing() {
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        rotation_child(Path::new(&dir));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    write_history(tmp.path());
    run_child(
        "jsonl::waits_a_failed_write_after_a_rotation_prunes_nothing",
        tmp.path(),
    );
    assert_history(tmp.path());
    let live = fs::read_to_string(tmp.path().join("wmonad-5.jsonl")).unwrap();
    assert!(live.contains("short"), "{live:?}");
}

/// Write one short line, then one too big for the file size limit: it
/// starts a new file, and its write fails there.
fn rotation_child(dir: &Path) {
    let caps = JsonlCaps {
        rotate_bytes: 1000,
        keep: KEEP_FILES,
    };
    let mut sink = JsonlSink::open(dir, caps).unwrap();
    write(&mut sink, "short").unwrap();
    let err = write(&mut sink, &"z".repeat(20_000)).unwrap_err();
    assert_eq!(err.raw_os_error(), Some(27), "{err}");
}

#[test]
fn a_new_file_is_linked_once_its_first_line_is_written() {
    let tmp = tempfile::tempdir().unwrap();
    let mut sink = JsonlSink::open(tmp.path(), JsonlCaps::default()).unwrap();
    assert_eq!(names(tmp.path()), ["wmonad-1.jsonl"]);
    write(&mut sink, "first").unwrap();
    assert_eq!(names(tmp.path()), ["latest.jsonl", "wmonad-1.jsonl"]);
}
