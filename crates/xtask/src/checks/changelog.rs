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
const USER_FACING: [&str; 4] = [
    "haskell/wmonad/src/",
    "haskell/wmonad/app/",
    "protocol/",
    "examples/",
];
/// Files in `changelog.d/` that are no fragment.
const NOT_FRAGMENTS: [&str; 3] = ["README.md", "template.jinja", ".markdownlint.jsonc"];

/// A branch that changes what users see and adds no fragment.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NoFragment {
    /// The user-facing paths it changes.
    pub(crate) visible: Vec<String>,
}

impl Refusal for NoFragment {
    const CHECK: &'static str = "changelog";

    fn what(&self) -> String {
        let shown: Vec<&str> = self.visible.iter().take(3).map(String::as_str).collect();
        let more = if self.visible.len() > 3 {
            " and more"
        } else {
            ""
        };
        format!(
            "this branch changes what users see ({}{more}) but adds no changelog fragment.",
            shown.join(", ")
        )
    }

    fn fix(&self) -> String {
        "Add one with `towncrier create <issue>.<type>.md --content '...'`; changelog.d/README.md says how.".to_owned()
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
pub(crate) fn run(dir: &Path, base: &str) -> Result<Vec<NoFragment>, ChangelogError> {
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
    let fragment = added.split_whitespace().any(|p| {
        p.strip_prefix("changelog.d/")
            .is_some_and(|rest| !NOT_FRAGMENTS.contains(&rest))
    });
    Ok(if visible.is_empty() || fragment {
        Vec::new()
    } else {
        vec![NoFragment { visible }]
    })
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
    /// topic branch that adds `paths`.
    fn branch(paths: &[&str]) -> tempfile::TempDir {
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
        for path in paths {
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "x\n").unwrap();
        }
        run(&["add", "-A"]);
        run(&[&commit[..], &["change"]].concat());
        dir
    }

    fn refusals(paths: &[&str]) -> Vec<NoFragment> {
        run(branch(paths).path(), "master").unwrap()
    }

    #[test]
    fn waits_an_internal_change_passes() {
        assert_eq!(refusals(&["crates/wmonad-comp/src/lib.rs"]), []);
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
            "protocol/wmonad.kdl",
            "examples/minimal/Config.hs",
        ] {
            assert_eq!(
                refusals(&[path]),
                [NoFragment {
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
