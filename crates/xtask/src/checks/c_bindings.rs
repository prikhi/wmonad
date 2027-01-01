//! `c-bindings`: only `wmonad-backend` brings C bindings into the build
//! (`docs/agents/rust.md`, "Rules").
//!
//! For each shipped crate but `wmonad-backend`, the check lists the
//! C-binding crates in that crate's own normal and build tree, with the
//! default features, on the host target only, as wmonad ships for Linux,
//! and refuses a binding `checks/c-bindings.toml` does not allow for
//! that crate. An allowed binding the tree no longer has is refused
//! too, so the data file stays true. A new path to a binding a crate
//! already lists is not refused: the set is per crate, not per path.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use check_engine::{Detail, Input, Place, Program, Refusal};
use thiserror::Error;

use crate::files::{self, ReadError};

/// The data file that holds the allowed bindings, from the root.
const ALLOW_FILE: &str = "checks/c-bindings.toml";
/// The one crate that may bring C bindings.
const BACKEND: &str = "wmonad-backend";
/// Workspace crates that never ship: the repository's tool and its check
/// engine, and the test support and the assertions that only tests depend
/// on.
const TOOLS: [&str; 5] = [
    "xtask",
    "check-engine",
    "check-engine-test-support",
    "wmonad-test-support",
    "test-assert",
];

/// How to fix a C binding outside a crate's list.
const FIX_UNLISTED: &str = "Move the C binding into wmonad-backend, or add an entry for this one, with its reason, to `checks/c-bindings.toml` in the pull request that adds it.";
/// How to fix an allowed entry the tree no longer has.
const FIX_STALE: &str =
    "Remove the entry from `checks/c-bindings.toml`: the crate no longer brings this binding.";

/// A C binding where it may not be, or an allowed entry that is stale.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CBindings {
    /// A binding in a crate's tree that its list does not allow.
    Unlisted {
        /// The shipped workspace crate.
        krate: String,
        /// The C binding.
        binding: String,
        /// The inverse tree's lines, from the binding up to the crate.
        chain: Vec<String>,
    },
    /// An allowed binding the crate's tree no longer has.
    Stale {
        /// The shipped workspace crate.
        krate: String,
        /// The C binding.
        binding: String,
    },
}

impl From<CBindings> for Refusal {
    fn from(found: CBindings) -> Self {
        match found {
            CBindings::Unlisted {
                krate,
                binding,
                chain,
            } => Self::new(
                Place::File(PathBuf::from(format!("crates/{krate}/Cargo.toml"))),
                format!(
                    "{krate} brings the C binding {binding}, which is not on its list in {ALLOW_FILE}. Only `wmonad-backend` depends on `libc` or calls FFI (docs/agents/rust.md, \"Rules\")."
                ),
                FIX_UNLISTED,
            )
            .with(Detail::ToolOutput(chain.join("\n"))),
            CBindings::Stale { krate, binding } => Self::new(
                Place::File(PathBuf::from(format!("crates/{krate}/Cargo.toml"))),
                format!(
                    "{krate} no longer brings the C binding {binding}, which {ALLOW_FILE} lists as allowed."
                ),
                FIX_STALE,
            ),
        }
    }
}

