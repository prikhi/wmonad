//! The per-check tests and the registry runner's tests.

use std::path::Path;
use std::process::{Command, Output};

use crate::support::{Repo, branch, hide, tree, without_git_env, write_file};
use crate::{xtask, xtask_in};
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
    write_file(&dir.join(".git/MERGE_HEAD"), &repo.head());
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
fn waits_check_gives_a_message_check_its_file() {
    let repo = Repo::init();
    write_file(&repo.path().join("good.txt"), "Fix The Crash\n\nWhy.\n");
    write_file(&repo.path().join("bad.txt"), "fix the crash.\n\nWhy.\n");
    let bad = xtask_in(Some(repo.path()), &["check", "commit-msg", "bad.txt"]);
    assert_exit!("the run on a message with a full stop", 1, &bad);
    let good = xtask_in(Some(repo.path()), &["check", "commit-msg", "good.txt"]);
    assert_exit!("the run on a good message", 0, &good);
}
