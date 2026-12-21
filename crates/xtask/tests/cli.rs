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

#[test]
fn property_caps_prints_its_rules_line_after_the_refusals() {
    let dir = tempfile::tempdir().expect("temp dir");
    let budgets = dir.path().join("budgets.toml");
    fs::write(&budgets, "[properties]\nmax-cases = 10\n").expect("write");
    let props = dir.path().join("props.rs");
    fs::write(&props, format!("{}(11)\n", "with_c\u{61}ses")).expect("write");
    let out = xtask(&[
        "property-caps",
        "--budgets",
        budgets.to_str().expect("utf-8"),
        props.to_str().expect("utf-8"),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.ends_with(
            ":1: a property sets 11 cases; the limit is 10.\n    Lower the count. Raise it for long runs from outside, with PROPTEST_CASES or --hedgehog-tests.\n\nRules: docs/agents/testing.md\n"
        ),
        "{text}"
    );
}

#[test]
fn property_caps_reads_its_budgets_from_the_working_directory() {
    let dir = tempfile::tempdir().expect("temp dir");
    let props = dir.path().join("props.rs");
    fs::write(&props, "fn f() {}\n").expect("write");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .current_dir(dir.path())
            .args(["property-caps", "props.rs"])
            .output()
            .expect("xtask runs")
    };
    assert_eq!(run().status.code(), Some(2));
    fs::create_dir_all(dir.path().join("checks")).expect("mkdir");
    fs::write(
        dir.path().join("checks/test-budgets.toml"),
        "[properties]\nmax-cases = 10\n",
    )
    .expect("write");
    assert_eq!(run().status.code(), Some(0));
}

#[test]
fn no_sleep_runs_on_the_files_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    let test = dir.path().join("crates/x/tests/a.rs");
    fs::create_dir_all(test.parent().expect("parent")).expect("mkdir");
    fs::write(&test, format!("fn t() {{ {}(d); }}\n", "sle\u{65}p")).expect("write");
    let out = xtask(&["no-sleep", test.to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains(":1: a test calls sleep."));
}

#[test]
fn unsafe_placement_runs_on_the_root_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    let lib = dir.path().join("crates/wmonad-comp/src/lib.rs");
    fs::create_dir_all(lib.parent().expect("parent")).expect("mkdir");
    fs::write(
        dir.path().join("crates/wmonad-comp/Cargo.toml"),
        "[package]\nname = \"wmonad-comp\"\n",
    )
    .expect("write");
    fs::write(&lib, "//! P.\n").expect("write");
    let out = xtask(&["unsafe-placement", dir.path().to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("the crate root lacks"));
}

/// Run git in `dir` with no inherited `GIT_*` variables.
fn git(dir: &std::path::Path, args: &[&str]) -> Output {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git runs")
}

/// `xtask commit-msg` on `message`, run in the repository `dir`.
fn commit_msg(dir: &std::path::Path, message: &str) -> Output {
    let file = dir.join("MSG");
    fs::write(&file, message).expect("write");
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .current_dir(dir)
        .args(["commit-msg", "MSG"])
        .output()
        .expect("xtask runs")
}

#[test]
fn waits_commit_msg_refuses_a_bad_message_unless_git_is_merging() {
    let dir = tempfile::tempdir().expect("temp dir");
    assert!(git(dir.path(), &["init", "-q"]).status.success());
    assert!(
        git(
            dir.path(),
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "Base"
            ]
        )
        .status
        .success()
    );
    let bad = "Fix the crash\n\nWhy.\n";
    let refused = commit_msg(dir.path(), bad);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("not in Title Case"));
    assert_eq!(
        commit_msg(dir.path(), "Fix The Crash\n\nWhy.\n")
            .status
            .code(),
        Some(0)
    );
    let head = git(dir.path(), &["rev-parse", "HEAD"]);
    fs::write(dir.path().join(".git/MERGE_HEAD"), head.stdout).expect("write");
    assert_eq!(commit_msg(dir.path(), bad).status.code(), Some(0));
}
