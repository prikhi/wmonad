//! `changelog`: a change that users can see adds a changelog fragment
//! (`docs/agents/commits-and-prs.md`, "Changelog fragments").
//!
//! Refuses a branch that changes a user-facing path but adds no fragment
//! under `changelog.d/`. Other paths are exempt.

use std::path::Path;

use thiserror::Error;

use crate::files;
use crate::refusal::Refusal;

/// Paths whose changes users see. The docs site joins this list when it
/// exists.
const USER_FACING: [&str; 5] = [
    "haskell/wmonad/src/",
    "haskell/wmonad/app/",
    "haskell/wmonad/cli/",
    "protocol/",
    "examples/",
];
/// The end of an internal fragment's name.
const INTERNAL: &str = ".internal.md";
/// Files in `changelog.d/` that are no fragment.
const NOT_FRAGMENTS: [&str; 3] = ["README.md", "template.jinja", ".markdownlint.jsonc"];

/// What `changelog` refuses.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Changelog {
    /// A branch that changes what users see and adds no fragment.
    NoFragment {
        /// The user-facing paths it changes.
        visible: Vec<String>,
    },
    /// An `internal` fragment that does not say why users see nothing.
    NoReason {
        /// The fragment, from the repository root.
        fragment: String,
    },
}

impl Refusal for Changelog {
    const CHECK: &'static str = "changelog";

    fn place(&self) -> String {
        match self {
            Self::NoFragment { .. } => String::new(),
            Self::NoReason { fragment } => fragment.clone(),
        }
    }

    fn what(&self) -> String {
        match self {
            Self::NoFragment { visible } => {
                let shown: Vec<&str> = visible.iter().take(3).map(String::as_str).collect();
                let more = if visible.len() > 3 { " and more" } else { "" };
                format!(
                    "this branch changes what users see ({}{more}) but adds no changelog fragment.",
                    shown.join(", ")
                )
            }
            Self::NoReason { .. } => {
                "this internal fragment does not say why users see no change.".to_owned()
            }
        }
    }

    fn fix(&self) -> String {
        match self {
            Self::NoFragment { .. } => "Add one with `towncrier create <issue>.<type>.md --content '...'`; changelog.d/README.md says how.".to_owned(),
            Self::NoReason { .. } => "Write what changed and why users cannot see it; changelog.d/README.md says how.".to_owned(),
        }
    }
}

/// Git could not compare the branch with its base.
#[derive(Debug, Error)]
#[error("git {args} failed: {reason}")]
pub(crate) struct ChangelogError {
    /// The git arguments.
    args: String,
    /// What git said, or why it could not run.
    reason: String,
}

/// Check the branch checked out in `dir` against `base`, the branch it
/// merges into, such as `origin/master`.
///
/// # Errors
///
/// Fails when git cannot find the merge base or list the changes.
pub(crate) fn run(dir: &Path, base: &str) -> Result<Vec<Changelog>, ChangelogError> {
    let merge_base = git(dir, &["merge-base", base, "HEAD"])?;
    let merge_base = merge_base.trim();
    let changed = git(dir, &["diff", "--name-only", merge_base, "HEAD"])?;
    let added = git(
        dir,
        &["diff", "--name-only", "--diff-filter=A", merge_base, "HEAD"],
    )?;
    let visible: Vec<String> = changed
        .split_whitespace()
        .filter(|p| USER_FACING.iter().any(|prefix| p.starts_with(prefix)))
        .map(str::to_owned)
        .collect();
    let fragments: Vec<&str> = added
        .split_whitespace()
        .filter(|p| {
            p.strip_prefix("changelog.d/")
                .is_some_and(|rest| !NOT_FRAGMENTS.contains(&rest))
        })
        .collect();
    let mut refusals = Vec::new();
    for fragment in fragments.iter().filter(|p| p.ends_with(INTERNAL)) {
        let text = git(dir, &["show", &format!("HEAD:{fragment}")])?;
        if !has_reason(&text) {
            refusals.push(Changelog::NoReason {
                fragment: (*fragment).to_owned(),
            });
        }
    }
    if !visible.is_empty() && fragments.is_empty() {
        refusals.push(Changelog::NoFragment { visible });
    }
    Ok(refusals)
}

