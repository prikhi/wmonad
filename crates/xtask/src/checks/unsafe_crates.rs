//! `unsafe-crates`: a shipped crate depends directly only on third-party
//! crates that contain no `unsafe`, or on one the allow list names in
//! `checks/unsafe-crates.toml`.
//!
//! cargo-geiger counts the `unsafe` in every crate a workspace crate builds
//! with. This check runs it once per shipped crate and reads its JSON
//! report. A listed crate brings its own dependencies with it, so only
//! direct dependencies count.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use check_engine::registry::Opt;
use check_engine::{Input, Place, Program, Refusal};
use serde::Deserialize;
use thiserror::Error;

use crate::files::{self, ReadError};

/// The data file that holds the allow list, from the root.
const ALLOW_FILE: &str = "checks/unsafe-crates.toml";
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

/// The mode option that names the folder of saved reports.
pub(crate) const REPORTS: Opt = Opt {
    name: "reports",
    value: "DIR",
    help: "Read <crate>.json reports from this folder, made beforehand, instead of running cargo-geiger",
};

/// A direct dependency that brings `unsafe` the allow list does not name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UnsafeCrates {
    /// The dependency contains `unsafe` and is not on the list.
    NotListed {
        /// The shipped workspace crate.
        krate: String,
        /// The dependency.
        dependency: String,
        /// How many `unsafe` items cargo-geiger counted in it.
        count: u64,
    },
    /// cargo-geiger could not count the dependency's `unsafe`.
    NotCounted {
        /// The shipped workspace crate.
        krate: String,
        /// The dependency.
        dependency: String,
    },
}

/// How to fix an unsafe dependency.
const FIX: &str = "Remove the dependency, use a crate without `unsafe`, or add an entry for this one, with its reason, to `checks/unsafe-crates.toml` in the pull request that adds it.";

impl From<UnsafeCrates> for Refusal {
    fn from(found: UnsafeCrates) -> Self {
        Self::new(found.place(), found.what(), FIX)
    }
}

impl UnsafeCrates {
    /// The manifest of the shipped crate.
    fn place(&self) -> Place {
        match self {
            Self::NotListed { krate, .. } | Self::NotCounted { krate, .. } => {
                Place::File(PathBuf::from(format!("crates/{krate}/Cargo.toml")))
            }
        }
    }

    /// What is wrong, as a sentence.
    fn what(&self) -> String {
        match self {
            Self::NotListed {
                krate,
                dependency,
                count,
            } => format!(
                "{krate} depends on {dependency}, which has {count} `unsafe` items and is not on the allow list."
            ),
            Self::NotCounted { krate, dependency } => format!(
                "cargo-geiger could not count the `unsafe` in {dependency}, which {krate} depends on."
            ),
        }
    }
}

