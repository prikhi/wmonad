//! The `changed-tests` and `coverage-diff` tasks' tests.

use std::path::Path;
use std::process::{Command, Output};

use crate::support::{
    Repo, measured_base, measured_out, tree, without_git_env, write_file, write_lcov,
};
use crate::{xtask, xtask_in};
use test_assert::{assert_contains, assert_exit, assert_not_contains, assert_starts_with};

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
fn waits_coverage_diff_help_names_both_languages() {
    let help = xtask(&["coverage-diff", "--help"]);
    assert_exit!("the coverage-diff help", 0, &help);
    let text = String::from_utf8_lossy(&help.stdout);
    assert_contains!("the help", "Rust", &text);
    assert_contains!("the help", "Haskell", &text);
    assert_not_contains!("the help", "Print the Rust lines", &text);
}
