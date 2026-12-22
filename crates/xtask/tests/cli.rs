//! The `xtask` binary end to end: its exit codes and what it prints.

#![expect(
    clippy::expect_used,
    reason = "the helper is test code and should fail loudly"
)]

mod support;

use std::fs;
use std::process::{Command, Output};

use std::path::Path;

use support::{Repo, executable, hide, tree, without_git_env, write_file};

fn xtask(args: &[&str]) -> Output {
    xtask_in(None, args)
}

/// Run the xtask binary with `args`, in `dir` when given, with no inherited
/// `GIT_*` variables.
fn xtask_in(dir: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    without_git_env(&mut command).args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.output().expect("xtask runs")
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
    fs::write(&props, hide("{w}(11)\n", &[("w", "with_c\u{61}ses")])).expect("write");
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
    let run = || xtask_in(Some(dir.path()), &["property-caps", "props.rs"]);
    assert_eq!(run().status.code(), Some(2));
    write_file(
        &dir.path().join("checks/test-budgets.toml"),
        "[properties]\nmax-cases = 10\n",
    );
    assert_eq!(run().status.code(), Some(0));
}

#[test]
fn no_sleep_runs_on_the_files_it_is_given() {
    let source = hide("fn t() { {s}(d); }\n", &[("s", "sle\u{65}p")]);
    let dir = tree(&[("crates/x/tests/a.rs", &source)]);
    let test = dir.path().join("crates/x/tests/a.rs");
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
fn waits_unsafe_crates_runs_the_cargo_it_is_given() {
    let dir = tree(&[
        (
            "docs/agents/rust.md",
            "## Third-party crates with `unsafe`\n\n| Crate | Used for |\n| --- | --- |\n| `rustix` | calls |\n",
        ),
        ("crates/wmonad-text/Cargo.toml", ""),
    ]);
    let crate_id = r#"{"name": "wmonad-text", "version": "0.0.0", "source": {"Path": "p"}}"#;
    let dep_id = r#"{"name": "memchr", "version": "1.0.0", "source": {"Registry": {}}}"#;
    let counts = |n: u32| {
        format!(
            r#"{{"functions": {{"unsafe_": 0}}, "exprs": {{"unsafe_": {n}}}, "item_impls": {{"unsafe_": 0}}, "item_traits": {{"unsafe_": 0}}, "methods": {{"unsafe_": 0}}}}"#
        )
    };
    let report = format!(
        r#"{{"packages": [{{"package": {{"id": {crate_id}, "dependencies": [{dep_id}]}}, "unsafety": {{"used": {c0}, "unused": {c0}}}}}, {{"package": {{"id": {dep_id}, "dependencies": []}}, "unsafety": {{"used": {c3}, "unused": {c0}}}}}]}}"#,
        c0 = counts(0),
        c3 = counts(3)
    );
    write_file(&dir.path().join("report.json"), &report);
    let cargo = dir.path().join("cargo");
    executable(
        &cargo,
        &format!("#!/bin/sh\ncat {}/report.json\n", dir.path().display()),
    );
    let root = dir.path().to_str().expect("utf-8");
    let out = xtask(&[
        "unsafe-crates",
        "--cargo",
        cargo.to_str().expect("utf-8"),
        root,
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("wmonad-text depends on memchr, which has 3 `unsafe` items")
    );
}

#[test]
fn unsafe_placement_runs_on_the_root_it_is_given() {
    let dir = tree(&[
        (
            "crates/wmonad-comp/Cargo.toml",
            "[package]\nname = \"wmonad-comp\"\n",
        ),
        ("crates/wmonad-comp/src/lib.rs", "//! P.\n"),
    ]);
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
    let dir = tree(&[
        (
            "haskell/wmonad/wmonad.cabal",
            "library core\n  hs-source-dirs: core\n",
        ),
        ("haskell/wmonad/src/.keep", ""),
    ]);
    let out = xtask(&["core-reexports", dir.path().to_str().expect("utf-8")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("the core library is not private."));
}

#[test]
fn internal_fences_runs_on_the_root_it_is_given() {
    let dir = tree(&[("haskell/A/Internal/B.hs", "module A.Internal.B () where\n")]);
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
    let repo = Repo::init();
    write_file(&repo.path().join("AGENTS.md"), "- Log less.\n");
    write_file(&repo.path().join("docs/agents/a.md"), "- Fixed in #42.\n");
    write_file(&repo.path().join("notes.md"), "- Fixed in #43.\n");
    let out = xtask_in(Some(repo.path()), &["rule-history"]);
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
    let dir = tree(&[
        ("docs/agents/r.md", "Do this; do that.\n"),
        ("README.md", "Fine.\n"),
    ]);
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
    let dir = tree(&[
        ("README.md", "```haskell\nx :: Int\n```\n"),
        (
            "docs/snippets/A.hs",
            "-- snippet: x\nx :: Int\n-- end snippet\n",
        ),
    ]);
    let ghc = dir.path().join("fake-ghc");
    executable(&ghc, "#!/bin/sh\necho type error\nexit 1\n");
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

/// `xtask commit-msg` on `message`, run in the repository `dir`.
fn commit_msg(dir: &Path, message: &str) -> Output {
    fs::write(dir.join("MSG"), message).expect("write");
    xtask_in(Some(dir), &["commit-msg", "MSG"])
}

#[test]
fn waits_commit_msg_refuses_a_bad_message_unless_git_is_merging() {
    let repo = Repo::init();
    repo.commit(&[], "Base");
    let dir = repo.path();
    let bad = "Fix the crash\n\nWhy.\n";
    let refused = commit_msg(dir, bad);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("not in Title Case"));
    assert_eq!(
        commit_msg(dir, "Fix The Crash\n\nWhy.\n").status.code(),
        Some(0)
    );
    let head = repo.git(&["rev-parse", "HEAD"]);
    fs::write(dir.join(".git/MERGE_HEAD"), head.stdout).expect("write");
    assert_eq!(commit_msg(dir, bad).status.code(), Some(0));
}

#[test]
fn waits_changelog_checks_the_branch_in_the_current_folder() {
    let repo = Repo::init();
    repo.commit(&[("README.md", "base\n")], "base");
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit(&[("examples/a", "x\n")], "change");
    let run = || xtask_in(Some(repo.path()), &["changelog", "master"]);
    let refused = run();
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("(examples/a) but adds no changelog fragment")
    );
    repo.commit(&[("changelog.d/1.feature.md", "x\n")], "fragment");
    assert_eq!(run().status.code(), Some(0));
}

#[test]
fn waits_lint_settings_changed_answers_on_stdout() {
    let repo = Repo::init();
    repo.commit(&[("README.md", "base\n")], "base");
    repo.git(&["checkout", "-q", "-b", "topic"]);
    let run = || xtask_in(Some(repo.path()), &["lint-settings-changed", "master"]);
    let unchanged = run();
    assert_eq!(unchanged.status.code(), Some(0));
    assert_eq!(unchanged.stdout, b"no\n");
    repo.commit(&[("clippy.toml", "x\n")], "setting");
    let changed = run();
    assert_eq!(changed.status.code(), Some(0));
    assert_eq!(changed.stdout, b"yes\n");
    let broken = xtask_in(Some(repo.path()), &["lint-settings-changed", "nope"]);
    assert_eq!(broken.status.code(), Some(2));
    assert_eq!(broken.stdout, b"");
    assert!(
        String::from_utf8_lossy(&broken.stderr)
            .starts_with("lint-settings-changed: could not list the changes since nope: ")
    );
}

#[test]
fn waits_mutate_configs_runs_on_the_root_it_is_given() {
    let dir = tempfile::tempdir().expect("temp dir");
    let write = |path: &str, text: &str| write_file(&dir.path().join(path), text);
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
    let repo = Repo::init();
    let dir = repo.path();
    let exception = hide(
        "#[expect({lint}, reason = \"r\")]\nfn f() {}\n",
        &[("lint", "clippy::disallowed_m\u{65}thods")],
    );
    write_file(&dir.join("crates/a/src/console.rs"), &exception);
    let run = || xtask_in(Some(dir), &["console-places"]);
    assert_eq!(run().status.code(), Some(0));
    fs::write(dir.join("crates/a/src/main.rs"), &exception).expect("write");
    let refused = run();
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .starts_with("\nconsole-places: crates/a/src/main.rs:1: stdout or stderr")
    );
}