/// Why `unsafe-crates` could not run.
#[derive(Debug, Error)]
pub(crate) enum UnsafeCratesError {
    /// A file or folder could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The allow list could not be read, or is not TOML.
    #[error(transparent)]
    Toml(#[from] files::TomlError),
    /// The allow list has no `[crates]` table.
    #[error("{ALLOW_FILE} has no [crates] table")]
    NoCrates,
    /// The allow list's `[crates]` table holds no entry.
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
    /// An entry whose value is not a reason string.
    #[error("{ALLOW_FILE}: {krate} has no reason string")]
    NotString {
        /// The crate.
        krate: String,
    },
    /// An entry with an empty or whitespace-only reason.
    #[error("{ALLOW_FILE}: {krate} has an empty reason")]
    EmptyReason {
        /// The crate.
        krate: String,
    },
    /// Git could not list what changed since the base.
    #[error(transparent)]
    Changed(#[from] files::ChangedError),
    /// cargo-geiger could not run or failed.
    #[error("cargo geiger failed for {krate}: {reason}")]
    Geiger {
        /// The workspace crate.
        krate: String,
        /// What it said, or why it could not run.
        reason: String,
    },
    /// cargo-geiger's report is not the JSON this check reads.
    #[error("could not read cargo geiger's report for {krate}: {reason}")]
    Report {
        /// The workspace crate.
        krate: String,
        /// What the parser said.
        reason: String,
    },
}

/// cargo-geiger's JSON report, as far as this check reads it.
#[derive(Debug, Deserialize)]
struct Report {
    packages: Vec<Scanned>,
}

/// One crate cargo-geiger scanned.
#[derive(Debug, Deserialize)]
struct Scanned {
    package: Package,
    unsafety: Unsafety,
}

/// A crate and its direct dependencies. Build-dependencies count: the rule
/// exempts only dev-dependencies.
#[derive(Debug, Deserialize)]
struct Package {
    id: Id,
    dependencies: Vec<Id>,
    #[serde(default)]
    build_dependencies: Vec<Id>,
}

/// A crate's name, version and where it comes from.
#[derive(Debug, Deserialize)]
struct Id {
    name: String,
    version: String,
    source: Source,
}

impl Id {
    /// Whether the crate is one of the workspace's own.
    const fn in_workspace(&self) -> bool {
        matches!(self.source, Source::Path(_))
    }

    /// Whether `other` names the same crate: one name and version, both in
    /// the workspace or both from outside it.
    fn same(&self, other: &Self) -> bool {
        self.name == other.name
            && self.version == other.version
            && self.in_workspace() == other.in_workspace()
    }
}

/// Where a crate comes from: a path in the workspace, a registry or git.
#[derive(Debug, Deserialize)]
enum Source {
    Path(serde::de::IgnoredAny),
    Registry(serde::de::IgnoredAny),
    Git(serde::de::IgnoredAny),
}

/// The `unsafe` counts of a crate's code that is built and that is not.
#[derive(Debug, Deserialize)]
struct Unsafety {
    used: Counts,
    unused: Counts,
}

/// `unsafe` counts by kind of item.
#[derive(Debug, Deserialize)]
struct Counts {
    functions: Count,
    exprs: Count,
    item_impls: Count,
    item_traits: Count,
    methods: Count,
}

/// The number of `unsafe` items of one kind.
#[derive(Debug, Deserialize)]
struct Count {
    unsafe_: u64,
}

impl Counts {
    fn total(&self) -> u64 {
        [
            &self.functions,
            &self.exprs,
            &self.item_impls,
            &self.item_traits,
            &self.methods,
        ]
        .iter()
        .map(|count| count.unsafe_)
        .sum()
    }
}

/// Whether a change to `path`, from the repository root, can change what
/// this check finds: a manifest, the lock file, the allow list, the check
/// itself or the pinned cargo-geiger.
fn touches(path: &str) -> bool {
    path == "Cargo.lock"
        || path == "Cargo.toml"
        || path.ends_with("/Cargo.toml")
        || path == ALLOW_FILE
        || path == "crates/xtask/src/checks/unsafe_crates.rs"
        || path == "flake.lock"
}

/// Check every shipped crate under the root against its cargo-geiger
/// report: read from the folder the `reports` option names, or made by
/// running `cargo geiger` through the runner, once per crate. The scans run
/// at once, each in a scratch target folder of its own, since cargo-geiger
/// rebuilds every crate it scans and cargo locks a target folder. Given
/// `since`, a base such as `origin/master`, it checks nothing unless the
/// branch changes what it reads since it left that base.
///
/// # Errors
///
/// Fails when git cannot list the changes since `since`, the allow list,
/// the crates or a saved report cannot be read, or cargo-geiger fails or
/// reports something this check cannot read.
pub(crate) fn run(
    input: &Input<'_>,
    since: Option<&str>,
) -> Result<Vec<UnsafeCrates>, UnsafeCratesError> {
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
    let reports = input.options.get(REPORTS.name).map_or_else(
        || scan_all(input, &crates),
        |dir| saved(Path::new(dir), &crates),
    );
    let mut refusals = Vec::new();
    for (krate, report) in crates.iter().zip(reports) {
        refusals.extend(check(krate, &report?, &allowed)?);
    }
    Ok(refusals)
}

/// Each crate's report saved in `dir` as `<crate>.json`.
fn saved(dir: &Path, crates: &[String]) -> Vec<Result<String, UnsafeCratesError>> {
    crates
        .iter()
        .map(|krate| Ok(files::read(&dir.join(format!("{krate}.json")))?))
        .collect()
}

/// Each crate's report from cargo-geiger, every scan running at once, in
/// the order of `crates`.
fn scan_all(input: &Input<'_>, crates: &[String]) -> Vec<Result<String, UnsafeCratesError>> {
    thread::scope(|scope| {
        #[expect(
            clippy::needless_collect,
            reason = "every scan starts before the first one is joined"
        )]
        let scans: Vec<_> = crates
            .iter()
            .map(|krate| {
                let manifest = input.root.join("crates").join(krate).join("Cargo.toml");
                scope.spawn(move || geiger_report(input, krate, &manifest))
            })
            .collect();
        scans
            .into_iter()
            .zip(crates)
            .map(|(scan, krate)| {
                scan.join().unwrap_or_else(|_panic| {
                    Err(UnsafeCratesError::Geiger {
                        krate: krate.clone(),
                        reason: "its scan panicked".to_owned(),
                    })
                })
            })
            .collect()
    })
}

