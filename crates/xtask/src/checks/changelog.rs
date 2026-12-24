//! `changelog`: a change that users can see adds a changelog fragment
//! (`docs/agents/commits-and-prs.md`, "Changelog fragments").
//!
//! Refuses a branch that changes a user-facing path but adds no fragment
//! under `changelog.d/`. Other paths are exempt.

use std::path::Path;

use check_engine::{Place, Refusal};
use thiserror::Error;

use crate::command;
use crate::files;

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

impl From<Changelog> for Refusal {
    fn from(found: Changelog) -> Self {
        let place = match &found {
            Changelog::NoFragment { .. } => Place::Nowhere,
            Changelog::NoReason { fragment } => Place::File(fragment.into()),
        };
        Self::new(place, found.what(), found.fix())
    }
}

impl Changelog {
    /// What is wrong, as a sentence.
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

    /// How to fix it, as a sentence.
    const fn fix(&self) -> &'static str {
        match self {
            Self::NoFragment { .. } => {
                "Add one with `towncrier create <issue>.<type>.md --content '...'`; changelog.d/README.md says how."
            }
            Self::NoReason { .. } => {
                "Write what changed and why users cannot see it; changelog.d/README.md says how."
            }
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
    command::stdout(files::git(dir).args(args)).map_err(|e| ChangelogError {
        args: args.join(" "),
        reason: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_err, assert_len, assert_starts_with, hint};

    use std::path::PathBuf;

    use super::*;
    use crate::support::{Repo, write_file};

    /// A repository with a base commit on master and one commit on a
    /// topic branch that adds `paths`, each holding `x`.
    #[track_caller]
    fn branch(paths: &[&str]) -> Repo {
        let files: Vec<(&str, &str)> = paths.iter().map(|p| (*p, "x\n")).collect();
        branch_with(&files)
    }

    /// As `branch`, with each file's text given.
    #[track_caller]
    fn branch_with(files: &[(&str, &str)]) -> Repo {
        let repo = Repo::init();
        repo.commit(&[("README.md", "base\n")], "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        repo.commit(files, "change");
        repo
    }

    /// What the check refuses on a branch that adds `paths`.
    #[track_caller]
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
            assert_len(
                &hint!("the refusals of a branch that adds a module and").with(&added),
                1,
                &refusals(&["haskell/wmonad/src/WMonad.hs", &added]),
            );
        }
    }

    #[test]
    fn waits_the_report_names_three_paths_and_more() {
        let found = refusals(&["examples/a", "examples/b", "examples/c", "examples/d"]);
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::Nowhere,
                "this branch changes what users see (examples/a, examples/b, examples/c and more) but adds no changelog fragment.",
                "Add one with `towncrier create <issue>.<type>.md --content '...'`; changelog.d/README.md says how."
            )
        );
        let three = refusals(&["examples/a", "examples/b", "examples/c"]);
        assert_contains!(
            "what the refusal of a branch that changes three paths says",
            "(examples/a, examples/b, examples/c) but",
            &three[0].what()
        );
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
        write_file(
            &dir.path().join("changelog.d/+output.internal.md"),
            "A reason written but never committed here.\n",
        );
        assert_len!(
            "the refusals of a fragment whose reason is not committed",
            1,
            &run(dir.path(), "master").unwrap()
        );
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
        let found = Changelog::NoReason {
            fragment: "changelog.d/+output.internal.md".to_owned(),
        };
        assert_eq!(
            Refusal::from(found),
            Refusal::new(
                Place::File(PathBuf::from("changelog.d/+output.internal.md")),
                "this internal fragment does not say why users see no change.",
                "Write what changed and why users cannot see it; changelog.d/README.md says how."
            )
        );
    }

    #[test]
    fn waits_an_unknown_base_is_an_error() {
        let dir = branch(&["README.md"]);
        let err = assert_err!(
            "the run against a base that is not there",
            run(dir.path(), "no-such-branch")
        );
        assert_starts_with!(
            "the error's text",
            "git merge-base no-such-branch HEAD failed",
            &err.to_string()
        );
    }
}
