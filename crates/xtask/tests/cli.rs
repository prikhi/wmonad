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
fn log_targets_runs_on_the_files_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("crates/x/src/lib.rs");
    fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &file,
        format!("fn f() {{ info!({}: \"a\", \"x\"); }}\n", "t\u{61}rget"),
    )
    .expect("write");
    let out = xtask(&["log-targets", file.to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains(":1: a log target is written by hand."));
    fs::write(&file, "fn f() { info!(\"x\"); }\n").expect("write");
    let clean = xtask(&["log-targets", file.to_str().expect("utf-8")]);
    assert_eq!(clean.status.code(), Some(0));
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

#[test]
fn adr_prints_its_advice_after_the_refusals() {
    let dir = tempfile::tempdir().expect("temp dir");
    let record = dir.path().join("0001-a-decision.md");
    fs::write(&record, "# 1. A decision\n\n## Status\n\nMaybe\n").expect("write");
    let out = xtask(&["adr", record.to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("it lacks the heading '## Context'."),
        "{text}"
    );
    assert!(
        text.ends_with(
            "first line.\n\nAn ADR holds one decision with its evidence and the simplest alternative,\nargued at its strongest. The template and the rules for proposing,\naccepting and superseding an ADR are in docs/adr/README.md.\n\n"
        ),
        "{text}"
    );
}

#[test]
fn core_reexports_runs_on_the_root_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("haskell/wmonad/src")).expect("mkdir");
    fs::write(
        dir.path().join("haskell/wmonad/wmonad.cabal"),
        "library core\n  hs-source-dirs: core\n",
    )
    .expect("write");
    let out = xtask(&["core-reexports", dir.path().to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("the core library is not private."));
}

#[test]
fn internal_fences_runs_on_the_root_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("haskell/A/Internal")).expect("mkdir");
    fs::write(
        dir.path().join("haskell/A/Internal/B.hs"),
        "module A.Internal.B () where\n",
    )
    .expect("write");
    let out = xtask(&["internal-fences", dir.path().to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("A.Internal has no fence in .hlint.yaml.")
    );
}

#[test]
fn waits_budget_passes_a_failing_commands_exit_code_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let budgets = dir.path().join("b.toml");
    fs::write(&budgets, "[tiers]\nquick = 60\n").expect("write");
    let budgets = budgets.to_str().expect("utf-8");
    let failed = xtask(&[
        "budget",
        "--budgets",
        budgets,
        "quick",
        "--",
        "sh",
        "-c",
        "exit 7",
    ]);
    assert_eq!(failed.status.code(), Some(7));
    let passed = xtask(&["budget", "--budgets", budgets, "quick", "--", "true"]);
    assert_eq!(passed.status.code(), Some(0));
    let unknown = xtask(&["budget", "--budgets", budgets, "slow", "--", "true"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&unknown.stderr),
        "\nbudget: the tier 'slow' has no budget.\n    Add it to b.toml, or use one of: quick.\n"
    );
}

#[test]
fn waits_rule_history_reads_the_rule_files_git_knows() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut init = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            init.env_remove(name);
        }
    }
    assert!(
        init.current_dir(dir.path())
            .args(["init", "-q"])
            .status()
            .expect("git runs")
            .success()
    );
    fs::create_dir_all(dir.path().join("docs/agents")).expect("mkdir");
    fs::write(dir.path().join("AGENTS.md"), "- Log less.\n").expect("write");
    fs::write(dir.path().join("docs/agents/a.md"), "- Fixed in #42.\n").expect("write");
    fs::write(dir.path().join("notes.md"), "- Fixed in #43.\n").expect("write");
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let out = command
        .current_dir(dir.path())
        .arg("rule-history")
        .output()
        .expect("xtask runs");
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.starts_with(
            "\nrule-history: docs/agents/a.md:1 holds an issue or pull request number."
        ),
        "{text}"
    );
    assert!(!text.contains("notes.md"), "{text}");
}

#[test]
fn prose_takes_the_root_then_the_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("docs/agents")).expect("mkdir");
    fs::write(dir.path().join("docs/agents/r.md"), "Do this; do that.\n").expect("write");
    fs::write(dir.path().join("README.md"), "Fine.\n").expect("write");
    let root = dir.path().to_str().expect("utf-8");
    let refused = xtask(&["prose", root, "docs/agents/r.md"]);
    assert_eq!(refused.status.code(), Some(1));
    let text = String::from_utf8_lossy(&refused.stderr);
    assert!(
        text.starts_with("\nprose: docs/agents/r.md:1: a semicolon joins two sentences."),
        "{text}"
    );
    assert!(
        text.ends_with(
            "1 problem(s). Rules: docs/agents/docs-style.md, \"Which standard applies\"\n\n"
        ),
        "{text}"
    );
    assert_eq!(xtask(&["prose", root, "README.md"]).status.code(), Some(0));
}

