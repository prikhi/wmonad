//! The `xtask` binary end to end: its exit codes and what it prints.

#![expect(
    clippy::expect_used,
    reason = "the helper is test code and should fail loudly"
)]

mod support;

use std::process::{Command, Output};

use std::path::Path;

use support::{
    Repo, branch, hide, measured_base, measured_out, tree, without_git_env, write_file, write_lcov,
};
use test_assert::{
    assert_contains, assert_ends_with, assert_exit, assert_not_contains, assert_starts_with,
};

/// Write a shell script with `body` to `path` and make it executable,
/// to stand in for a tool a check runs.
#[track_caller]
fn executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    write_file(path, body);
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("make the script executable");
}

#[track_caller]
fn xtask(args: &[&str]) -> Output {
    xtask_in(None, args)
}

/// Run the xtask binary with `args`, in `dir` when given, with no inherited
/// `GIT_*` variables.
#[track_caller]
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
    let dir = tree(&[("ok.md", "Fine: yes.\n")]);
    let out = xtask_in(Some(dir.path()), &["check", "no-em-dash", "ok.md"]);
    assert_exit!("the run on a clean file", 0, &out);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn a_refusal_exits_1_and_prints_where_what_and_how() {
    let dir = tree(&[("docs/dash.md", "A \u{2014} b.\n")]);
    let out = xtask_in(Some(dir.path()), &["check", "no-em-dash", "docs/dash.md"]);
    assert_exit!("the run on a file with the refused dash", 1, &out);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "no-em-dash: docs/dash.md:1: the line has an em-dash.\n    Write two sentences, or use a colon or a list.\n\n1 refused. Rules: docs/agents/docs-style.md\n\nRefused: no-em-dash.\n"
    );
}