/// Each allowed crate and its reason, from `[crates]` in the allow list
/// at `path`.
///
/// # Errors
///
/// Fails when the file cannot be read or is not TOML, or when its only
/// table is not a `[crates]` table with entries. Fails also when an
/// entry has an empty name, a value that is not a string, or an empty
/// reason.
fn allow_list(path: &Path) -> Result<BTreeMap<String, String>, UnsafeCratesError> {
    let table = files::read_toml(path)?;
    for key in table.keys() {
        if key != "crates" {
            return Err(UnsafeCratesError::UnexpectedKey { key: key.clone() });
        }
    }
    let crates = table
        .get("crates")
        .and_then(toml::Value::as_table)
        .ok_or(UnsafeCratesError::NoCrates)?;
    if crates.is_empty() {
        return Err(UnsafeCratesError::EmptyCrates);
    }
    let mut allowed = BTreeMap::new();
    for (name, value) in crates {
        if name.is_empty() {
            return Err(UnsafeCratesError::EmptyName);
        }
        let reason = value.as_str().ok_or_else(|| UnsafeCratesError::NotString {
            krate: name.clone(),
        })?;
        if reason.trim().is_empty() {
            return Err(UnsafeCratesError::EmptyReason {
                krate: name.clone(),
            });
        }
        allowed.insert(name.clone(), reason.to_owned());
    }
    Ok(allowed)
}

/// The workspace crates under `root/crates` that ship: every folder with a
/// `Cargo.toml`, minus the tools.
fn shipped(root: &Path) -> Result<Vec<String>, UnsafeCratesError> {
    let mut crates = files::crate_names(root)?;
    crates.retain(|name| !TOOLS.contains(&name.as_str()));
    Ok(crates)
}

/// cargo-geiger's JSON report for the crate whose manifest is `manifest`,
/// run through the runner.
fn geiger_report(
    input: &Input<'_>,
    krate: &str,
    manifest: &Path,
) -> Result<String, UnsafeCratesError> {
    let failed = |reason: String| UnsafeCratesError::Geiger {
        krate: krate.to_owned(),
        reason,
    };
    let manifest = std::path::absolute(manifest).map_err(|e| failed(e.to_string()))?;
    let target = files::scratch_dir("unsafe-crates").map_err(|e| failed(e.to_string()))?;
    let program = Program::new("cargo", input.root)
        .args(["geiger", "--manifest-path"])
        .args([manifest])
        .args(["--offline", "--output-format", "Json"])
        .env("CARGO_TARGET_DIR", &target);
    let ran = input.runner.run(&program);
    fs::remove_dir_all(&target).unwrap_or_default();
    let ran = ran.map_err(|e| failed(e.to_string()))?;
    if ran.code == Some(0) {
        Ok(ran.stdout)
    } else {
        Err(failed(ran.stderr.trim().to_owned()))
    }
}

/// The refusals for `krate` from its cargo-geiger `report`.
fn check(
    krate: &str,
    report: &str,
    allowed: &BTreeMap<String, String>,
) -> Result<Vec<UnsafeCrates>, UnsafeCratesError> {
    let report: Report = serde_json::from_str(report).map_err(|e| UnsafeCratesError::Report {
        krate: krate.to_owned(),
        reason: e.to_string(),
    })?;
    let root = report
        .packages
        .iter()
        .find(|scanned| scanned.package.id.name == krate && scanned.package.id.in_workspace())
        .ok_or_else(|| UnsafeCratesError::Report {
            krate: krate.to_owned(),
            reason: "the report does not cover the crate itself".to_owned(),
        })?;
    let mut refusals = Vec::new();
    let direct = root
        .package
        .dependencies
        .iter()
        .chain(&root.package.build_dependencies);
    for dependency in direct {
        if dependency.in_workspace() || allowed.contains_key(&dependency.name) {
            continue;
        }
        let scanned = report
            .packages
            .iter()
            .find(|scanned| scanned.package.id.same(dependency));
        match scanned {
            None => refusals.push(UnsafeCrates::NotCounted {
                krate: krate.to_owned(),
                dependency: dependency.name.clone(),
            }),
            Some(scanned) => {
                let count = scanned.unsafety.used.total() + scanned.unsafety.unused.total();
                if count > 0 {
                    refusals.push(UnsafeCrates::NotListed {
                        krate: krate.to_owned(),
                        dependency: dependency.name.clone(),
                        count,
                    });
                }
            }
        }
    }
    Ok(refusals)
}

