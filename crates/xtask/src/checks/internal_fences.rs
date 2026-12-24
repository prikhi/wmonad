//! `internal-fences`: fence every `X.Internal` tree in hlint
//! (`docs/agents/haskell.md`, "Code").
//!
//! An `X.Internal` module is imported only by `X` and `X`'s own modules.
//! hlint enforces that with one module restriction per tree in
//! `.hlint.yaml`. This check refuses a Haskell module under an `Internal`
//! tree that has no fence, a fence for a tree with no module, and a fence
//! in any other form.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use check_engine::{Place, Refusal};
use regex::Regex;

use crate::files::{self, ReadError};
use crate::regexes::pattern;

const HLINT: &str = ".hlint.yaml";
static MODULE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^module\s+([\w.]+)"));
/// The one form a fence takes, with the tree named four times; the four
/// names must be the same. hlint merges the `within` lists of every
/// restriction an import matches, so a looser fence would let in more.
static FENCE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^\s*- \{name: \[([\w.]+)\.Internal, ([\w.]+)\.Internal\.\*\*\], within: \[([\w.]+), ([\w.]+)\.\*\*\]\}\s*$",
    )
});

/// The fence line for the tree `X` of `X.Internal`.
fn fence_line(tree: &str) -> String {
    format!("    - {{name: [{tree}.Internal, {tree}.Internal.**], within: [{tree}, {tree}.**]}}")
}

/// An `Internal` tree and its fences out of step.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InternalFences {
    /// A line of `.hlint.yaml` names an `Internal` tree but is no fence.
    NotAFence {
        /// The line, from 1.
        line: usize,
        /// Its text, trimmed.
        text: String,
    },
    /// A tree has modules and no fence.
    NoFence {
        /// One of its modules' files, from the root.
        path: PathBuf,
        /// The tree, `X` of `X.Internal`.
        tree: String,
    },
    /// A fence names a tree with no module.
    NoModule {
        /// The tree.
        tree: String,
    },
}

impl From<InternalFences> for Refusal {
    fn from(found: InternalFences) -> Self {
        Self::new(found.place(), found.what(), found.fix())
    }
}

impl InternalFences {
    /// Where it is.
    fn place(&self) -> Place {
        match self {
            Self::NotAFence { line, .. } => Place::Line(PathBuf::from(HLINT), *line),
            Self::NoFence { path, .. } => Place::File(path.clone()),
            Self::NoModule { .. } => Place::File(PathBuf::from(HLINT)),
        }
    }

    /// What is wrong, as a sentence.
    fn what(&self) -> String {
        match self {
            Self::NotAFence { text, .. } => {
                format!("this line names an Internal tree but is not a fence: {text}")
            }
            Self::NoFence { tree, .. } => format!("{tree}.Internal has no fence in {HLINT}."),
            Self::NoModule { tree } => format!("the fence for {tree}.Internal fences no module."),
        }
    }

    /// How to fix it, with the line to write.
    fn fix(&self) -> String {
        match self {
            Self::NotAFence { .. } => format!(
                "Write each fence in exactly this form, with X the tree's parent module:\n{}",
                fence_line("X")
            ),
            Self::NoFence { tree, .. } => format!(
                "Add this line under `- modules:` in {HLINT}, and drop the `[]` there if the list was empty:\n{}",
                fence_line(tree)
            ),
            Self::NoModule { .. } => {
                "Remove the fence, since no module of that tree exists.".to_owned()
            }
        }
    }
}

