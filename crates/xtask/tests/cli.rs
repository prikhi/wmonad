//! The `xtask` binary end to end: its exit codes and what it prints.

#![expect(
    clippy::expect_used,
    reason = "the helper is test code and should fail loudly"
)]

mod support;

use std::process::{Command, Output};

use std::path::Path;

use support::{Repo, executable, hide, tree, without_git_env, write_file};
use test_assert::{
    assert_contains, assert_ends_with, assert_exit, assert_not_contains, assert_starts_with,
};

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
    let page = dir.path().join("ok.md");
    let out = xtask(&["no-em-dash", page.to_str().expect("utf-8")]);
    assert_exit!("the run on a clean file", 0, &out);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn a_refusal_exits_1_and_prints_where_what_and_how() {
    let dir = tree(&[("dash.md", "A \u{2014} b.\n")]);
    let page = dir.path().join("dash.md");
    let path = page.to_str().expect("utf-8");
    let out = xtask(&["no-em-dash", path]);
    assert_exit!("the run on a file with the refused dash", 1, &out);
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
    assert_exit!("the run on a folder without the agent files", 2, &out);
    assert_starts_with!(
        "what the run printed as errors",
        "agent-files: could not read ",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn property_caps_prints_its_rules_line_after_the_refusals() {
    let dir = tree(&[
        ("budgets.toml", "[properties]\nmax-cases = 10\n"),
        ("props.rs", &hide("{w}(11)\n", &[("w", "with_c\u{61}ses")])),
    ]);
    let budgets = dir.path().join("budgets.toml");
    let props = dir.path().join("props.rs");
    let out = xtask(&[
        "property-caps",
        "--budgets",
        budgets.to_str().expect("utf-8"),
        props.to_str().expect("utf-8"),
    ]);
    assert_exit!("the run on a property over the limit", 1, &out);
    assert_ends_with!(
        "what the run printed as errors",
        ":1: a property sets 11 cases; the limit is 10.\n    Lower the count. Raise it for long runs from outside, with PROPTEST_CASES or --hedgehog-tests.\n\nRules: docs/agents/testing.md\n",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn property_caps_reads_its_budgets_from_the_working_directory() {
    let dir = tree(&[("props.rs", "fn f() {}\n")]);
    let run = || xtask_in(Some(dir.path()), &["property-caps", "props.rs"]);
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
    let test = dir.path().join("crates/x/tests/a.rs");
    let out = xtask(&["no-sleep", test.to_str().expect("utf-8")]);
    assert_exit!("the run on the test file it was given", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        ":1: a test calls sleep.",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn log_targets_runs_on_the_files_it_is_given() {
    let source = format!("fn f() {{ info!({}: \"a\", \"x\"); }}\n", "t\u{61}rget");
    let dir = tree(&[("crates/x/src/lib.rs", &source)]);
    let file = dir.path().join("crates/x/src/lib.rs");
    let out = xtask(&["log-targets", file.to_str().expect("utf-8")]);
    assert_exit!("the run on the source file it was given", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        ":1: a log target is written by hand.",
        &String::from_utf8_lossy(&out.stderr)
    );
    write_file(&file, "fn f() { info!(\"x\"); }\n");
    let clean = xtask(&["log-targets", file.to_str().expect("utf-8")]);
    assert_exit!("the run on the same file made clean", 0, &clean);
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
    assert_exit!("the run with the cargo it was given", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "wmonad-text depends on memchr, which has 3 `unsafe` items",
        &String::from_utf8_lossy(&out.stderr)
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
    assert_exit!("the run on the root it was given", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "the crate root lacks",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn adr_prints_its_advice_after_the_refusals() {
    let dir = tree(&[(
        "0001-a-decision.md",
        "# 1. A decision\n\n## Status\n\nMaybe\n",
    )]);
    let record = dir.path().join("0001-a-decision.md");
    let out = xtask(&["adr", record.to_str().expect("utf-8")]);
    assert_exit!("the run on a record with a bad status", 1, &out);
    let text = String::from_utf8_lossy(&out.stderr);
    assert_contains!(
        "what the run printed as errors",
        "it lacks the heading '## Context'.",
        &text
    );
    assert_ends_with!(
        "what the run printed as errors",
        "first line.\n\nAn ADR holds one decision with its evidence and the simplest alternative,\nargued at its strongest. The template and the rules for proposing,\naccepting and superseding an ADR are in docs/adr/README.md.\n\n",
        &text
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
    assert_exit!("the run on the root it was given", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "the core library is not private.",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn internal_fences_runs_on_the_root_it_is_given() {
    let dir = tree(&[("haskell/A/Internal/B.hs", "module A.Internal.B () where\n")]);
    let out = xtask(&["internal-fences", dir.path().to_str().expect("utf-8")]);
    assert_exit!("the run on the root it was given", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "A.Internal has no fence in .hlint.yaml.",
        &String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn waits_budget_passes_a_failing_commands_exit_code_on() {
    let dir = tree(&[("b.toml", "[tiers]\nquick = 60\n")]);
    let budgets = dir.path().join("b.toml");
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
    assert_exit!("the run of a command that exits with 7", 7, &failed);
    let passed = xtask(&["budget", "--budgets", budgets, "quick", "--", "true"]);
    assert_exit!("the run of a command that passes", 0, &passed);
    let unknown = xtask(&["budget", "--budgets", budgets, "slow", "--", "true"]);
    assert_exit!("the run for a tier without a budget", 1, &unknown);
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
    assert_exit!("the run in a repository with a numbered rule file", 1, &out);
    let text = String::from_utf8_lossy(&out.stderr);
    assert_starts_with!(
        "what the run printed as errors",
        "\nrule-history: docs/agents/a.md:1 holds an issue or pull request number.",
        &text
    );
    assert_not_contains!("what the run printed as errors", "notes.md", &text);
}

#[test]
fn prose_takes_the_root_then_the_files() {
    let dir = tree(&[
        ("docs/agents/r.md", "Do this; do that.\n"),
        ("README.md", "Fine.\n"),
    ]);
    let root = dir.path().to_str().expect("utf-8");
    let refused = xtask(&["prose", root, "docs/agents/r.md"]);
    assert_exit!("the run on a rule file with a semicolon", 1, &refused);
    let text = String::from_utf8_lossy(&refused.stderr);
    assert_starts_with!(
        "what the run printed as errors",
        "\nprose: docs/agents/r.md:1: a semicolon joins two sentences.",
        &text
    );
    assert_ends_with!(
        "what the run printed as errors",
        "1 problem(s). Rules: docs/agents/docs-style.md, \"Which standard applies\"\n\n",
        &text
    );
    assert_exit!(
        "the run on a clean file",
        0,
        &xtask(&["prose", root, "README.md"])
    );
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
    assert_exit!("the run with a compiler that refuses the file", 1, &out);
    assert_contains!(
        "what the run printed as errors",
        "docs/snippets/A.hs: this snippet file does not typecheck.\n\ntype error",
        &String::from_utf8_lossy(&out.stderr)
    );
    let missing = xtask(&["doc-snippets", "--ghc", "/no/such/ghc", root]);
    assert_exit!("the run with a compiler that is not there", 2, &missing);
}

/// `xtask commit-msg` on `message`, run in the repository `dir`.
#[track_caller]
fn commit_msg(dir: &Path, message: &str) -> Output {
    write_file(&dir.join("MSG"), message);
    xtask_in(Some(dir), &["commit-msg", "MSG"])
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
    let run = || xtask_in(Some(repo.path()), &["changelog", "master"]);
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
        "lint-settings-changed: could not list the changes since nope: ",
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
            "exclude-dev = true\ndeny = [{ crate = \"smithay\", wrappers = [\"wmonad-comp\"] }]\nallow = [\n  \"MIT\",               # Expat\n]\n",
        ),
        ("clippy.toml", "\n"),
        (".jscpd.json", "{}\n"),
        // Passes only while the workspace denies unwrap_used, so that mutant
        // dies; the two clippy groups and three deny.toml mutants survive.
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
        "\n1 killed, 5 survived\n",
        &stdout
    );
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
    assert_exit!("the run with the exception in a console module", 0, &run());
    write_file(&dir.join("crates/a/src/main.rs"), &exception);
    let refused = run();
    assert_exit!("the run with the exception in another module", 1, &refused);
    assert_starts_with!(
        "what the run printed as errors",
        "\nconsole-places: crates/a/src/main.rs:1: stdout or stderr",
        &String::from_utf8_lossy(&refused.stderr)
    );
}