/// Why `c-bindings` could not run.
#[derive(Debug, Error)]
pub(crate) enum CBindingsError {
    /// A file or folder could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The data file could not be read, or is not TOML.
    #[error(transparent)]
    Toml(#[from] files::TomlError),
    /// The data file has no `[crates]` table.
    #[error("{ALLOW_FILE} has no [crates] table")]
    NoCrates,
    /// The data file's `[crates]` table holds no entry.
    #[error("{ALLOW_FILE} has no entry in [crates]")]
    EmptyCrates,
    /// A top-level key other than `[crates]`.
    #[error("{ALLOW_FILE} has a top-level key other than [crates]: {key}")]
    UnexpectedKey {
        /// The key.
        key: String,
    },
    /// An entry with an empty crate name.
    #[error("{ALLOW_FILE} has an entry with an empty crate name")]
    EmptyName,
    /// An entry whose value is not a table of bindings.
    #[error("{ALLOW_FILE}: {krate} has no table of bindings")]
    NotTable {
        /// The crate.
        krate: String,
    },
    /// An entry with no binding.
    #[error("{ALLOW_FILE}: {krate} has no binding")]
    EmptyTable {
        /// The crate.
        krate: String,
    },
    /// An entry that is not a C binding.
    #[error("{ALLOW_FILE}: {krate} lists {binding}, which is not a C binding")]
    NotBinding {
        /// The crate.
        krate: String,
        /// The name.
        binding: String,
    },
    /// An entry whose value is not a reason string.
    #[error("{ALLOW_FILE}: {krate} has no reason string for {binding}")]
    NotString {
        /// The crate.
        krate: String,
        /// The binding.
        binding: String,
    },
    /// An entry with an empty or whitespace-only reason.
    #[error("{ALLOW_FILE}: {krate} has an empty reason for {binding}")]
    EmptyReason {
        /// The crate.
        krate: String,
        /// The binding.
        binding: String,
    },
    /// The data file lists the backend, which is skipped by name.
    #[error("{ALLOW_FILE} lists {BACKEND}, which is skipped by name and is never listed")]
    BackendListed,
    /// The data file lists a crate that does not ship.
    #[error("{ALLOW_FILE} lists {name}, which is not a shipped crate")]
    UnknownCrate {
        /// The name.
        name: String,
    },
    /// Git could not list what changed since the base.
    #[error(transparent)]
    Changed(#[from] files::ChangedError),
    /// `cargo tree` could not run or failed.
    #[error("cargo tree failed for {krate}: {reason}")]
    Tree {
        /// The workspace crate.
        krate: String,
        /// What it said, or why it could not run.
        reason: String,
    },
}

/// Whether `name` is a C binding: `libc`, `nix`, a dlopen wrapper, or a
/// crate that binds a C library directly.
fn is_c_binding(name: &str) -> bool {
    matches!(name, "libc" | "nix" | "dlib") || name.ends_with("-sys") || name.ends_with("-dl")
}

/// Whether a change to `path`, from the repository root, can change what
/// this check finds: a manifest, the lock file, the data file or the
/// check itself.
fn touches(path: &str) -> bool {
    path == "Cargo.lock"
        || path == "Cargo.toml"
        || path.ends_with("/Cargo.toml")
        || path == ALLOW_FILE
        || path == "crates/xtask/src/checks/c_bindings.rs"
}

/// Check every shipped crate but `wmonad-backend` under the root against
/// its `cargo tree` output and the allowed bindings in the data file.
/// Given `since`, a base such as `origin/master`, it checks nothing
/// unless the branch changes what it reads since it left that base.
///
/// # Errors
///
/// Fails when git cannot list the changes since `since`, the data file
/// or the crates cannot be read, the data file names the backend or a
/// crate that does not ship, or `cargo tree` fails or prints nothing
/// for an inverse tree.
pub(crate) fn run(
    input: &Input<'_>,
    since: Option<&str>,
) -> Result<Vec<CBindings>, CBindingsError> {
    let root = input.root;
    if let Some(base) = since
        && !files::changed_since(root, base)?
            .iter()
            .any(|path| touches(path))
    {
        return Ok(Vec::new());
    }
    let allowed = allow_list(&root.join(ALLOW_FILE))?;
    let crates = shipped(root)?;
    for name in allowed.keys() {
        if name == BACKEND {
            return Err(CBindingsError::BackendListed);
        }
        if !crates.contains(name) {
            return Err(CBindingsError::UnknownCrate { name: name.clone() });
        }
    }
    let mut refusals = Vec::new();
    for krate in &crates {
        if krate == BACKEND {
            continue;
        }
        let found = tree_bindings(input, krate)?;
        let listed = allowed.get(krate);
        let allowed_names: BTreeSet<String> =
            listed.map_or_else(BTreeSet::new, |bindings| bindings.keys().cloned().collect());
        for binding in found.difference(&allowed_names) {
            let chain = inverse_tree(input, krate, binding)?;
            refusals.push(CBindings::Unlisted {
                krate: krate.clone(),
                binding: binding.to_owned(),
                chain,
            });
        }
        if let Some(bindings) = listed {
            for binding in bindings.keys().filter(|binding| !found.contains(*binding)) {
                refusals.push(CBindings::Stale {
                    krate: krate.clone(),
                    binding: binding.clone(),
                });
            }
        }
    }
    Ok(refusals)
}

/// Each crate's allowed bindings and their reasons, from `[crates]` in
/// the data file at `path`: one table per crate, each binding a reason
/// string.
///
/// # Errors
///
/// Fails when the file cannot be read or is not TOML, when its only
/// table is not a `[crates]` table with entries, or when an entry has
/// an empty crate name, no table, no binding, a binding that is not a
/// C binding, or a reason that is not a non-empty string.
fn allow_list(path: &Path) -> Result<BTreeMap<String, BTreeMap<String, String>>, CBindingsError> {
    let table = files::read_toml(path)?;
    for key in table.keys() {
        if key != "crates" {
            return Err(CBindingsError::UnexpectedKey { key: key.clone() });
        }
    }
    let crates = table
        .get("crates")
        .and_then(toml::Value::as_table)
        .ok_or(CBindingsError::NoCrates)?;
    if crates.is_empty() {
        return Err(CBindingsError::EmptyCrates);
    }
    let mut allowed = BTreeMap::new();
    for (name, value) in crates {
        if name.is_empty() {
            return Err(CBindingsError::EmptyName);
        }
        let bindings = value.as_table().ok_or_else(|| CBindingsError::NotTable {
            krate: name.clone(),
        })?;
        if bindings.is_empty() {
            return Err(CBindingsError::EmptyTable {
                krate: name.clone(),
            });
        }
        let mut listed = BTreeMap::new();
        for (binding, reason_value) in bindings {
            if !is_c_binding(binding) {
                return Err(CBindingsError::NotBinding {
                    krate: name.clone(),
                    binding: binding.clone(),
                });
            }
            let reason = reason_value
                .as_str()
                .ok_or_else(|| CBindingsError::NotString {
                    krate: name.clone(),
                    binding: binding.clone(),
                })?;
            if reason.trim().is_empty() {
                return Err(CBindingsError::EmptyReason {
                    krate: name.clone(),
                    binding: binding.clone(),
                });
            }
            listed.insert(binding.clone(), reason.to_owned());
        }
        allowed.insert(name.clone(), listed);
    }
    Ok(allowed)
}

/// The workspace crates under `root/crates` that ship: every folder with
/// a `Cargo.toml`, minus the tools.
fn shipped(root: &Path) -> Result<Vec<String>, CBindingsError> {
    let mut crates = files::crate_names(root)?;
    crates.retain(|name| !TOOLS.contains(&name.as_str()));
    Ok(crates)
}

/// Run `cargo tree` for `krate` with `args`, through the runner.
fn cargo_tree(input: &Input<'_>, krate: &str, args: &[&str]) -> Result<String, CBindingsError> {
    let failed = |reason: String| CBindingsError::Tree {
        krate: krate.to_owned(),
        reason,
    };
    let program = Program::new("cargo", input.root)
        .args(["tree", "-p", krate])
        .args(args);
    let ran = input
        .runner
        .run(&program)
        .map_err(|e| failed(e.to_string()))?;
    if ran.code == Some(0) {
        Ok(ran.stdout)
    } else {
        Err(failed(ran.stderr.trim().to_owned()))
    }
}

/// The C bindings in `krate`'s normal and build tree, from
/// `cargo tree -p CRATE -e normal,build --prefix none --locked`.
fn tree_bindings(input: &Input<'_>, krate: &str) -> Result<BTreeSet<String>, CBindingsError> {
    let output = cargo_tree(
        input,
        krate,
        &["-e", "normal,build", "--prefix", "none", "--locked"],
    )?;
    Ok(output
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| is_c_binding(name))
        .map(str::to_owned)
        .collect())
}

/// The inverse tree of `binding` in `krate`'s tree, from
/// `cargo tree -p CRATE -i BINDING -e normal,build,features --locked`:
/// its lines, from the binding up to the crate.
fn inverse_tree(
    input: &Input<'_>,
    krate: &str,
    binding: &str,
) -> Result<Vec<String>, CBindingsError> {
    let output = cargo_tree(
        input,
        krate,
        &["-i", binding, "-e", "normal,build,features", "--locked"],
    )?;
    let chain: Vec<String> = output
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect();
    if chain.is_empty() {
        return Err(CBindingsError::Tree {
            krate: krate.to_owned(),
            reason: format!("cargo tree -i {binding} printed nothing"),
        });
    }
    Ok(chain)
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_err, assert_len, assert_matches, assert_ok};