#[test]
fn waits_doc_snippets_runs_the_ghc_it_is_given() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("docs/snippets")).expect("mkdir");
    fs::write(dir.path().join("README.md"), "```haskell\nx :: Int\n```\n").expect("write");
    fs::write(
        dir.path().join("docs/snippets/A.hs"),
        "-- snippet: x\nx :: Int\n-- end snippet\n",
    )
    .expect("write");
    let ghc = dir.path().join("fake-ghc");
    fs::write(&ghc, "#!/bin/sh\necho type error\nexit 1\n").expect("write");
    fs::set_permissions(&ghc, fs::Permissions::from_mode(0o755)).expect("chmod");
    let root = dir.path().to_str().expect("utf-8");
    let out = xtask(&["doc-snippets", "--ghc", ghc.to_str().expect("utf-8"), root]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("docs/snippets/A.hs: this snippet file does not typecheck.\n\ntype error"),
        "{text}"
    );
    let missing = xtask(&["doc-snippets", "--ghc", "/no/such/ghc", root]);
    assert_eq!(missing.status.code(), Some(2));
}

/// Run git in `dir` with no inherited `GIT_*` variables and no global or
/// system config, so a signing or hooks setting cannot change the result.
fn git(dir: &std::path::Path, args: &[&str]) -> Output {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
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

#[test]
fn waits_changelog_checks_the_branch_in_the_current_folder() {
    let dir = tempfile::tempdir().expect("temp dir");
    let commit = |message: &str| {
        let args = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            message,
        ];
        assert!(git(dir.path(), &["add", "-A"]).status.success());
        assert!(git(dir.path(), &args).status.success());
    };
    assert!(
        git(dir.path(), &["init", "-q", "-b", "master"])
            .status
            .success()
    );
    fs::write(dir.path().join("README.md"), "base\n").expect("write");
    commit("base");
    assert!(
        git(dir.path(), &["checkout", "-q", "-b", "topic"])
            .status
            .success()
    );
    fs::create_dir_all(dir.path().join("examples")).expect("mkdir");
    fs::write(dir.path().join("examples/a"), "x\n").expect("write");
    commit("change");
    let run = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        command
            .current_dir(dir.path())
            .args(["changelog", "master"])
            .output()
            .expect("xtask runs")
    };
    let refused = run();
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("(examples/a) but adds no changelog fragment")
    );
    fs::create_dir_all(dir.path().join("changelog.d")).expect("mkdir");
    fs::write(dir.path().join("changelog.d/1.feature.md"), "x\n").expect("write");
    commit("fragment");
    assert_eq!(run().status.code(), Some(0));
}

#[test]
fn waits_mutate_configs_runs_on_the_root_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    let write = |path: &str, text: &str| {
        let file = dir.path().join(path);
        fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
        fs::write(file, text).expect("write");
    };
    write(".hlint.yaml", "- ignore: {}\n");
    write("checks/hlint-core.yaml", "\n");
    write(
        "Cargo.toml",
        "[lints]\npedantic = { level = \"warn\", priority = -1 }\nnursery = { level = \"warn\", priority = -1 }\nunwrap_used = \"deny\"\n",
    );
    write(
        "deny.toml",
        "exclude-dev = true\ndeny = [{ crate = \"smithay\", wrappers = [\"wmonad-comp\"] }]\nallow = [\n  \"MIT\",               # Expat\n]\n",
    );
    write("clippy.toml", "\n");
    // Passes only while the workspace denies unwrap_used, so that mutant
    // dies; the two clippy groups and three deny.toml mutants survive.
    write(
        "checks/test-checks",
        "grep -q 'unwrap_used = \"deny\"' ../Cargo.toml\n",
    );
    let out = xtask(&["mutate-configs", dir.path().to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("killed   Cargo.toml: unwrap_used allowed"),
        "{stdout}"
    );
    assert!(stdout.ends_with("\n1 killed, 5 survived\n"), "{stdout}");
}

#[test]
fn waits_console_places_checks_the_rust_files_git_knows() {
    let dir = tempfile::tempdir().expect("temp dir");
    assert!(git(dir.path(), &["init", "-q"]).status.success());
    let exception = format!(
        "#[expect({}, reason = \"r\")]\nfn f() {{}}\n",
        ["clippy", "disallowed_methods"].join("::")
    );
    fs::create_dir_all(dir.path().join("crates/a/src")).expect("mkdir");
    fs::write(dir.path().join("crates/a/src/console.rs"), &exception).expect("write");
    let run = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        command
            .current_dir(dir.path())
            .arg("console-places")
            .output()
            .expect("xtask runs")
    };
    assert_eq!(run().status.code(), Some(0));
    fs::write(dir.path().join("crates/a/src/main.rs"), &exception).expect("write");
    let refused = run();
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .starts_with("\nconsole-places: crates/a/src/main.rs:1: stdout or stderr")
    );
}