#[cfg(test)]
mod tests {
    use test_assert::{
        assert_contains, assert_err, assert_len, assert_matches, assert_ok, assert_starts_with,
    };

    use check_engine::Ran;
    use check_engine::registry::Options;
    use check_engine_test_support::{Scripted, input};

    use super::*;
    use crate::support::{Repo, write_file};

    const ALLOW_TOML: &str =
        "[crates]\nrustix = \"system calls\"\ntracing = \"logging\"\ntracing-log = \"logging\"\n";

    /// The allow list of an allow-list file holding `text`.
    #[track_caller]
    fn allow_list_of(text: &str) -> Result<BTreeMap<String, String>, UnsafeCratesError> {
        let dir = crate::support::tree(&[(ALLOW_FILE, text)]);
        allow_list(&dir.path().join(ALLOW_FILE))
    }

    /// A crate's id in a report: in the workspace when `path` is true.
    fn id(name: &str, version: &str, path: bool) -> String {
        let source = if path {
            r#"{"Path": "file:///w"}"#
        } else {
            r#"{"Registry": {"name": "crates.io", "url": "u"}}"#
        };
        format!(r#"{{"name": "{name}", "version": "{version}", "source": {source}}}"#)
    }

    /// One scanned crate with `used` and `unused` unsafe expressions.
    fn scanned(id: &str, deps: &[String], used: u64, unused: u64) -> String {
        let counts = |n: u64| {
            format!(
                r#"{{"functions": {{"safe": 1, "unsafe_": 0}}, "exprs": {{"safe": 1, "unsafe_": {n}}}, "item_impls": {{"safe": 0, "unsafe_": 0}}, "item_traits": {{"safe": 0, "unsafe_": 0}}, "methods": {{"safe": 0, "unsafe_": 0}}}}"#
            )
        };
        format!(
            r#"{{"package": {{"id": {id}, "dependencies": [{}], "dev_dependencies": [], "build_dependencies": []}}, "unsafety": {{"used": {}, "unused": {}, "forbids_unsafe": false}}}}"#,
            deps.join(", "),
            counts(used),
            counts(unused)
        )
    }

    fn report(packages: &[String]) -> String {
        format!(
            r#"{{"packages": [{}], "packages_without_metrics": [], "used_but_not_scanned_files": []}}"#,
            packages.join(", ")
        )
    }

    /// The allow list of the test's data file.
    #[track_caller]
    fn allowed() -> BTreeMap<String, String> {
        assert_ok!("the test's allow list", allow_list_of(ALLOW_TOML))
    }

    /// The report for `wmonad-text` depending on `deps`, each scanned with
    /// its `(used, unused)` unsafe counts.
    fn text_with(deps: &[(&str, u64, u64)]) -> String {
        let ids: Vec<String> = deps.iter().map(|(n, ..)| id(n, "1.0.0", false)).collect();
        let mut packages = vec![scanned(&id("wmonad-text", "0.0.0", true), &ids, 0, 0)];
        for ((_, used, unused), dep) in deps.iter().zip(&ids) {
            packages.push(scanned(dep, &[], *used, *unused));
        }
        report(&packages)
    }

    #[test]
    fn the_allow_list_is_every_entry_of_the_crates_table() {
        assert_eq!(
            allowed(),
            BTreeMap::from([
                ("rustix".to_owned(), "system calls".to_owned()),
                ("tracing".to_owned(), "logging".to_owned()),
                ("tracing-log".to_owned(), "logging".to_owned()),
            ])
        );
    }

    #[test]
    fn the_real_allow_list_holds_the_crates_and_reasons_of_the_rule() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../")
            .join(ALLOW_FILE);
        assert_eq!(
            assert_ok!("the real allow list", allow_list(&path)),
            BTreeMap::from([
                (
                    "jiff".to_owned(),
                    "the log sinks' wall time: local on stderr, UTC in the session file".to_owned()
                ),
                (
                    "rustix".to_owned(),
                    "safe system calls: sockets, peer credentials, processes, file locks"
                        .to_owned()
                ),
                (
                    "serde".to_owned(),
                    "reading the session file back for `wmonad log` (ADR 0029)".to_owned()
                ),
                (
                    "serde_json".to_owned(),
                    "the control socket's JSON".to_owned()
                ),
                (
                    "smithay".to_owned(),
                    "the compositor toolkit and its stack, in `wmonad-comp` only (`deny.toml`)"
                        .to_owned()
                ),
                ("tracing".to_owned(), "logging".to_owned()),
                ("tracing-log".to_owned(), "logging".to_owned()),
                ("tracing-subscriber".to_owned(), "logging".to_owned()),
            ])
        );
    }