/// Check the Haskell modules and `.hlint.yaml` under `root`.
///
/// # Errors
///
/// Fails when a module or `.hlint.yaml` cannot be read.
pub(crate) fn run(root: &Path) -> Result<Vec<InternalFences>, ReadError> {
    let trees = internal_trees(root)?;
    let Fences { fenced, odd } = fences(root)?;
    let mut refusals: Vec<InternalFences> = odd
        .into_iter()
        .map(|(line, text)| InternalFences::NotAFence { line, text })
        .collect();
    for (tree, path) in &trees {
        if !fenced.contains(tree) {
            refusals.push(InternalFences::NoFence {
                path: path.clone(),
                tree: tree.clone(),
            });
        }
    }
    for tree in fenced {
        if !trees.contains_key(&tree) {
            refusals.push(InternalFences::NoModule { tree });
        }
    }
    Ok(refusals)
}

/// Each `X` that has an `X.Internal` module, with the first file (by path)
/// that has it.
fn internal_trees(root: &Path) -> Result<BTreeMap<String, PathBuf>, ReadError> {
    let sources = files::under(root, Path::new("haskell"), "hs")?;
    let mut trees = BTreeMap::new();
    for path in sources {
        let text = files::read(&root.join(&path))?;
        let Some(name) = MODULE.captures(&text).and_then(|c| c.get(1)) else {
            continue;
        };
        let parts: Vec<&str> = name.as_str().split('.').collect();
        if let Some(at) = parts.iter().skip(1).position(|p| *p == "Internal") {
            let tree = parts.get(..=at).unwrap_or_default().join(".");
            trees.entry(tree).or_insert(path);
        }
    }
    Ok(trees)
}

/// What `.hlint.yaml` says about `Internal` trees.
struct Fences {
    /// The trees fenced in the one right form.
    fenced: BTreeSet<String>,
    /// Each other line that names an `Internal` tree: its number and its
    /// trimmed text.
    odd: Vec<(usize, String)>,
}