/// The fewest words an internal fragment's reason has. Reviewers judge
/// whether it is a real reason; this only refuses a missing one.
const REASON_WORDS: usize = 5;

/// Whether a fragment's `text` gives a reason: at least `REASON_WORDS`
/// words with a letter in them.
fn has_reason(text: &str) -> bool {
    text.split_whitespace()
        .filter(|word| word.chars().any(char::is_alphabetic))
        .count()
        >= REASON_WORDS
}

/// Run git with `args` in `dir`, and return what it printed.
fn git(dir: &Path, args: &[&str]) -> Result<String, ChangelogError> {
    let error = |reason: String| ChangelogError {
        args: args.join(" "),
        reason,
    };
    let out = files::git(dir)
        .args(args)
        .output()
        .map_err(|e| error(e.to_string()))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(error(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::refusal::report;

    /// A repository with a base commit on master and one commit on a
    /// topic branch that adds `paths`, each holding `x`.
    fn branch(paths: &[&str]) -> tempfile::TempDir {
        let files: Vec<(&str, &str)> = paths.iter().map(|p| (*p, "x\n")).collect();
        branch_with(&files)
    }

    /// As `branch`, with each file's text given.
    fn branch_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            let out = files::git(dir.path()).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let commit = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
        ];
        run(&["init", "-q", "-b", "master"]);
        fs::write(dir.path().join("README.md"), "base\n").unwrap();
        run(&["add", "-A"]);
        run(&[&commit[..], &["base"]].concat());
        run(&["checkout", "-q", "-b", "topic"]);
        for (path, text) in files {
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        run(&["add", "-A"]);
        run(&[&commit[..], &["change"]].concat());
        dir
    }

    fn refusals(paths: &[&str]) -> Vec<Changelog> {
        run(branch(paths).path(), "master").unwrap()
    }

    #[test]
    fn waits_an_internal_change_passes() {
        assert_eq!(refusals(&["crates/wmonad-comp/src/lib.rs"]), []);
        // The runtime, which configs link, is internal.
        assert_eq!(
            refusals(&["haskell/wmonad/runtime/WMonad/Runtime/Socket.hs"]),
            []
        );
    }

    #[test]
    fn waits_a_public_module_with_a_fragment_passes() {
        assert_eq!(
            refusals(&["haskell/wmonad/src/WMonad.hs", "changelog.d/42.feature.md"]),
            []
        );
    }

    #[test]
    fn waits_each_user_facing_path_needs_a_fragment() {
        for path in [
            "haskell/wmonad/src/WMonad.hs",
            "haskell/wmonad/app/Main.hs",
            "haskell/wmonad/cli/WMonad/Cli.hs",
            "protocol/wmonad.kdl",
            "examples/minimal/Config.hs",
        ] {
            assert_eq!(
                refusals(&[path]),
                [Changelog::NoFragment {
                    visible: vec![path.to_owned()]
                }],
                "{path}"
            );
        }
    }

    #[test]
    fn waits_the_fragment_readme_is_no_fragment() {
        // Named here, not read from NOT_FRAGMENTS, so a change to it shows.
        for not_fragment in ["README.md", "template.jinja", ".markdownlint.jsonc"] {
            let added = format!("changelog.d/{not_fragment}");
            assert_eq!(
                refusals(&["haskell/wmonad/src/WMonad.hs", &added]).len(),
                1,
                "{added}"
            );
        }
    }

    #[test]
    fn waits_the_report_names_three_paths_and_more() {
        let found = refusals(&["examples/a", "examples/b", "examples/c", "examples/d"]);
        assert_eq!(
            report(&found),
            "\nchangelog: this branch changes what users see (examples/a, examples/b, examples/c and more) but adds no changelog fragment.\n    Add one with `towncrier create <issue>.<type>.md --content '...'`; changelog.d/README.md says how."
        );
        let three = refusals(&["examples/a", "examples/b", "examples/c"]);
        assert!(report(&three).contains("(examples/a, examples/b, examples/c) but"));
    }

    #[test]
    fn waits_an_internal_fragment_with_a_reason_passes() {
        let dir = branch_with(&[
            ("haskell/wmonad/app/Main.hs", "x\n"),
            (
                "changelog.d/+output.internal.md",
                "Output moves to one module; the text is the same.\n",
            ),
        ]);
        assert_eq!(run(dir.path(), "master").unwrap(), []);
    }

    #[test]
    fn waits_an_internal_fragment_without_a_reason_is_refused() {
        for empty in [
            "",
            "\n",
            "  \n\t\n",
            "- 1 2 3 4 5\n",
            "- 1.\n",
            "x\n",
            "One two three four.\n",
        ] {
            let dir = branch_with(&[
                ("haskell/wmonad/app/Main.hs", "x\n"),
                ("changelog.d/+output.internal.md", empty),
            ]);
            assert_eq!(
                run(dir.path(), "master").unwrap(),
                [Changelog::NoReason {
                    fragment: "changelog.d/+output.internal.md".to_owned()
                }],
                "{empty:?}"
            );
        }
    }

    #[test]
    fn waits_five_words_are_a_reason() {
        let dir = branch_with(&[
            ("haskell/wmonad/app/Main.hs", "x\n"),
            (
                "changelog.d/+output.internal.md",
                "One two three four five.\n",
            ),
        ]);
        assert_eq!(run(dir.path(), "master").unwrap(), []);
    }

    #[test]
    fn waits_the_committed_fragment_is_read_not_the_working_copy() {
        let dir = branch_with(&[
            ("haskell/wmonad/app/Main.hs", "x\n"),
            ("changelog.d/+output.internal.md", "\n"),
        ]);
        fs::write(
            dir.path().join("changelog.d/+output.internal.md"),
            "A reason written but never committed here.\n",
        )
        .unwrap();
        assert_eq!(run(dir.path(), "master").unwrap().len(), 1);
    }

    #[test]
    fn waits_each_internal_fragment_needs_its_own_reason() {
        let dir = branch_with(&[
            (
                "changelog.d/+a.internal.md",
                "Output moves to one module; nothing changes.\n",
            ),
            ("changelog.d/+b.internal.md", "\n"),
        ]);
        assert_eq!(
            run(dir.path(), "master").unwrap(),
            [Changelog::NoReason {
                fragment: "changelog.d/+b.internal.md".to_owned()
            }]
        );
    }

    #[test]
    fn waits_only_internal_fragments_need_a_reason() {
        let dir = branch_with(&[
            ("haskell/wmonad/app/Main.hs", "x\n"),
            ("changelog.d/42.feature.md", "\n"),
        ]);
        assert_eq!(run(dir.path(), "master").unwrap(), []);
    }

    #[test]
    fn the_no_reason_report_names_the_fragment() {
        let found = [Changelog::NoReason {
            fragment: "changelog.d/+output.internal.md".to_owned(),
        }];
        assert_eq!(
            report(&found),
            "\nchangelog: changelog.d/+output.internal.md: this internal fragment does not say why users see no change.\n    Write what changed and why users cannot see it; changelog.d/README.md says how."
        );
    }

    #[test]
    fn waits_an_unknown_base_is_an_error() {
        let dir = branch(&["README.md"]);
        let err = run(dir.path(), "no-such-branch").unwrap_err();
        assert!(
            err.to_string()
                .starts_with("git merge-base no-such-branch HEAD failed"),
            "{err}"
        );
    }
}