    use check_engine::Ran;

    use super::*;
    use crate::support::{Repo, tree, write_file};

    const DATA_TOML: &str = "[crates.wmonad-comp]\nlibc = \"smithay's stack\"\nwayland-sys = \"smithay\"\n[crates.wmonad-compositor]\nnix = \"through wmonad-backend\"\n";

    /// The data of a data file holding `text`.
    #[track_caller]
    fn allow_list_of(
        text: &str,
    ) -> Result<BTreeMap<String, BTreeMap<String, String>>, CBindingsError> {
        let dir = tree(&[(ALLOW_FILE, text)]);
        allow_list(&dir.path().join(ALLOW_FILE))
    }

    /// The value after `flag` in `program`'s arguments.
    fn arg_after<'a>(program: &'a Program, flag: &str) -> Option<&'a str> {
        program
            .args
            .windows(2)
            .find(|pair| pair[0].to_string_lossy() == flag)
            .map(|pair| pair[1].to_str().unwrap_or_default())
    }

    /// A forward tree's output for `krate`, as `cargo tree` prints it.
    fn forward(krate: &str) -> String {
        match krate {
            "wmonad-comp" => {
                "wmonad-comp v0.0.0 (/root/crates/wmonad-comp)\nlibc v0.2.192\nwayland-sys v0.31.11\nnix v0.31.4\n".to_owned()
            }
            "wmonad-compositor" => {
                "wmonad-compositor v0.0.0 (/root/crates/wmonad-compositor)\nnix v0.31.4\n".to_owned()
            }
            _ => format!("{krate} v0.0.0 (/root/crates/{krate})\n"),
        }
    }

    /// An inverse tree's output for `binding` in `krate`.
    fn inverse(krate: &str, binding: &str) -> String {
        format!(
            "{binding} v0.31.4\n\u{251c}\u{2500}\u{2500} {binding} feature \"signal\"\n\u{2502}   \u{2514}\u{2500}\u{2500} {krate} v0.0.0 (/root/crates/{krate})\n"
        )
    }

    /// A runner answering each `cargo tree` by the `-p` and `-i` it
    /// names, with `forward` and `inverse` as its trees.
    fn cargo() -> check_engine_test_support::Scripted {
        check_engine_test_support::Scripted::new().answering(|program| {
            let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
            let stdout = arg_after(program, "-i")
                .map_or_else(|| forward(&krate), |binding| inverse(&krate, binding));
            Ran {
                code: Some(0),
                stdout,
                stderr: String::new(),
            }
        })
    }

    /// A scratch root with the data file and the shipped crates: the
    /// backend, the policy crate, the binary, and two clean crates,
    /// plus the xtask tool and a folder that is no crate.
    #[track_caller]
    fn root_with(data: &str) -> tempfile::TempDir {
        tree(&[
            (ALLOW_FILE, data),
            ("crates/wmonad-backend/Cargo.toml", ""),
            ("crates/wmonad-comp/Cargo.toml", ""),
            ("crates/wmonad-compositor/Cargo.toml", ""),
            ("crates/wmonad-proto/Cargo.toml", ""),
            ("crates/wmonad-text/Cargo.toml", ""),
            ("crates/xtask/Cargo.toml", ""),
            ("crates/notes/README.md", ""),
        ])
    }

    /// Run the check at `root` with `runner`, with no base.
    #[track_caller]
    fn run_at(
        root: &Path,
        runner: &check_engine_test_support::Scripted,
    ) -> Result<Vec<CBindings>, CBindingsError> {
        run(&check_engine_test_support::input(root, runner), None)
    }

    #[test]
    fn a_c_binding_is_libc_nix_a_dlopen_wrapper_or_a_suffix() {
        for name in [
            "libc",
            "nix",
            "dlib",
            "wayland-sys",
            "x11-dl",
            "xkbcommon-dl",
        ] {
            assert!(is_c_binding(name), "{name}");
        }
        for name in [
            "rustix", "serde", "sys", "dl", "mysys", "mydl", "dlib2", "nix2", "libc2", "",
        ] {
            assert!(!is_c_binding(name), "{name}");
        }
    }

    #[test]
    fn tree_output_lists_each_c_binding_once() {
        let output = "wmonad-comp v0.0.0 (/root)\nlibc v0.2.192\nlibc v0.2.192 (*)\nwayland-sys v0.31.11\nrustix v1.1.6\n\nnix v0.31.4\n";
        let found: BTreeSet<String> = output
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .filter(|name| is_c_binding(name))
            .map(str::to_owned)
            .collect();
        assert_eq!(
            found,
            BTreeSet::from([
                "libc".to_owned(),
                "nix".to_owned(),
                "wayland-sys".to_owned()
            ])
        );
    }

    #[test]
    fn the_data_file_is_each_crate_s_bindings_with_reasons() {
        assert_eq!(
            assert_ok!("the data file", allow_list_of(DATA_TOML)),
            BTreeMap::from([
                (
                    "wmonad-comp".to_owned(),
                    BTreeMap::from([
                        ("libc".to_owned(), "smithay's stack".to_owned()),
                        ("wayland-sys".to_owned(), "smithay".to_owned()),
                    ]),
                ),
                (
                    "wmonad-compositor".to_owned(),
                    BTreeMap::from([("nix".to_owned(), "through wmonad-backend".to_owned())]),
                ),
            ])
        );
    }

    #[test]
    fn the_real_data_file_is_one_the_check_reads() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../")
            .join(ALLOW_FILE);
        assert_ok!("the real data file", allow_list(&path));
    }

    #[test]
    fn a_missing_or_unreadable_data_file_is_an_error_naming_the_file() {
        let dir = tree(&[]);
        let err = assert_err!(
            "the data file of a root without it",
            allow_list(&dir.path().join(ALLOW_FILE))
        );
        assert_matches!("the error", err, CBindingsError::Toml(_));
        assert_contains!(
            "what the error of a missing data file says",
            "checks/c-bindings.toml",
            &err.to_string()
        );
        let err2 = assert_err!(
            "the data file of a file that is not TOML",
            allow_list_of("[crates\n")
        );
        assert_matches!("the error", err2, CBindingsError::Toml(_));
    }

    #[test]
    fn a_file_without_a_crates_table_is_an_error() {
        for text in ["", "crates = \"libc\"\n"] {
            let err = assert_err!(
                "the data file of a file without a [crates] table",
                allow_list_of(text)
            );
            assert_matches!("the error", err, CBindingsError::NoCrates);
            assert_contains!(
                "what the error of a file without a [crates] table says",
                "checks/c-bindings.toml",
                &err.to_string()
            );
        }
        let err2 = assert_err!(
            "the data file of an empty [crates] table",
            allow_list_of("[crates]\n")
        );
        assert_matches!("the error", err2, CBindingsError::EmptyCrates);
        let err3 = assert_err!(
            "the data file with a top-level key other than [crates]",
            allow_list_of("extra = 1\n[crates.wmonad-comp]\nlibc = \"x\"\n")
        );
        assert_matches!(
            "the error",
            err3,
            CBindingsError::UnexpectedKey { ref key } if key == "extra"
        );
    }

    #[test]
    fn an_entry_that_is_not_a_table_or_has_no_binding_is_an_error() {
        let err = assert_err!(
            "the data file with a crate entry that is not a table",
            allow_list_of("[crates]\nwmonad-comp = \"libc\"\n")
        );
        assert_matches!(
            "the error",
            err,
            CBindingsError::NotTable { ref krate } if krate == "wmonad-comp"
        );
        let err2 = assert_err!(
            "the data file with an empty crate table",
            allow_list_of("[crates.wmonad-comp]\n")
        );
        assert_matches!(
            "the error",
            err2,
            CBindingsError::EmptyTable { ref krate } if krate == "wmonad-comp"
        );
        let err3 = assert_err!(
            "the data file with an empty crate name",
            allow_list_of("[crates.\"\"]\nlibc = \"x\"\n")
        );
        assert_matches!("the error", err3, CBindingsError::EmptyName);
    }

    #[test]
    fn an_entry_that_is_not_a_c_binding_is_an_error() {
        let err = assert_err!(
            "the data file with a non-binding entry",
            allow_list_of("[crates.wmonad-comp]\nserde = \"reading\"\n")
        );
        assert_matches!(
            "the error",
            err,
            CBindingsError::NotBinding { ref krate, ref binding }
                if krate == "wmonad-comp" && binding == "serde"
        );
        let err2 = assert_err!(
            "the data file with an empty binding name",
            allow_list_of("[crates.wmonad-comp]\n\"\" = \"x\"\n")
        );
        assert_matches!(
            "the error",
            err2,
            CBindingsError::NotBinding { ref binding, .. } if binding.is_empty()
        );
    }

    #[test]
    fn an_entry_with_no_reason_string_is_an_error_naming_the_binding() {
        let err = assert_err!(
            "the data file with a non-string reason",
            allow_list_of("[crates.wmonad-comp]\nlibc = 3\n")
        );
        assert_matches!(
            "the error",
            err,
            CBindingsError::NotString { ref krate, ref binding }
                if krate == "wmonad-comp" && binding == "libc"
        );
    }

    #[test]
    fn an_empty_reason_is_an_error_naming_the_binding() {
        for reason in ["", "   "] {
            let err = assert_err!(
                "the data file with an empty reason",
                allow_list_of(&format!("[crates.wmonad-comp]\nlibc = \"{reason}\"\n"))
            );
            assert_matches!(
                "the error",
                err,
                CBindingsError::EmptyReason { ref krate, ref binding }
                    if krate == "wmonad-comp" && binding == "libc"
            );
        }
    }

    #[test]
    fn a_binding_outside_a_crate_s_list_is_refused_with_its_chain() {
        let dir = root_with(DATA_TOML);
        let runner = cargo();
        let found = assert_ok!("the run", run_at(dir.path(), &runner));
        assert_eq!(
            found,
            [CBindings::Unlisted {
                krate: "wmonad-comp".to_owned(),
                binding: "nix".to_owned(),
                chain: vec![
                    "nix v0.31.4".to_owned(),
                    "\u{251c}\u{2500}\u{2500} nix feature \"signal\"".to_owned(),
                    "\u{2502}   \u{2514}\u{2500}\u{2500} wmonad-comp v0.0.0 (/root/crates/wmonad-comp)".to_owned(),
                ],
            }]
        );
        // The backend is skipped by name: its tree is never asked for.
        assert!(
            runner
                .calls()
                .iter()
                .all(|call| arg_after(call, "-p") != Some(BACKEND)),
            "the backend's tree was asked for"
        );
        let refusal = Refusal::from(found.into_iter().next().unwrap());
        assert_eq!(
            refusal.place(),
            &Place::File(PathBuf::from("crates/wmonad-comp/Cargo.toml"))
        );
        assert_contains!(
            "what the refusal of an unlisted binding says",
            "wmonad-comp brings the C binding nix",
            refusal.what()
        );
        assert_contains!(
            "what the refusal of an unlisted binding says",
            "Only `wmonad-backend` depends on `libc` or calls FFI",
            refusal.what()
        );
        assert_eq!(
            refusal.details(),
            [Detail::ToolOutput(
                "nix v0.31.4\n\u{251c}\u{2500}\u{2500} nix feature \"signal\"\n\u{2502}   \u{2514}\u{2500}\u{2500} wmonad-comp v0.0.0 (/root/crates/wmonad-comp)".to_owned()
            )]
        );
        assert_eq!(
            refusal.fix(),
            "Move the C binding into wmonad-backend, or add an entry for this one, with its reason, to `checks/c-bindings.toml` in the pull request that adds it."
        );
    }

    #[test]
    fn the_same_binding_from_the_backend_crate_passes() {
        // Positive control for the refusal above: nix is allowed for
        // the binary and the backend is skipped, so this root is clean.
        let dir = root_with(DATA_TOML);
        let clean = check_engine_test_support::Scripted::new().answering(|program| {
            let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
            Ran {
                code: Some(0),
                stdout: match krate.as_str() {
                    "wmonad-comp" => {
                        "wmonad-comp v0.0.0 (/root)\nlibc v0.2.192\nwayland-sys v0.31.11\n"
                            .to_owned()
                    }
                    "wmonad-compositor" => {
                        "wmonad-compositor v0.0.0 (/root)\nnix v0.31.4\n".to_owned()
                    }
                    _ => format!("{krate} v0.0.0 (/root)\n"),
                },
                stderr: String::new(),
            }
        });
        assert_eq!(assert_ok!("the run", run_at(dir.path(), &clean)), []);
    }

    #[test]
    fn a_crate_with_no_table_allows_none() {
        let dir = root_with("[crates.wmonad-comp]\nlibc = \"smithay\"\n");
        let runner = check_engine_test_support::Scripted::new().answering(|program| {
            let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
            let stdout = match arg_after(program, "-i") {
                Some(binding) => inverse(&krate, binding),
                None if krate == "wmonad-proto" => {
                    "wmonad-proto v0.0.0 (/root)\nlibc v0.2.192\n".to_owned()
                }
                None if krate == "wmonad-comp" => {
                    "wmonad-comp v0.0.0 (/root)\nlibc v0.2.192\n".to_owned()
                }
                None => format!("{krate} v0.0.0 (/root)\n"),
            };
            Ran {
                code: Some(0),
                stdout,
                stderr: String::new(),
            }
        });
        let found = assert_ok!("the run", run_at(dir.path(), &runner));
        assert_matches!(
            "the refusals of a tableless crate bringing a binding",
            found.as_slice(),
            [CBindings::Unlisted { krate, binding, .. }]
                if krate == "wmonad-proto" && binding == "libc"
        );
    }

    #[test]
    fn a_stale_entry_is_refused_without_an_inverse_tree() {
        let dir = root_with(DATA_TOML);
        let runner = check_engine_test_support::Scripted::new().answering(|program| {
            let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
            Ran {
                code: Some(0),
                stdout: match krate.as_str() {
                    "wmonad-comp" => "wmonad-comp v0.0.0 (/root)\nlibc v0.2.192\n".to_owned(),
                    "wmonad-compositor" => {
                        "wmonad-compositor v0.0.0 (/root)\nnix v0.31.4\n".to_owned()
                    }
                    _ => format!("{krate} v0.0.0 (/root)\n"),
                },
                stderr: String::new(),
            }
        });
        let found = assert_ok!("the run", run_at(dir.path(), &runner));
        assert_eq!(
            found,
            [CBindings::Stale {
                krate: "wmonad-comp".to_owned(),
                binding: "wayland-sys".to_owned(),
            }]
        );
        assert!(
            runner
                .calls()
                .iter()
                .all(|call| arg_after(call, "-i").is_none()),
            "an inverse tree was asked for a stale entry"
        );
        let refusal = Refusal::from(found.into_iter().next().unwrap());
        assert_contains!(
            "what the refusal of a stale entry says",
            "wmonad-comp no longer brings the C binding wayland-sys",
            refusal.what()
        );
        assert_eq!(
            refusal.fix(),
            "Remove the entry from `checks/c-bindings.toml`: the crate no longer brings this binding."
        );
    }

    #[test]
    fn refusals_from_every_crate_are_collected() {
        let dir = root_with(DATA_TOML);
        let runner = check_engine_test_support::Scripted::new().answering(|program| {
            let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
            let stdout = match arg_after(program, "-i") {
                Some(binding) => inverse(&krate, binding),
                None if krate == "wmonad-text" => {
                    "wmonad-text v0.0.0 (/root)\nnix v0.31.4\n".to_owned()
                }
                None => forward(&krate),
            };
            Ran {
                code: Some(0),
                stdout,
                stderr: String::new(),
            }
        });
        let found = assert_ok!("the run", run_at(dir.path(), &runner));
        assert_eq!(
            found
                .iter()
                .map(|found| match found {
                    CBindings::Unlisted { krate, binding, .. }
                    | CBindings::Stale { krate, binding } => (krate.as_str(), binding.as_str()),
                })
                .collect::<Vec<_>>(),
            [("wmonad-comp", "nix"), ("wmonad-text", "nix")]
        );
    }

    #[test]
    fn a_failing_tree_is_an_error() {
        let dir = root_with(DATA_TOML);
        let failing = check_engine_test_support::Scripted::new().answering(|_program| Ran {
            code: Some(1),
            stdout: String::new(),
            stderr: "broken\n".to_owned(),
        });
        assert_matches!(
            "the run with a cargo that fails",
            run_at(dir.path(), &failing),
            Err(CBindingsError::Tree { ref krate, ref reason })
                if krate == "wmonad-comp" && reason == "broken"
        );
        assert_matches!(
            "the run with a cargo that is not there",
            run_at(
                dir.path(),
                &check_engine_test_support::Scripted::new().cannot_start()
            ),
            Err(CBindingsError::Tree { .. })
        );
    }

    #[test]
    fn a_failing_or_empty_inverse_is_an_error() {
        let dir = root_with(DATA_TOML);
        let failing = check_engine_test_support::Scripted::new().answering(|program| {
            if arg_after(program, "-i").is_some() {
                Ran {
                    code: Some(1),
                    stdout: String::new(),
                    stderr: "no such package\n".to_owned(),
                }
            } else {
                let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
                Ran {
                    code: Some(0),
                    stdout: forward(&krate),
                    stderr: String::new(),
                }
            }
        });
        assert_matches!(
            "the run with an inverse tree that fails",
            run_at(dir.path(), &failing),
            Err(CBindingsError::Tree { ref krate, ref reason })
                if krate == "wmonad-comp" && reason == "no such package"
        );
        let empty = check_engine_test_support::Scripted::new().answering(|program| {
            if arg_after(program, "-i").is_some() {
                Ran {
                    code: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
                }
            } else {
                let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
                Ran {
                    code: Some(0),
                    stdout: forward(&krate),
                    stderr: String::new(),
                }
            }
        });
        assert_matches!(
            "the run with an inverse tree that prints nothing",
            run_at(dir.path(), &empty),
            Err(CBindingsError::Tree { ref krate, ref reason })
                if krate == "wmonad-comp" && reason.contains("printed nothing")
        );
    }

    #[test]
    fn a_data_entry_for_the_backend_or_an_unknown_crate_is_an_error() {
        let dir = root_with("[crates.wmonad-backend]\nnix = \"signal\"\n");
        assert_matches!(
            "the run with the backend listed",
            run_at(dir.path(), &cargo()),
            Err(CBindingsError::BackendListed)
        );
        let unknown = root_with("[crates.wmonad-nope]\nnix = \"signal\"\n");
        assert_matches!(
            "the run with an unknown crate listed",
            run_at(unknown.path(), &cargo()),
            Err(CBindingsError::UnknownCrate { ref name }) if name == "wmonad-nope"
        );
    }

    #[test]
    fn a_change_to_what_the_check_reads_runs_it() {
        for path in [
            "Cargo.lock",
            "Cargo.toml",
            "crates/wmonad-comp/Cargo.toml",
            "checks/c-bindings.toml",
            "crates/xtask/src/checks/c_bindings.rs",
        ] {
            assert!(touches(path), "{path}");
        }
        for path in [
            "crates/wmonad-comp/src/lib.rs",
            "Cargo.toml.orig",
            "checks/unsafe-crates.toml",
            "docs/agents/rust.md",
        ] {
            assert!(!touches(path), "{path}");
        }
    }

    #[test]
    fn waits_since_a_base_it_runs_only_on_a_relevant_change() {
        let repo = Repo::init();
        let dir = repo.path();
        for (path, text) in [
            (ALLOW_FILE, "[crates.wmonad-comp]\nlibc = \"smithay\"\n"),
            ("crates/wmonad-comp/Cargo.toml", ""),
            ("crates/wmonad-proto/Cargo.toml", ""),
        ] {
            write_file(&dir.join(path), text);
        }
        repo.commit(&[], "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        repo.commit(&[("crates/wmonad-comp/src/lib.rs", "//\n")], "code");
        let skipped = check_engine_test_support::Scripted::new();
        assert_eq!(
            assert_ok!(
                "the run",
                run(
                    &check_engine_test_support::input(dir, &skipped),
                    Some("master")
                )
            ),
            []
        );
        assert_eq!(skipped.calls(), []);
        repo.commit(
            &[("crates/wmonad-comp/Cargo.toml", "[package]\n")],
            "manifest",
        );
        let clean = check_engine_test_support::Scripted::new().answering(|program| {
            let krate = arg_after(program, "-p").unwrap_or_default().to_owned();
            let stdout = if krate == "wmonad-comp" {
                "wmonad-comp v0.0.0 (/root)\nlibc v0.2.192\n".to_owned()
            } else {
                format!("{krate} v0.0.0 (/root)\n")
            };
            Ran {
                code: Some(0),
                stdout,
                stderr: String::new(),
            }
        });
        assert_eq!(
            assert_ok!(
                "the run",
                run(
                    &check_engine_test_support::input(dir, &clean),
                    Some("master")
                )
            ),
            []
        );
        assert!(!clean.calls().is_empty(), "no cargo tree was asked for");
        assert_err!(
            "the run since a base that is not there",
            run(
                &check_engine_test_support::input(dir, &check_engine_test_support::Scripted::new()),
                Some("no-such-base")
            )
        );
    }

    #[test]
    fn each_forward_tree_asks_for_normal_and_build_edges() {
        let dir = root_with(DATA_TOML);
        let runner = cargo();
        assert_ok!("the run", run_at(dir.path(), &runner));
        let calls = runner.calls();
        let forwards: Vec<_> = calls
            .iter()
            .filter(|call| arg_after(call, "-i").is_none())
            .collect();
        assert_len!("the forward trees", 4, &forwards);
        for call in &forwards {
            assert_eq!(call.name.to_str(), Some("cargo"));
            assert_eq!(
                call.args
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
                vec![
                    "tree".to_owned(),
                    "-p".to_owned(),
                    arg_after(call, "-p").unwrap().to_owned(),
                    "-e".to_owned(),
                    "normal,build".to_owned(),
                    "--prefix".to_owned(),
                    "none".to_owned(),
                    "--locked".to_owned(),
                ]
            );
        }
        let inverse_calls: Vec<_> = calls
            .iter()
            .filter(|call| arg_after(call, "-i").is_some())
            .collect();
        assert_len!("the inverse trees", 1, &inverse_calls);
        assert_eq!(
            inverse_calls[0]
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            vec![
                "tree".to_owned(),
                "-p".to_owned(),
                "wmonad-comp".to_owned(),
                "-i".to_owned(),
                "nix".to_owned(),
                "-e".to_owned(),
                "normal,build,features".to_owned(),
                "--locked".to_owned(),
            ]
        );
    }
}