#[test]
fn a_check_that_cannot_run_exits_2_and_says_why() {
    let dir = tempfile::tempdir().expect("temp dir");
    let out = xtask_in(Some(dir.path()), &["check", "agent-files"]);
    assert_exit!("the run on a folder without the agent files", 2, &out);
    assert_starts_with!(
        "what the run printed as errors",
        "agent-files: could not run: could not read ",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn property_caps_refuses_a_count_over_the_limit_in_its_budgets() {
    let dir = tree(&[
        ("checks/test-budgets.toml", "[properties]\nmax-cases = 10\n"),
        ("props.rs", &hide("{w}(11)\n", &[("w", "with_c\u{61}ses")])),
    ]);
    let out = xtask_in(Some(dir.path()), &["check", "property-caps", "props.rs"]);
    assert_exit!("the run on a property over the limit", 1, &out);
    let text = String::from_utf8_lossy(&out.stderr);
    assert_starts_with!(
        "what the run printed as errors",
        "property-caps: props.rs:1: a property sets 11 cases, and the limit is 10.\n",
        &text
    );
    assert_contains!(
        "what the run printed as errors",
        "1 refused. Rules: docs/agents/testing.md, \"Time budgets\"\n",
        &text
    );
}

#[test]
fn property_caps_reads_its_budgets_from_the_working_directory() {
    let dir = tree(&[("props.rs", "fn f() {}\n")]);
    let run = || xtask_in(Some(dir.path()), &["check", "property-caps", "props.rs"]);
    assert_exit!("the run in a folder without the budgets", 2, &run());
    write_file(
        &dir.path().join("checks/test-budgets.toml"),
        "[properties]\nmax-cases = 10\n",
    );
    assert_exit!("the run in a folder with the budgets", 0, &run());
}

#[test]
fn no_sleep_runs_on_the_files_it_is_given() {
    let source = hide("fn t() { {s}(d); }\n", &[("s", "sle\u{65}p")]);
    let dir = tree(&[("crates/x/tests/a.rs", &source)]);
    let out = xtask_in(
        Some(dir.path()),
        &["check", "no-sleep", "crates/x/tests/a.rs"],
    );
    assert_exit!("the run on the test file it was given", 1, &out);
    assert_starts_with!(
        "what the run printed as errors",
        "no-sleep: crates/x/tests/a.rs:1: a test calls sleep.",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn log_targets_runs_on_the_files_it_is_given() {
    let source = format!("fn f() {{ info!({}: \"a\", \"x\"); }}\n", "t\u{61}rget");
    let dir = tree(&[("crates/x/src/lib.rs", &source)]);
    let run = || {
        xtask_in(
            Some(dir.path()),
            &["check", "log-targets", "crates/x/src/lib.rs"],
        )
    };
    let out = run();
    assert_exit!("the run on the source file it was given", 1, &out);
    assert_starts_with!(
        "what the run printed as errors",
        "log-targets: crates/x/src/lib.rs:1: a log target is written by hand.",
        &String::from_utf8_lossy(&out.stderr)
    );
    write_file(
        &dir.path().join("crates/x/src/lib.rs"),
        "fn f() { info!(\"x\"); }\n",
    );
    assert_exit!("the run on the same file made clean", 0, &run());
}

#[test]
fn waits_unsafe_crates_reads_the_reports_its_option_names() {
    let dir = tree(&[
        (
            "checks/unsafe-crates.toml",
            "[crates]\nrustix = \"calls\"\n",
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
    write_file(&dir.path().join("reports/wmonad-text.json"), &report);
    let out = xtask_in(
        Some(dir.path()),
        &["check", "unsafe-crates", "--reports", "reports"],
    );
    assert_exit!("the run with the reports it was given", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "wmonad-text depends on memchr, which has 3 `unsafe` items",
        &String::from_utf8_lossy(&out.stderr)
    );
    // With a base and no change to what it reads, the check reads
    // nothing. Positive control: the same run without it refuses, above.
    let repo = Repo::init();
    for entry in std::fs::read_dir(dir.path()).expect("the root") {
        let entry = entry.expect("an entry");
        let to = repo.path().join(entry.file_name());
        Command::new("cp")
            .args([
                "-r",
                &entry.path().display().to_string(),
                &to.display().to_string(),
            ])
            .status()
            .expect("cp runs");
    }
    repo.commit(&[], "base");
    let since = xtask_in(
        Some(repo.path()),
        &[
            "check",
            "unsafe-crates",
            "--base",
            "master",
            "--reports",
            "reports",
        ],
    );
    assert_exit!("the run since a base with no change", 0, &since);
}

#[test]
fn unsafe_placement_runs_in_the_working_directory() {
    let dir = tree(&[
        (
            "crates/wmonad-comp/Cargo.toml",
            "[package]\nname = \"wmonad-comp\"\n",
        ),
        ("crates/wmonad-comp/src/lib.rs", "//! P.\n"),
    ]);
    let out = xtask_in(Some(dir.path()), &["check", "unsafe-placement"]);
    assert_exit!("the run in the root", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "the crate root lacks",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn adr_names_each_problem_and_its_rules() {
    let dir = tree(&[(
        "docs/adr/0001-a-decision.md",
        "# 1. A decision\n\n## Status\n\nMaybe\n",
    )]);
    let out = xtask_in(
        Some(dir.path()),
        &["check", "adr", "docs/adr/0001-a-decision.md"],
    );
    assert_exit!("the run on a record with a bad status", 1, &out);
    let text = String::from_utf8_lossy(&out.stderr);
    assert_contains!(
        "what the run printed as errors",
        "adr: docs/adr/0001-a-decision.md: it lacks the heading '## Context'.\n",
        &text
    );
    assert_contains!(
        "what the run printed as errors",
        " refused. Rules: docs/adr/README.md\n",
        &text
    );
}

#[test]
fn core_reexports_runs_in_the_working_directory() {
    let dir = tree(&[
        (
            "haskell/wmonad/wmonad.cabal",
            "library core\n  hs-source-dirs: core\n",
        ),
        ("haskell/wmonad/src/.keep", ""),
    ]);
    let out = xtask_in(Some(dir.path()), &["check", "core-reexports"]);
    assert_exit!("the run in the root", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "the core library is not private.",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn internal_fences_runs_in_the_working_directory() {
    let dir = tree(&[("haskell/A/Internal/B.hs", "module A.Internal.B () where\n")]);
    let out = xtask_in(Some(dir.path()), &["check", "internal-fences"]);
    assert_exit!("the run in the root", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "A.Internal has no fence in .hlint.yaml.",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn waits_budget_passes_a_failing_commands_exit_code_on() {
    let dir = tree(&[("checks/test-budgets.toml", "[tiers]\nquick = 60\n")]);
    let budget = |args: &[&str]| {
        let args: Vec<&str> = std::iter::once("budget")
            .chain(args.iter().copied())
            .collect();
        xtask_in(Some(dir.path()), &args)
    };
    let failed = budget(&["quick", "--", "sh", "-c", "exit 7"]);
    assert_exit!("the run of a command that exits with 7", 7, &failed);
    assert_exit!(
        "the run of a command that passes",
        0,
        &budget(&["quick", "--", "true"])
    );
    let unknown = budget(&["slow", "--", "true"]);
    assert_exit!("the run for a tier without a budget", 1, &unknown);
    assert_eq!(
        String::from_utf8_lossy(&unknown.stderr),
        "budget: the tier 'slow' has no budget.\n    Add it to test-budgets.toml, or use one of: quick.\n\n1 refused. Rules: docs/agents/testing.md, \"Time budgets\"\n\nRefused: budget.\n"
    );
}

#[test]
fn waits_rule_history_reads_the_rule_files_git_knows() {
    let repo = Repo::init();
    write_file(&repo.path().join("AGENTS.md"), "- Log less.\n");
    write_file(&repo.path().join("docs/agents/a.md"), "- Fixed in #42.\n");
    write_file(&repo.path().join("notes.md"), "- Fixed in #43.\n");
    let out = xtask_in(Some(repo.path()), &["check", "rule-history"]);
    assert_exit!("the run in a repository with a numbered rule file", 1, &out);
    let text = String::from_utf8_lossy(&out.stderr);
    assert_starts_with!(
        "what the run printed as errors",
        "rule-history: docs/agents/a.md:1: holds an issue or pull request number.\n    > - Fixed in #42.\n",
        &text
    );
    assert_not_contains!("what the run printed as errors", "notes.md", &text);
}

#[test]
fn prose_checks_the_files_it_is_given() {
    let dir = tree(&[
        ("docs/agents/r.md", "Do this; do that.\n"),
        ("README.md", "Fine.\n"),
    ]);
    let refused = xtask_in(Some(dir.path()), &["check", "prose", "docs/agents/r.md"]);
    assert_exit!("the run on a rule file with a semicolon", 1, &refused);
    assert_starts_with!(
        "what the run printed as errors",
        "prose: docs/agents/r.md:1: a semicolon joins two sentences.\n    > Do this; do that.\n",
        &String::from_utf8_lossy(&refused.stderr)
    );
    assert_exit!(
        "the run on a clean file",
        0,
        &xtask_in(Some(dir.path()), &["check", "prose", "README.md"])
    );
}

#[test]
fn waits_doc_snippets_runs_the_ghc_on_the_path() {
    let dir = tree(&[
        ("README.md", "```haskell\nx :: Int\n```\n"),
        (
            "docs/snippets/A.hs",
            "-- snippet: x\nx :: Int\n-- end snippet\n",
        ),
    ]);
    executable(
        &dir.path().join("bin/ghc"),
        "#!/bin/sh\necho type error\nexit 1\n",
    );
    let path = format!(
        "{}:{}",
        dir.path().join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = without_git_env(&mut Command::new(env!("CARGO_BIN_EXE_xtask")))
        .env("PATH", path)
        .current_dir(dir.path())
        .args(["check", "doc-snippets"])
        .output()
        .expect("xtask runs");
    assert_exit!("the run with a compiler that refuses the file", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "doc-snippets: docs/snippets/A.hs: this snippet file does not typecheck.\n    | type error\n",
        &String::from_utf8_lossy(&out.stderr)
    );
}

/// `xtask check commit-msg` on `message`, run in the repository `dir`.
#[track_caller]
fn commit_msg(dir: &Path, message: &str) -> Output {
    write_file(&dir.join("MSG"), message);
    xtask_in(Some(dir), &["check", "commit-msg", "MSG"])
}

#[test]
fn waits_commit_msg_refuses_a_bad_message_unless_git_is_merging() {
    let repo = Repo::init();
    repo.commit(&[], "Base");
    let dir = repo.path();
    let bad = "Fix the crash\n\nWhy.\n";
    let refused = commit_msg(dir, bad);
    assert_exit!("the run on a subject in sentence case", 1, &refused);
    assert_contains!(
        "what the run printed as errors",
        "not in Title Case",
        &String::from_utf8_lossy(&refused.stderr)
    );
    assert_exit!(
        "the run on a subject in title case",
        0,
        &commit_msg(dir, "Fix The Crash\n\nWhy.\n")
    );
    let head = repo.git(&["rev-parse", "HEAD"]);
    write_file(
        &dir.join(".git/MERGE_HEAD"),
        &String::from_utf8_lossy(&head.stdout),
    );
    assert_exit!(
        "the run on the bad message while git merges",
        0,
        &commit_msg(dir, bad)
    );
}

#[test]
fn waits_changelog_checks_the_branch_in_the_current_folder() {
    let repo = Repo::init();
    repo.commit(&[("README.md", "base\n")], "base");
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit(&[("examples/a", "x\n")], "change");
    let run = || {
        xtask_in(
            Some(repo.path()),
            &["check", "changelog", "--base", "master"],
        )
    };
    let refused = run();
    assert_exit!("the run on a branch without a fragment", 1, &refused);
    assert_contains!(
        "what the run printed as errors",
        "(examples/a) but adds no changelog fragment",
        &String::from_utf8_lossy(&refused.stderr)
    );
    repo.commit(&[("changelog.d/1.feature.md", "x\n")], "fragment");
    assert_exit!("the run on the branch with a fragment", 0, &run());
}

#[test]
fn waits_lint_settings_changed_answers_on_stdout() {
    let repo = Repo::init();
    repo.commit(&[("README.md", "base\n")], "base");
    repo.git(&["checkout", "-q", "-b", "topic"]);
    let run = || xtask_in(Some(repo.path()), &["lint-settings-changed", "master"]);
    let unchanged = run();
    assert_exit!("the run on a branch that changes no setting", 0, &unchanged);
    assert_eq!(String::from_utf8_lossy(&unchanged.stdout), "no\n");
    repo.commit(&[("clippy.toml", "x\n")], "setting");
    let changed = run();
    assert_exit!("the run on a branch that changes a setting", 0, &changed);
    assert_eq!(String::from_utf8_lossy(&changed.stdout), "yes\n");
    let broken = xtask_in(Some(repo.path()), &["lint-settings-changed", "nope"]);
    assert_exit!("the run against a base that is not there", 2, &broken);
    assert_eq!(String::from_utf8_lossy(&broken.stdout), "");
    assert_starts_with!(
        "what the run printed as errors",
        "lint-settings-changed: could not run: could not list the changes since nope: ",
        &String::from_utf8_lossy(&broken.stderr)
    );
}

/// A repo on `topic` whose branch adds a test to `src/lib.rs`,
/// with `master` at the base before the addition.
#[track_caller]
fn added_test_repo() -> Repo {
    let repo = Repo::init();
    repo.commit(&[("src/lib.rs", "fn helper() {}\n")], "base");
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit(
        &[("src/lib.rs", "fn helper() {}\n\n#[test]\nfn added() {}\n")],
        "test",
    );
    repo
}

#[test]
fn waits_changed_tests_lists_the_branch_s_tests_or_says_why_it_cannot() {
    let repo = added_test_repo();
    let listed = xtask_in(Some(repo.path()), &["changed-tests", "master"]);
    assert_exit!("the run on a branch that adds a test", 0, &listed);
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "# The tests the branch adds or changes (xtask changed-tests).\nrust added\n"
    );
    let broken = xtask_in(Some(repo.path()), &["changed-tests", "nope"]);
    assert_exit!("the run against a base that is not there", 2, &broken);
    assert_eq!(String::from_utf8_lossy(&broken.stdout), "");
    assert_starts_with!(
        "what the run printed as errors",
        "changed-tests: could not run: ",
        &String::from_utf8_lossy(&broken.stderr)
    );
}

#[test]
fn waits_changed_tests_ignores_the_no_prefix_setting() {
    let repo = added_test_repo();
    let listed = xtask_in(Some(repo.path()), &["changed-tests", "master"]);
    assert_exit!("the run without a prefix setting", 0, &listed);
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "# The tests the branch adds or changes (xtask changed-tests).\nrust added\n"
    );
    // A no-prefix setting changes nothing: git runs with fixed a/
    // and b/ prefixes, so the list is the same.
    repo.git(&["config", "diff.noPrefix", "true"]);
    let again = xtask_in(Some(repo.path()), &["changed-tests", "master"]);
    assert_exit!("the run with diff.noPrefix set", 0, &again);
    assert_eq!(
        String::from_utf8_lossy(&again.stdout),
        String::from_utf8_lossy(&listed.stdout)
    );
}

#[test]
fn waits_changed_tests_ignores_the_inter_hunk_context_setting() {
    let repo = Repo::init();
    repo.commit(
        &[
            (
                "src/lib.rs",
                "#[test]\nfn first() {\n    let _ = 1;\n}\n\n#[test]\nfn middle() {\n    let _ = 1;\n}\n\n#[test]\nfn last() {\n    let _ = 1;\n}\n",
            ),
        ],
        "base",
    );
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit(
        &[
            (
                "src/lib.rs",
                "#[test]\nfn first() {\n    let _ = 2;\n}\n\n#[test]\nfn middle() {\n    let _ = 1;\n}\n\n#[test]\nfn last() {\n    let _ = 3;\n}\n",
            ),
        ],
        "change",
    );
    let listed = xtask_in(Some(repo.path()), &["changed-tests", "master"]);
    assert_exit!("the run without an inter-hunk setting", 0, &listed);
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "# The tests the branch adds or changes (xtask changed-tests).\nrust first\nrust last\n"
    );
    // A large inter-hunk context would merge the two changes'
    // hunks and pull the unchanged middle test in. The diff pins
    // the context to zero, so the list is the same.
    repo.git(&["config", "diff.interHunkContext", "10"]);
    let again = xtask_in(Some(repo.path()), &["changed-tests", "master"]);
    assert_exit!("the run with diff.interHunkContext set", 0, &again);
    assert_eq!(
        String::from_utf8_lossy(&again.stdout),
        String::from_utf8_lossy(&listed.stdout)
    );
}

#[test]
fn waits_coverage_diff_lists_the_lines_that_differ() {
    let (repo, base, base_short) = changed_repo("crates/x.rs", "one\ntwo\n", "one\nchanged\n");
    let out = measured_run(
        &repo,
        "crates/x.rs",
        &base,
        &[(1, 1), (2, 1)],
        &[(1, 1), (2, 0)],
    );
    assert_lines_report(&out, &base_short);
    // A mnemonic prefix setting changes nothing: git runs with
    // fixed a/ and b/ prefixes, so the report is the same.
    repo.git(&["config", "diff.mnemonicPrefix", "true"]);
    let again = measured_run(
        &repo,
        "crates/x.rs",
        &base,
        &[(1, 1), (2, 1)],
        &[(1, 1), (2, 0)],
    );
    assert_lines_report(&again, &base_short);
}

#[test]
fn waits_coverage_diff_ignores_the_inter_hunk_context_setting() {
    let repo = Repo::init();
    repo.commit(
        &[("crates/x.rs", "one\ntwo\nthree\nfour\nfive\nsix\nseven\n")],
        "base",
    );
    let base = repo.head();
    repo.commit(
        &[("crates/x.rs", "one\ntwo\nTHREE\nfour\nfive\nsix\nSEVEN\n")],
        "change",
    );
    let base_lines = [(1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1), (7, 1)];
    let branch_lines = [(1, 1), (2, 1), (3, 0), (4, 1), (5, 0), (6, 1), (7, 0)];
    // Line 5 is unchanged and uncovered: it stays out of the diff
    // list, so the merged hunk a large inter-hunk context would make
    // must not pull it in.
    let first = measured_run(&repo, "crates/x.rs", &base, &base_lines, &branch_lines);
    assert_exit!("the run without an inter-hunk setting", 0, &first);
    assert_contains!(
        "the run without an inter-hunk setting",
        "In this pull request's diff, not covered (2):\n  crates/x.rs: 3, 7\n",
        &String::from_utf8_lossy(&first.stdout)
    );
    repo.git(&["config", "diff.interHunkContext", "10"]);
    let again = measured_run(&repo, "crates/x.rs", &base, &base_lines, &branch_lines);
    assert_exit!("the run with diff.interHunkContext set", 0, &again);
    assert_eq!(
        String::from_utf8_lossy(&again.stdout),
        String::from_utf8_lossy(&first.stdout)
    );
}

#[test]
fn waits_coverage_diff_says_when_the_base_is_not_an_ancestor() {
    let repo = Repo::init();
    repo.commit(&[("crates/x.rs", "one\ntwo\n")], "branch point");
    let branch_point = repo.head();
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit(&[("crates/x.rs", "one\nchanged\n")], "change");
    repo.git(&["checkout", "-q", "master"]);
    repo.commit(&[("crates/x.rs", "master\ntwo\n")], "moved");
    repo.git(&["checkout", "-q", "topic"]);
    // master moved past the branch point, so its newer line
    // reads as part of the diff. The section says so.
    let moved = measured_run(
        &repo,
        "crates/x.rs",
        "master",
        &[(1, 1), (2, 1)],
        &[(1, 1), (2, 0)],
    );
    assert_exit!("the run against a moved base", 0, &moved);
    assert_contains!(
        "the run against a moved base",
        "The base is not an ancestor of this branch, so lines the base changed since the branch point count as this diff. Merge the base first to see the pull request's view.",
        &String::from_utf8_lossy(&moved.stdout)
    );
    // Positive control: the branch point is an ancestor, so
    // the section prints no such line.
    let ancestor = measured_run(
        &repo,
        "crates/x.rs",
        &branch_point,
        &[(1, 1), (2, 1)],
        &[(1, 1), (2, 0)],
    );
    assert_exit!("the run against the branch point", 0, &ancestor);
    assert_not_contains!(
        "the run against the branch point",
        "is not an ancestor",
        &String::from_utf8_lossy(&ancestor.stdout)
    );
}

#[test]
fn waits_coverage_diff_fails_on_a_quoted_diff_header() {
    let (repo, base, _base_short) = changed_repo("my file.rs", "one\n", "two\n");
    let out = measured_run(&repo, "my file.rs", &base, &[(1, 1)], &[(1, 0)]);
    assert_exit!("the run with a name git still marks", 2, &out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert_contains!(
        "what the run printed as errors",
        "the diff header --- a/my file.rs\t ends in a tab, git's mark of a name with a space",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn waits_coverage_diff_ignores_a_changed_non_rust_file_with_a_space() {
    let repo = Repo::init();
    repo.commit(
        &[("crates/x.rs", "one\ntwo\n"), ("my doc.md", "base\n")],
        "base",
    );
    let base = repo.head();
    let base_short = head_short(&repo);
    repo.commit(
        &[
            ("crates/x.rs", "one\nchanged\n"),
            ("my doc.md", "changed\n"),
        ],
        "change",
    );
    let base_dir = measured_rust(&repo, "crates/x.rs", &[(1, 1), (2, 1)], &[(1, 1), (2, 0)]);
    let out = coverage_diff_in(repo.path(), base_dir.path(), &base);
    assert_lines_report(&out, &base_short);
}

/// The base checkout for `path` measured with `base_lines` on the
/// base and `branch_lines` on `repo`, in `rust.lcov`.
#[track_caller]
fn measured_rust(
    repo: &Repo,
    path: &str,
    base_lines: &[(usize, u64)],
    branch_lines: &[(usize, u64)],
) -> Repo {
    measured_out(
        repo,
        "rust.lcov",
        &[(path, base_lines)],
        &[(path, branch_lines)],
    )
}

/// The short hash of HEAD, as `rev-parse --short HEAD` prints it,
/// trimmed.
#[track_caller]
fn head_short(repo: &Repo) -> String {
    let out = repo.git(&["rev-parse", "--short", "HEAD"]);
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A repo where `path` changed from `before` to `after`, with
/// `base` the commit before the change and `base_short` its short
/// name.
#[track_caller]
fn changed_repo(path: &str, before: &str, after: &str) -> (Repo, String, String) {
    let repo = Repo::init();
    repo.commit(&[(path, before)], "base");
    let base = repo.head();
    let base_short = head_short(&repo);
    repo.commit(&[(path, after)], "change");
    (repo, base, base_short)
}

/// Measure `path` on both sides of `repo` and run `coverage-diff`
/// against `base`.
#[track_caller]
fn measured_run(
    repo: &Repo,
    path: &str,
    base: &str,
    base_lines: &[(usize, u64)],
    branch_lines: &[(usize, u64)],
) -> Output {
    let base_dir = measured_out(
        repo,
        "rust.lcov",
        &[(path, base_lines)],
        &[(path, branch_lines)],
    );
    coverage_diff_in(repo.path(), base_dir.path(), base)
}

/// The report a change to line 2 of `crates/x.rs` gives, for the
/// base `base_short`, with no Haskell report on either side.
fn lines_report(base_short: &str) -> String {
    format!(
        "== Rust lines whose coverage differs between {base_short} and this branch\nA line counts when any code on it ran, as llvm-cov counts it, so a total above can move with no line listed.\nIn this pull request's diff, not covered (1):\n  crates/x.rs: 2\nOutside this pull request's diff, covered on the base only (0):\n  (none)\nOutside this pull request's diff, covered on the branch only (0):\n  (none)\nThe per-line comparison cannot run: the base side has no coverage/haskell.lcov.\n"
    )
}

/// Assert `out` is the lines report for `base_short`.
#[track_caller]
fn assert_lines_report(out: &Output, base_short: &str) {
    assert_exit!("the coverage-diff run", 0, out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        lines_report(base_short)
    );
}

/// Run `coverage-diff` in `dir` against the base checkout `base_dir`,
/// on the commit `base`.
#[track_caller]
fn coverage_diff_in(dir: &Path, base_dir: &Path, base: &str) -> Output {
    xtask_in(
        Some(dir),
        &["coverage-diff", base_dir.to_str().expect("utf-8"), base],
    )
}

#[test]
fn waits_coverage_diff_says_so_when_the_branch_has_no_lcov() {
    let repo = Repo::init();
    repo.commit(&[("crates/x.rs", "one\n")], "base");
    let base_dir = measured_base("rust.lcov");
    let out = coverage_diff_in(repo.path(), base_dir.path(), "master");
    assert_exit!("the run with no branch report", 0, &out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "The per-line comparison cannot run: this branch has no coverage/rust.lcov.\nThe per-line comparison cannot run: the base side has no coverage/haskell.lcov.\n"
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn waits_coverage_diff_fails_when_stdout_cannot_be_written() {
    let repo = Repo::init();
    repo.commit(&[("crates/x.rs", "one\n")], "base");
    let base_dir = measured_base("rust.lcov");
    // Point stdout at /dev/full, so writing the answer fails.
    let out = without_git_env(&mut Command::new("/bin/sh"))
        .arg("-c")
        .arg("exec \"$@\" >/dev/full")
        .arg("sh")
        .arg(env!("CARGO_BIN_EXE_xtask"))
        .arg("coverage-diff")
        .arg(base_dir.path().to_str().expect("utf-8"))
        .arg("master")
        .current_dir(repo.path())
        .output()
        .expect("xtask runs");
    assert_exit!("the run with stdout pointed at /dev/full", 2, &out);
    assert_contains!(
        "what the run printed as errors",
        "coverage-diff: could not run: ",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn waits_coverage_diff_fails_when_a_report_cannot_be_read() {
    let repo = Repo::init();
    repo.commit(&[("crates/x.rs", "one\n")], "base");
    let base_dir = measured_base("rust.lcov");
    std::fs::create_dir_all(repo.path().join("coverage/rust.lcov"))
        .expect("make the report a folder");
    let out = coverage_diff_in(repo.path(), base_dir.path(), "master");
    assert_exit!("the run with a report that is a folder", 2, &out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert_starts_with!(
        "what the run printed as errors",
        "coverage-diff: could not run: could not read ",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn waits_coverage_diff_says_so_when_a_report_is_malformed() {
    let repo = Repo::init();
    repo.commit(&[("crates/x.rs", "one\n")], "base");
    let base_dir = measured_base("rust.lcov");
    write_file(&repo.path().join("coverage/rust.lcov"), "DA:1,1\n");
    let out = coverage_diff_in(repo.path(), base_dir.path(), "master");
    assert_exit!("the run with a malformed branch report", 0, &out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "The per-line comparison cannot run: this branch's coverage/rust.lcov does not parse: line 1: DA: outside a file record.\nThe per-line comparison cannot run: the base side has no coverage/haskell.lcov.\n"
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn waits_coverage_diff_says_so_when_the_base_has_no_lcov() {
    let repo = Repo::init();
    repo.commit(&[("crates/x.rs", "one\n")], "base");
    write_file(&repo.path().join("coverage/rust.lcov"), "");
    let base_dir = tree(&[]);
    let out = coverage_diff_in(repo.path(), base_dir.path(), "master");
    assert_exit!("the run with no base report", 0, &out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "The per-line comparison cannot run: the base side has no coverage/rust.lcov.\nThe per-line comparison cannot run: the base side has no coverage/haskell.lcov.\n"
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn waits_coverage_diff_lists_both_languages() {
    let repo = Repo::init();
    repo.commit(
        &[
            ("crates/x.rs", "one\ntwo\n"),
            ("haskell/wmonad/Spike.hs", "one\ntwo\n"),
        ],
        "base",
    );
    let base = repo.head();
    let base_short = head_short(&repo);
    repo.commit(
        &[
            ("crates/x.rs", "one\nchanged\n"),
            ("haskell/wmonad/Spike.hs", "one\nchanged\n"),
        ],
        "change",
    );
    let base_dir = measured_rust(&repo, "crates/x.rs", &[(1, 1), (2, 1)], &[(1, 1), (2, 0)]);
    write_lcov(
        base_dir.path(),
        "haskell.lcov",
        &[("haskell/wmonad/Spike.hs", &[(1, 1), (2, 1)])],
    );
    write_lcov(
        repo.path(),
        "haskell.lcov",
        &[("haskell/wmonad/Spike.hs", &[(1, 1), (2, 0)])],
    );
    let out = coverage_diff_in(repo.path(), base_dir.path(), &base);
    assert_exit!("the run with both languages", 0, &out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!(
            "== Rust lines whose coverage differs between {base_short} and this branch\nA line counts when any code on it ran, as llvm-cov counts it, so a total above can move with no line listed.\nIn this pull request's diff, not covered (1):\n  crates/x.rs: 2\nOutside this pull request's diff, covered on the base only (0):\n  (none)\nOutside this pull request's diff, covered on the branch only (0):\n  (none)\n== Haskell lines whose coverage differs between {base_short} and this branch\nA line counts when any hpc box that starts on it ran, so an expressions total above can move with no line listed.\nIn this pull request's diff, not covered (1):\n  haskell/wmonad/Spike.hs: 2\nOutside this pull request's diff, covered on the base only (0):\n  (none)\nOutside this pull request's diff, covered on the branch only (0):\n  (none)\n"
        )
    );
}

#[test]
fn waits_coverage_diff_prints_haskell_when_the_rust_report_is_missing() {
    let repo = Repo::init();
    repo.commit(&[("haskell/wmonad/Spike.hs", "one\ntwo\n")], "base");
    let base = repo.head();
    repo.commit(&[("haskell/wmonad/Spike.hs", "one\nchanged\n")], "change");
    let base_dir = measured_out(
        &repo,
        "haskell.lcov",
        &[("haskell/wmonad/Spike.hs", &[(1, 1), (2, 1)])],
        &[("haskell/wmonad/Spike.hs", &[(1, 1), (2, 0)])],
    );
    let out = coverage_diff_in(repo.path(), base_dir.path(), &base);
    assert_exit!("the run with no Rust report", 0, &out);
    assert_contains!(
        "the run with no Rust report",
        "The per-line comparison cannot run: the base side has no coverage/rust.lcov.\n",
        &String::from_utf8_lossy(&out.stdout)
    );
    assert_contains!(
        "the run with no Rust report",
        "In this pull request's diff, not covered (1):\n  haskell/wmonad/Spike.hs: 2\n",
        &String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn waits_mutate_configs_runs_on_the_root_it_is_given() {
    let dir = tree(&[
        (".hlint.yaml", "# No entries.\n"),
        ("checks/hlint-core.yaml", "\n"),
        (
            "Cargo.toml",
            "[lints]\npedantic = { level = \"warn\", priority = -1 }\nnursery = { level = \"warn\", priority = -1 }\nunwrap_used = \"deny\"\n",
        ),
        (
            "deny.toml",
            "exclude-dev = true\ndeny = [{ crate = \"smithay\", wrappers = [\"wmonad-comp\"] }, { crate = \"wmonad-backend\", wrappers = [\"wmonad-compositor\"] }]\nallow = [\n  \"MIT\",               # Expat\n]\n",
        ),
        ("clippy.toml", "\n"),
        (".jscpd.json", "{}\n"),
        // Passes only while the workspace denies unwrap_used, so that mutant
        // dies; the two clippy groups and four deny.toml mutants survive.
        (
            "checks/test-checks",
            "grep -q 'unwrap_used = \"deny\"' ../Cargo.toml\n",
        ),
    ]);
    let out = xtask(&["mutate-configs", dir.path().to_str().expect("utf-8")]);
    assert_exit!("the run with mutants that survive", 1, &out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_contains!(
        "what the run printed as its report",
        "killed   Cargo.toml: unwrap_used allowed",
        &stdout
    );
    assert_ends_with!(
        "what the run printed as its report",
        "\n1 killed, 6 survived\n",
        &stdout
    );
}

#[test]
fn waits_banned_call_locations_reads_the_whole_tree() {
    let repo = Repo::init();
    let dir = repo.path();
    write_file(
        &dir.join("clippy.toml"),
        "disallowed-methods = [\n    { path = \"std::io::stdout\", reason = \"console output: r\" },\n]\n",
    );
    write_file(
        &dir.join("checks/banned-call-locations.toml"),
        "[[ban]]\nname = \"console output\"\nfiles = [\n    { path = \"crates/a/src/console.rs\", reason = \"the console module\" },\n]\n",
    );
    let exception = hide(
        "#[expect({lint}, reason = \"console output: r\")]\nfn f() {}\n",
        &[("lint", "clippy::disallowed_m\u{65}thods")],
    );
    write_file(&dir.join("crates/a/src/console.rs"), &exception);
    let run = || xtask_in(Some(dir), &["check", "banned-call-locations"]);
    assert_exit!("the run with the exception in a listed file", 0, &run());
    write_file(&dir.join("crates/a/src/main.rs"), &exception);
    let refused = run();
    assert_exit!("the run with the exception in another module", 1, &refused);
    assert_starts_with!(
        "what the run printed as errors",
        "banned-call-locations: crates/a/src/main.rs:1: crates/a/src/main.rs makes an exception for the console output ban",
        &String::from_utf8_lossy(&refused.stderr)
    );
    // A listed file that loses its exception is stale, even though
    // this run staged only the other file: the check reads the tree.
    write_file(&dir.join("crates/a/src/console.rs"), "fn f() {}\n");
    write_file(&dir.join("crates/a/src/main.rs"), "fn f() {}\n");
    let stale = run();
    assert_exit!(
        "the run with a listed file that lost its exception",
        1,
        &stale
    );
    assert_contains!(
        "what the run printed as errors",
        "checks/banned-call-locations.toml:4: crates/a/src/console.rs is listed for the console output ban",
        &String::from_utf8_lossy(&stale.stderr)
    );
}

#[test]
fn waits_check_runs_every_check_and_goes_on_after_one_cannot_run() {
    // A page with two problems, and no budgets file or rule files, so
    // property-caps and the Tree checks cannot run.
    let repo = Repo::init();
    write_file(&repo.path().join("docs/a.md"), "A \u{2014} b; c.\n");
    let out = xtask_in(Some(repo.path()), &["check"]);
    assert_exit!("the run with refusals and checks that cannot run", 3, &out);
    let text = String::from_utf8_lossy(&out.stderr);
    assert_contains!(
        "what the run printed as errors",
        "\nRefused: prose, no-em-dash, hooks-file. Could not run: ",
        &text
    );
    assert_contains!(
        "the checks that could not run",
        "property-caps, banned-call-locations, agent-files",
        &text
    );
}

#[test]
fn check_runs_one_check_as_a_mode_on_the_files_given() {
    let dir = tree(&[("a.md", "A \u{2014} b; c.\n")]);
    let out = xtask_in(Some(dir.path()), &["check", "no-em-dash", "a.md"]);
    assert_exit!("the run of one check", 1, &out);
    assert_ends_with!(
        "what the run printed as errors",
        "\nRefused: no-em-dash.\n",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn check_write_hooks_writes_the_hooks_file() {
    let dir = tree(&[]);
    let out = xtask_in(Some(dir.path()), &["check", "--write-hooks"]);
    assert_exit!("the hooks file's write", 0, &out);
    let written = std::fs::read_to_string(dir.path().join("nix/checks.json")).expect("the file");
    assert_contains!(
        "the hooks file",
        "\"name\": \"no-em-dash\",\n    \"description\": \"no em-dashes in Markdown\",",
        &written
    );
}

#[test]
fn waits_check_outside_a_repository_says_so_once() {
    let dir = tree(&[("a.md", "Fine.\n")]);
    let out = xtask_in(Some(dir.path()), &["check"]);
    assert_exit!("the run outside a repository", 2, &out);
    let text = String::from_utf8_lossy(&out.stderr);
    assert_eq!(text.matches("could not list").count(), 1, "{text}");
}

#[test]
fn a_command_line_xtask_cannot_parse_exits_64() {
    assert_exit!("an unknown task", 64, &xtask(&["no-such-task"]));
    assert_exit!("no task", 64, &xtask(&[]));
    // A check runs only under `check`: its name alone is no task.
    assert_exit!("a check named as a task", 64, &xtask(&["no-em-dash"]));
    assert_exit!("an unknown check", 64, &xtask(&["check", "no-such-check"]));
    let help = xtask(&["check", "--help"]);
    assert_exit!("a task's help", 0, &help);
    assert_starts_with!(
        "the help on stdout",
        "Run the repository's checks",
        &String::from_utf8_lossy(&help.stdout)
    );
    assert_starts_with!(
        "the refusal of an unknown check on stderr",
        "error: unrecognized subcommand 'no-such-check'",
        &String::from_utf8_lossy(&xtask(&["check", "no-such-check"]).stderr)
    );
}

#[test]
fn waits_check_gives_a_branch_check_its_base() {
    let repo = branch(
        &[("protocol/versions.lock", "1.0 fnv1a64:0000000000000001\n")],
        &[("protocol/versions.lock", "1.0 fnv1a64:0000000000000009\n")],
    );
    let out = xtask_in(
        Some(repo.path()),
        &["check", "versions-lock", "--base", "master"],
    );
    assert_exit!("the run against the base before the edit", 1, &out);
    // Positive control: against itself the branch changes nothing.
    let same = xtask_in(
        Some(repo.path()),
        &["check", "--base", "topic", "versions-lock"],
    );
    assert_exit!("the run against the branch itself", 0, &same);
}

#[test]
fn waits_frozen_vectors_checks_the_branch_in_the_current_folder() {
    let repo = branch(
        &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
        &[("protocol/vectors/1.0/session/Hello.cbor", "edited\n")],
    );
    let out = xtask_in(
        Some(repo.path()),
        &["check", "frozen-vectors", "--base", "master"],
    );
    assert_exit!("the run against the base before the edit", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "frozen-vectors: protocol/vectors/1.0/session/Hello.cbor: this vector changed.",
        &String::from_utf8_lossy(&out.stderr)
    );
    // Positive control: against itself the branch changes nothing.
    let same = xtask_in(
        Some(repo.path()),
        &["check", "--base", "topic", "frozen-vectors"],
    );
    assert_exit!("the run against the branch itself", 0, &same);
}

#[test]
fn waits_branch_only_runs_only_the_branch_checks() {
    // A Files check refuses this branch, but no Branch check does: the
    // versions lock stays as the base has it, and no vector changes.
    let repo = branch(
        &[("protocol/versions.lock", "1.0 fnv1a64:0000000000000001\n")],
        &[("docs/a.md", "A \u{2014} b.\n")],
    );
    let files = xtask_in(Some(repo.path()), &["check", "no-em-dash", "docs/a.md"]);
    assert_exit!("the Files check on the em-dash", 1, &files);
    assert_exit!(
        "the branch-only run on a branch only a Files check refuses",
        0,
        &xtask_in(
            Some(repo.path()),
            &["check", "--base", "master", "--branch-only"],
        )
    );
    // A Branch check refuses this branch, so --branch-only refuses too.
    let refusing = branch(
        &[("protocol/versions.lock", "1.0 fnv1a64:0000000000000001\n")],
        &[("protocol/versions.lock", "1.0 fnv1a64:0000000000000009\n")],
    );
    let refused = xtask_in(
        Some(refusing.path()),
        &["check", "--base", "master", "--branch-only"],
    );
    assert_exit!(
        "the branch-only run on an edited versions lock",
        1,
        &refused
    );
    assert_contains!(
        "what the branch-only run printed as errors",
        "versions-lock: protocol/versions.lock: the line `1.0 fnv1a64:0000000000000001` changed or went.",
        &String::from_utf8_lossy(&refused.stderr)
    );
    // Positive control: against itself the branch changes nothing.
    assert_exit!(
        "the branch-only run against the branch itself",
        0,
        &xtask_in(
            Some(refusing.path()),
            &["check", "--base", "topic", "--branch-only"],
        )
    );
}

#[test]
fn waits_branch_only_without_a_base_is_refused() {
    let repo = Repo::init();
    repo.commit(&[("README.md", "base\n")], "base");
    let out = xtask_in(Some(repo.path()), &["check", "--branch-only"]);
    assert_exit!("the branch-only run with no base", 2, &out);
    assert_contains!(
        "what the run printed as errors",
        "--branch-only needs a --base",
        &String::from_utf8_lossy(&out.stderr)
    );
    // Positive control: with a base, the same run passes.
    assert_exit!(
        "the branch-only run with a base",
        0,
        &xtask_in(
            Some(repo.path()),
            &["check", "--base", "master", "--branch-only"],
        )
    );
}

#[test]
fn waits_coverage_diff_help_names_both_languages() {
    let help = xtask(&["coverage-diff", "--help"]);
    assert_exit!("the coverage-diff help", 0, &help);
    let text = String::from_utf8_lossy(&help.stdout);
    assert_contains!("the help", "Rust", &text);
    assert_contains!("the help", "Haskell", &text);
    assert_not_contains!("the help", "Print the Rust lines", &text);
}

#[test]
fn waits_hpc_lcov_writes_the_report_under_the_root() {
    let dir = tree(&[
        (
            "tix.tix",
            "Tix [TixModule \"spike-0.1-inplace/Spike\" 1591522553 8 [0,0,0,0,1,1,1,1]]",
        ),
        (
            "mix/spike-0.1-inplace/Spike.mix",
            "Mix \"src/Spike.hs\" 2027-01-02 05:08:31.052372045 UTC 1591522553 8 [(8:3-8:3,ExpBox False),(8:7-8:7,ExpBox False),(8:3-8:7,ExpBox False),(7:1-8:7,TopLevelBox [\"unused\"]),(4:10-4:10,ExpBox False),(4:14-4:14,ExpBox False),(4:10-4:14,ExpBox False),(4:1-4:14,TopLevelBox [\"used\"])]",
        ),
    ]);
    let out = hpc_lcov_in(&dir);
    assert_exit!("the hpc-lcov run", 0, &out);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("coverage/haskell.lcov")).expect("the report"),
        format!(
            "SF:{}/haskell/wmonad/src/Spike.hs\nDA:4,1\nDA:7,0\nDA:8,0\nLF:3\nLH:1\nend_of_record\n",
            dir.path().display()
        )
    );
}

#[test]
fn waits_hpc_lcov_fails_on_a_missing_mix_and_writes_nothing() {
    let dir = tree(&[(
        "tix.tix",
        "Tix [TixModule \"spike-0.1-inplace/Spike\" 1591522553 1 [1]]",
    )]);
    let out = hpc_lcov_in(&dir);
    assert_exit!("the hpc-lcov run with no mix", 2, &out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert_contains!(
        "what the run printed as errors",
        "hpc-lcov: could not run: module spike-0.1-inplace/Spike has no mix file",
        &String::from_utf8_lossy(&out.stderr)
    );
    assert!(!dir.path().join("coverage/haskell.lcov").exists());
}

/// Run `hpc-lcov` in `dir` on its `tix.tix` with the `mix` hpcdir,
/// writing `coverage/haskell.lcov`.
#[track_caller]
fn hpc_lcov_in(dir: &tempfile::TempDir) -> Output {
    xtask_in(
        Some(dir.path()),
        &[
            "hpc-lcov",
            dir.path().to_str().expect("utf-8"),
            "tix.tix",
            "coverage/haskell.lcov",
            "--hpcdir",
            "mix",
        ],
    )
}

#[test]
fn waits_check_gives_a_message_check_its_file() {
    let repo = Repo::init();
    write_file(&repo.path().join("good.txt"), "Fix The Crash\n\nWhy.\n");
    write_file(&repo.path().join("bad.txt"), "fix the crash.\n\nWhy.\n");
    let bad = xtask_in(Some(repo.path()), &["check", "commit-msg", "bad.txt"]);
    assert_exit!("the run on a message with a full stop", 1, &bad);
    let good = xtask_in(Some(repo.path()), &["check", "commit-msg", "good.txt"]);
    assert_exit!("the run on a good message", 0, &good);
}