/// The fences in `.hlint.yaml` under `root`.
fn fences(root: &Path) -> Result<Fences, ReadError> {
    let path = root.join(HLINT);
    let text = if path.exists() {
        files::read(&path)?
    } else {
        String::new()
    };
    let mut fenced = BTreeSet::new();
    let mut odd = Vec::new();
    for (index, line) in files::splitlines(&text).into_iter().enumerate() {
        let tree = FENCE.captures(line).and_then(|c| {
            let names: Vec<&str> = (1..=4)
                .filter_map(|i| c.get(i))
                .map(|m| m.as_str())
                .collect();
            names
                .windows(2)
                .all(|w| w[0] == w[1])
                .then(|| names[0].to_owned())
        });
        if let Some(tree) = tree {
            fenced.insert(tree);
        } else if line.contains(".Internal") && !line.trim_start().starts_with('#') {
            odd.push((index + 1, line.trim().to_owned()));
        }
    }
    Ok(Fences { fenced, odd })
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_len, assert_some, assert_starts_with, assert_that, hint};

    use super::*;

    const NO_FENCES: &str = "- modules: []\n";
    const FENCED: &str = "- modules:\n    - {name: [WMonad.Core.Internal, WMonad.Core.Internal.**], within: [WMonad.Core, WMonad.Core.**]}\n";

    /// A tree with `.hlint.yaml` and one module file per name.
    #[track_caller]
    fn refusals(hlint: &str, modules: &[&str]) -> Vec<InternalFences> {
        let dir = crate::support::tree(&[(HLINT, hlint)]);
        for module in modules {
            let file = dir
                .path()
                .join("haskell")
                .join(format!("{}.hs", module.replace('.', "/")));
            crate::support::write_file(&file, &format!("module {module} () where\n"));
        }
        run(dir.path()).unwrap()
    }

    #[test]
    fn no_internal_module_and_no_fence_passes() {
        assert_eq!(refusals(NO_FENCES, &["WMonad.Core"]), []);
    }

    #[test]
    fn an_internal_module_with_its_fence_passes() {
        assert_eq!(
            refusals(FENCED, &["WMonad.Core", "WMonad.Core.Internal.Tile"]),
            []
        );
    }

    #[test]
    fn a_fence_named_in_a_comment_passes() {
        assert_eq!(
            refusals(
                "# - {name: [A.Internal]}\n- modules: []\n",
                &["WMonad.Core"]
            ),
            []
        );
    }

    #[test]
    fn an_internal_module_without_a_fence_is_refused() {
        let found = refusals(NO_FENCES, &["WMonad.Core.Internal.Tile"]);
        assert_eq!(
            found,
            [InternalFences::NoFence {
                path: PathBuf::from("haskell/WMonad/Core/Internal/Tile.hs"),
                tree: "WMonad.Core".to_owned()
            }]
        );
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::File(PathBuf::from("haskell/WMonad/Core/Internal/Tile.hs")),
                "WMonad.Core.Internal has no fence in .hlint.yaml.",
                "Add this line under `- modules:` in .hlint.yaml, and drop the `[]` there if the list was empty:\n    - {name: [WMonad.Core.Internal, WMonad.Core.Internal.**], within: [WMonad.Core, WMonad.Core.**]}"
            )
        );
    }

    #[test]
    fn the_internal_root_module_without_a_fence_is_refused() {
        let found = refusals(NO_FENCES, &["WMonad.Core.Internal"]);
        assert_len!("the refusals of an internal root with no fence", 1, &found);
        assert_eq!(
            found[0].what(),
            "WMonad.Core.Internal has no fence in .hlint.yaml."
        );
    }

    #[test]
    fn a_top_level_internal_module_is_no_tree() {
        assert_eq!(refusals(NO_FENCES, &["Internal.X"]), []);
    }

    #[test]
    fn a_fence_with_no_module_is_refused() {
        let found = refusals(FENCED, &["WMonad.Core"]);
        assert_eq!(
            found,
            [InternalFences::NoModule {
                tree: "WMonad.Core".to_owned()
            }]
        );
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::File(PathBuf::from(".hlint.yaml")),
                "the fence for WMonad.Core.Internal fences no module.",
                "Remove the fence, since no module of that tree exists."
            )
        );
    }

    #[test]
    fn a_fence_that_admits_more_is_refused() {
        let loose = "- modules:\n    - {name: [WMonad.Core.Internal, WMonad.Core.Internal.**], within: [WMonad.**]}\n";
        let found = refusals(loose, &["WMonad.Core.Internal.Tile"]);
        assert_len!("the refusals of a fence that admits more", 2, &found);
        assert_eq!(
            found[0].place(),
            Place::Line(PathBuf::from(".hlint.yaml"), 2)
        );
        assert_starts_with!(
            "what the first refusal says",
            "this line names an Internal tree but is not a fence: - {name:",
            &found[0].what()
        );
    }

    #[test]
    fn a_fence_naming_two_trees_is_refused() {
        for odd in [
            "    - {name: [A.Internal, B.Internal.**], within: [A, A.**]}\n",
            "    - {name: [A.Internal, A.Internal.**], within: [B, A.**]}\n",
            "    - {name: [A.Internal, A.Internal.**], within: [A, B.**]}\n",
        ] {
            let found = refusals(odd, &["A.Internal"]);
            assert_that(
                &hint!("the refusals of the fence").with(odd),
                &hint!("a line 1 that is not a fence among them"),
                &found,
                |found| {
                    found
                        .iter()
                        .any(|r| matches!(r, InternalFences::NotAFence { line: 1, .. }))
                },
            );
        }
    }

    #[test]
    fn the_first_file_of_a_tree_is_named() {
        let found = refusals(NO_FENCES, &["A.Internal.Z", "A.Internal.B"]);
        let first = assert_some!(
            "the first refusal of a tree of two files with no fence",
            found.first()
        );
        assert_eq!(
            first.place(),
            Place::File(PathBuf::from("haskell/A/Internal/B.hs"))
        );
    }

    #[test]
    fn no_hlint_file_fences_nothing() {
        let dir = crate::support::tree(&[]);
        assert_eq!(run(dir.path()).unwrap(), []);
    }
}
