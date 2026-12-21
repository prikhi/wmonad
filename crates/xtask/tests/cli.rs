//! The `xtask` binary end to end: its exit codes and what it prints.

#![expect(
    clippy::expect_used,
    reason = "the helper is test code and should fail loudly"
)]

use std::fs;
use std::process::{Command, Output};

fn xtask(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()
        .expect("xtask runs")
}

#[test]
fn a_clean_file_passes_silently() {
    let dir = tempfile::tempdir().expect("temp dir");
    let page = dir.path().join("ok.md");
    fs::write(&page, "Fine: yes.\n").expect("write");
    let out = xtask(&["no-em-dash", page.to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stderr, b"");
}

#[test]
fn a_refusal_exits_1_and_prints_where_what_and_how() {
    let dir = tempfile::tempdir().expect("temp dir");
    let page = dir.path().join("dash.md");
    fs::write(&page, "A \u{2014} b.\n").expect("write");
    let path = page.to_str().expect("utf-8");
    let out = xtask(&["no-em-dash", path]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "\nno-em-dash: {path}:1: the line has an em-dash.\n    Write two sentences, or use a colon or a list (docs/agents/docs-style.md).\n"
        )
    );
}

#[test]
fn a_check_that_cannot_run_exits_2_and_says_why() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = xtask(&["agent-files", dir.path().to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(2));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.starts_with("agent-files: could not read "), "{text}");
}