    #[test]
    fn a_missing_allow_list_is_an_error_naming_the_file() {
        let dir = crate::support::tree(&[]);
        let err = assert_err!(
            "the allow list of a root without the data file",
            allow_list(&dir.path().join(ALLOW_FILE))
        );
        assert_matches!("the error", err, UnsafeCratesError::Toml(_));
        assert_contains!(
            "what the error of a missing allow list says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn an_allow_list_that_is_not_toml_is_an_error_naming_the_file() {
        let err = assert_err!(
            "the allow list of a file that is not TOML",
            allow_list_of("[crates\n")
        );
        assert_matches!("the error", err, UnsafeCratesError::Toml(_));
        assert_contains!(
            "what the error of a file that is not TOML says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn a_file_without_a_crates_table_is_an_error() {
        for text in ["", "crates = \"rustix\"\n"] {
            let err = assert_err!(
                "the allow list of a file without a [crates] table",
                allow_list_of(text)
            );
            assert_matches!("the error", err, UnsafeCratesError::NoCrates);
            assert_contains!(
                "what the error of a file without a [crates] table says",
                "checks/unsafe-crates.toml",
                &err.to_string()
            );
        }
    }

    #[test]
    fn an_empty_crates_table_is_an_error() {
        let err = assert_err!(
            "the allow list of an empty [crates] table",
            allow_list_of("[crates]\n")
        );
        assert_matches!("the error", err, UnsafeCratesError::EmptyCrates);
        assert_contains!(
            "what the error of an empty [crates] table says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn a_top_level_key_other_than_crates_is_an_error() {
        let err = assert_err!(
            "the allow list with a top-level key other than [crates]",
            allow_list_of("extra = 1\n[crates]\nrustix = \"calls\"\n")
        );
        assert_matches!(
            "the error",
            err,
            UnsafeCratesError::UnexpectedKey { ref key } if key == "extra"
        );
        assert_contains!(
            "what the error of a top-level key other than [crates] says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn an_entry_with_no_reason_string_is_an_error_naming_the_crate() {
        let err = assert_err!(
            "the allow list with a non-string reason",
            allow_list_of("[crates]\nrustix = 3\n")
        );
        assert_matches!(
            "the error",
            err,
            UnsafeCratesError::NotString { ref krate } if krate == "rustix"
        );
        assert_contains!(
            "what the error of a non-string reason says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn an_empty_reason_is_an_error_naming_the_crate() {
        let err = assert_err!(
            "the allow list with an empty reason",
            allow_list_of("[crates]\nrustix = \"\"\n")
        );
        assert_matches!(
            "the error",
            err,
            UnsafeCratesError::EmptyReason { ref krate } if krate == "rustix"
        );
        assert_contains!(
            "what the error of an empty reason says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn a_whitespace_only_reason_is_an_error_naming_the_crate() {
        let err = assert_err!(
            "the allow list with a reason of only spaces",
            allow_list_of("[crates]\nrustix = \"   \"\n")
        );
        assert_matches!(
            "the error",
            err,
            UnsafeCratesError::EmptyReason { ref krate } if krate == "rustix"
        );
        assert_contains!(
            "what the error of a whitespace-only reason says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn an_entry_with_an_empty_name_is_an_error() {
        let err = assert_err!(
            "the allow list with an empty crate name",
            allow_list_of("[crates]\n\"\" = \"x\"\n")
        );
        assert_matches!("the error", err, UnsafeCratesError::EmptyName);
        assert_contains!(
            "what the error of an empty crate name says",
            "checks/unsafe-crates.toml",
            &err.to_string()
        );
    }

    #[test]
    fn an_unlisted_dependency_with_unsafe_is_refused() {
        let found = assert_ok!(
            "the check's refusals",
            check("wmonad-text", &text_with(&[("memchr", 3, 4)]), &allowed())
        );
        assert_eq!(
            found,
            [UnsafeCrates::NotListed {
                krate: "wmonad-text".to_owned(),
                dependency: "memchr".to_owned(),
                count: 7,
            }]
        );
    }

    #[test]
    fn unsafe_in_code_that_is_not_built_counts() {
        let found = assert_ok!(
            "the check's refusals",
            check("wmonad-text", &text_with(&[("memchr", 0, 1)]), &allowed())
        );
        assert_len!("the refusals of a dependency with unbuilt code", 1, &found);
    }

    #[test]
    fn a_listed_or_safe_dependency_passes() {
        let deps = [("rustix", 9, 0), ("tracing-log", 2, 0), ("thiserror", 0, 0)];
        assert_eq!(
            assert_ok!(
                "the check's refusals",
                check("wmonad-text", &text_with(&deps), &allowed())
            ),
            []
        );
        // Positive control: the same report refuses rustix off the list.
        let fewer: BTreeMap<String, String> =
            [("tracing-log".to_owned(), "logging".to_owned())].into();
        assert_len!(
            "the refusals of the same report with rustix off the list",
            1,
            &assert_ok!(
                "the check's refusals",
                check("wmonad-text", &text_with(&deps), &fewer)
            )
        );
    }

    #[test]
    fn a_workspace_dependency_is_checked_on_its_own() {
        let comp = id("wmonad-comp", "0.0.0", true);
        let text = report(&[
            scanned(
                &id("wmonad-compositor", "0.0.0", true),
                std::slice::from_ref(&comp),
                0,
                0,
            ),
            scanned(&comp, &[], 5, 0),
        ]);
        assert_eq!(
            assert_ok!(
                "the check's refusals",
                check("wmonad-compositor", &text, &allowed())
            ),
            []
        );
    }

    #[test]
    fn the_scanned_version_is_the_one_depended_on() {
        let old = id("memchr", "1.0.0", false);
        let new = id("memchr", "2.0.0", false);
        let text = report(&[
            scanned(
                &id("wmonad-text", "0.0.0", true),
                std::slice::from_ref(&new),
                0,
                0,
            ),
            scanned(&old, &[], 0, 0),
            scanned(&new, &[], 6, 0),
        ]);
        let found = assert_ok!(
            "the check's refusals",
            check("wmonad-text", &text, &allowed())
        );
        assert_matches!(
            "the refusals of a crate that depends on the newer version",
            found.as_slice(),
            [UnsafeCrates::NotListed { count: 6, .. }]
        );
    }

    #[test]
    fn a_dependency_with_no_counts_is_refused() {
        let missing = id("memchr", "1.0.0", false);
        let text = report(&[scanned(&id("wmonad-text", "0.0.0", true), &[missing], 0, 0)]);
        assert_eq!(
            assert_ok!(
                "the check's refusals",
                check("wmonad-text", &text, &allowed())
            ),
            [UnsafeCrates::NotCounted {
                krate: "wmonad-text".to_owned(),
                dependency: "memchr".to_owned(),
            }]
        );
    }

    #[test]
    fn a_report_without_the_crate_or_not_json_is_an_error() {
        let other = report(&[scanned(&id("wmonad-proto", "0.0.0", true), &[], 0, 0)]);
        assert_matches!(
            "the check of a report without the crate",
            check("wmonad-text", &other, &allowed()),
            Err(UnsafeCratesError::Report { .. })
        );
        // A registry crate of the same name is not the workspace crate.
        let impostor = report(&[scanned(&id("wmonad-text", "0.0.0", false), &[], 0, 0)]);
        assert_err!(
            "the check of a report with a registry crate of the same name",
            check("wmonad-text", &impostor, &allowed())
        );
        assert_matches!(
            "the check of a report that is not JSON",
            check("wmonad-text", "not json", &allowed()),
            Err(UnsafeCratesError::Report { .. })
        );
    }

    #[test]
    fn the_refusal_names_the_manifest_and_the_data_file() {
        let refusal = UnsafeCrates::NotListed {
            krate: "wmonad-text".to_owned(),
            dependency: "memchr".to_owned(),
            count: 2,
        };
        assert_eq!(
            refusal.place(),
            Place::File(PathBuf::from("crates/wmonad-text/Cargo.toml"))
        );
        assert_contains!(
            "what the refusal of an unlisted crate says",
            "depends on memchr, which has 2 `unsafe` items",
            &refusal.what()
        );
        let place = refusal.place();
        assert_eq!(
            Refusal::from(refusal).fix(),
            "Remove the dependency, use a crate without `unsafe`, or add an entry for this one, with its reason, to `checks/unsafe-crates.toml` in the pull request that adds it."
        );
        let uncounted = UnsafeCrates::NotCounted {
            krate: "wmonad-text".to_owned(),
            dependency: "memchr".to_owned(),
        };
        assert_eq!(uncounted.place(), place);
        assert_starts_with!(
            "what the refusal of an uncounted crate says",
            "cargo-geiger could not count the `unsafe` in memchr",
            &uncounted.what()
        );
    }

    #[test]
    fn the_tool_and_the_test_support_never_ship() {
        let dir = crate::support::tree(&[
            ("crates/check-engine/Cargo.toml", ""),
            ("crates/check-engine-test-support/Cargo.toml", ""),
            ("crates/test-assert/Cargo.toml", ""),
            ("crates/wmonad-comp/Cargo.toml", ""),
            ("crates/wmonad-test-support/Cargo.toml", ""),
            ("crates/xtask/Cargo.toml", ""),
        ]);
        assert_eq!(
            assert_ok!("the shipped crates", shipped(dir.path())),
            ["wmonad-comp"]
        );
    }

    /// A repository root with the data file, two shipped crates, the xtask
    /// tool and a folder that is no crate, and each shipped crate's saved
    /// report. Its wmonad-text depends on memchr with `memchr` unsafe items.
    #[track_caller]
    fn root_with_reports(memchr: u64) -> tempfile::TempDir {
        let dir = crate::support::tree(&[]);
        fake_root(dir.path(), memchr);
        dir
    }

    /// The report of each shipped crate of [`fake_root`], in the order the
    /// check scans them.
    fn reports(memchr: u64) -> [String; 2] {
        [
            report(&[scanned(&id("wmonad-proto", "0.0.0", true), &[], 0, 0)]),
            text_with(&[("memchr", memchr, 0)]),
        ]
    }

    /// Write [`root_with_reports`]'s files into `root`.
    #[track_caller]
    fn fake_root(root: &Path, memchr: u64) {
        for (path, text) in [
            (ALLOW_FILE, ALLOW_TOML),
            ("crates/wmonad-text/Cargo.toml", ""),
            ("crates/wmonad-proto/Cargo.toml", ""),
            ("crates/xtask/Cargo.toml", ""),
            ("crates/notes/README.md", ""),
        ] {
            write_file(&root.join(path), text);
        }
        let [proto, text] = reports(memchr);
        write_file(&root.join("wmonad-proto.json"), &proto);
        write_file(&root.join("wmonad-text.json"), &text);
    }

    /// The crate whose manifest a cargo-geiger call names.
    fn scanned_crate(program: &Program) -> String {
        let manifest = PathBuf::from(&program.args[2]);
        let folder = manifest.parent().and_then(Path::file_name);
        folder.map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    /// A runner whose cargo-geiger prints the report of the crate it scans.
    fn geiger(memchr: u64) -> Scripted {
        Scripted::new().answering(move |program| {
            let [proto, text] = reports(memchr);
            let report = if scanned_crate(program) == "wmonad-proto" {
                proto
            } else {
                text
            };
            Ran {
                code: Some(0),
                stdout: report,
                stderr: String::new(),
            }
        })
    }

    #[test]
    fn each_shipped_crate_is_scanned_and_tools_are_not() {
        let dir = root_with_reports(0);
        let runner = geiger(0);
        assert_eq!(
            assert_ok!("the run", run(&input(dir.path(), &runner), None)),
            []
        );
        let calls = runner.calls();
        let mut manifests: Vec<PathBuf> = calls
            .iter()
            .map(|call| {
                assert_eq!(call.name, "cargo");
                assert_eq!(call.args[..2], ["geiger", "--manifest-path"]);
                PathBuf::from(&call.args[2])
            })
            .collect();
        manifests.sort();
        // Each scan builds in a scratch folder of its own, gone after it.
        let targets: Vec<PathBuf> = calls
            .iter()
            .filter_map(|call| call.env.iter().find(|(name, _)| name == "CARGO_TARGET_DIR"))
            .map(|(_, target)| PathBuf::from(target))
            .collect();
        assert_len!("the scans' target folders", 2, &targets);
        assert_ne!(targets[0], targets[1]);
        assert_eq!(
            targets
                .iter()
                .map(|target| target.exists())
                .collect::<Vec<_>>(),
            [false, false]
        );
        assert_eq!(
            manifests,
            [
                std::path::absolute(dir.path().join("crates/wmonad-proto/Cargo.toml")).unwrap(),
                std::path::absolute(dir.path().join("crates/wmonad-text/Cargo.toml")).unwrap(),
            ]
        );
    }

    #[test]
    fn a_refusal_from_any_crate_is_reported() {
        let dir = root_with_reports(5);
        let found = assert_ok!("the run", run(&input(dir.path(), &geiger(5)), None));
        assert_matches!(
            "the refusals of a root whose text crate has an unlisted crate",
            found.as_slice(),
            [UnsafeCrates::NotListed { count: 5, .. }]
        );
    }

    #[test]
    fn a_failing_geiger_is_an_error() {
        let dir = root_with_reports(0);
        let failing = Scripted::new().answering(|program| {
            let proto = scanned_crate(program) == "wmonad-proto";
            Ran {
                code: Some(i32::from(proto)),
                stdout: reports(0)[1].clone(),
                stderr: if proto { "broken\n" } else { "" }.to_owned(),
            }
        });
        assert_matches!(
            "the run with a cargo that fails",
            run(&input(dir.path(), &failing), None),
            Err(UnsafeCratesError::Geiger { krate, reason })
                if krate == "wmonad-proto" && reason == "broken"
        );
        assert_matches!(
            "the run with a cargo that is not there",
            run(
                &input(dir.path(), &Scripted::new().cannot_start().cannot_start()),
                None
            ),
            Err(UnsafeCratesError::Geiger { .. })
        );
    }

    #[test]
    fn a_change_to_what_the_check_reads_runs_it() {
        for path in [
            "Cargo.lock",
            "Cargo.toml",
            "crates/wmonad-text/Cargo.toml",
            "checks/unsafe-crates.toml",
            "crates/xtask/src/checks/unsafe_crates.rs",
            "flake.lock",
        ] {
            assert!(touches(path), "{path}");
        }
        for path in [
            "crates/wmonad-text/src/lib.rs",
            "Cargo.toml.orig",
            "docs/agents/rust.md",
            "docs/agents/haskell.md",
        ] {
            assert!(!touches(path), "{path}");
        }
    }

    #[test]
    fn waits_since_a_base_it_runs_only_on_a_relevant_change() {
        let repo = Repo::init();
        let dir = repo.path();
        fake_root(dir, 5);
        repo.commit(&[], "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        repo.commit(&[("crates/wmonad-text/src/lib.rs", "//\n")], "code");
        let skipped = Scripted::new();
        assert_eq!(
            assert_ok!("the run", run(&input(dir, &skipped), Some("master"))),
            []
        );
        assert_eq!(skipped.calls(), []);
        repo.commit(
            &[("crates/wmonad-text/Cargo.toml", "[package]\n")],
            "manifest",
        );
        assert_len!(
            "the refusals since a base once a manifest changed",
            1,
            &assert_ok!("the run", run(&input(dir, &geiger(5)), Some("master")))
        );
        assert_err!(
            "the run since a base that is not there",
            run(&input(dir, &Scripted::new()), Some("no-such-base"))
        );
    }

    #[test]
    fn saved_reports_are_read_by_crate_name() {
        let dir = root_with_reports(4);
        let options = Options::new().with(REPORTS.name, dir.path());
        let no_geiger = Scripted::new();
        let saved = Input {
            root: dir.path(),
            runner: &no_geiger,
            options: &options,
        };
        let found = assert_ok!("the run", run(&saved, None));
        assert_matches!(
            "the refusals read from the saved reports",
            found.as_slice(),
            [UnsafeCrates::NotListed { count: 4, .. }]
        );
        // A missing report is an error, not a pass.
        fs::remove_file(dir.path().join("wmonad-proto.json")).unwrap();
        assert_matches!(
            "the run with a saved report missing",
            run(&saved, None),
            Err(UnsafeCratesError::Read(_))
        );
        assert_eq!(no_geiger.calls(), []);
    }

    #[test]
    fn a_build_dependency_with_unsafe_is_refused() {
        let dep = id("cc", "1.0.0", false);
        let root = scanned(&id("wmonad-text", "0.0.0", true), &[], 0, 0).replace(
            r#""build_dependencies": []"#,
            &format!(r#""build_dependencies": [{dep}]"#),
        );
        let text = report(&[root, scanned(&dep, &[], 2, 0)]);
        let found = assert_ok!(
            "the check's refusals",
            check("wmonad-text", &text, &allowed())
        );
        assert_matches!(
            "the refusals of a build dependency with the word",
            found.as_slice(),
            [UnsafeCrates::NotListed { dependency, .. }] if dependency == "cc"
        );
    }
}
