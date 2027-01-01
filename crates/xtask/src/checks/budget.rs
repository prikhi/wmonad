//! `budget`: run a test tier and fail it when it takes too long
//! (`docs/agents/testing.md`, "Time budgets").
//!
//! Runs a command, then fails if it took more than 150% of its tier's
//! budget in `checks/test-budgets.toml`. A slow suite fails on its own, so
//! it is fixed before it grows. Exits with the command's exit code when the
//! command fails.
//!
//! A tier is a number of seconds, or `{ base = S, per-unit = S }` for a run
//! whose size the caller counts with `--units`, such as the mutants of a
//! diff. Its budget is then the base and the per-unit time for each unit.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::files::{self, ReadError, TomlError};
use check_engine::{Place, Refusal};

/// A run fails past this many times its budget.
pub(crate) const LIMIT: f64 = 1.5;

/// A tier's budget as written: a whole number or a decimal of seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Seconds {
    /// A whole number, such as `60`.
    Whole(i64),
    /// A decimal, such as `60.5`.
    Decimal(f64),
}

impl Seconds {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a budget in seconds is far below the 2^53 where f64 loses whole numbers"
    )]
    const fn value(self) -> f64 {
        match self {
            Self::Whole(n) => n as f64,
            Self::Decimal(x) => x,
        }
    }

    /// The budget as Python prints it: `60` or `60.5`, and `60.0` for a
    /// whole decimal.
    fn written(self) -> String {
        match self {
            Self::Whole(n) => n.to_string(),
            Self::Decimal(x) if x.fract() == 0.0 => format!("{x:.1}"),
            Self::Decimal(x) => x.to_string(),
        }
    }
}

/// A tier as written: a fixed budget, or one that grows with the units the
/// caller counts.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Allowance {
    /// A number of seconds.
    Fixed(Seconds),
    /// The base, and the time for each unit, in seconds.
    Scaled {
        /// The seconds a run of no units takes.
        base: f64,
        /// The seconds each unit adds.
        per_unit: f64,
    },
}

impl Allowance {
    /// The budget of a run of `units`, or `None` when the tier and the
    /// units do not fit: a scaled tier needs units, a fixed one takes none.
    fn budget(self, units: Option<u32>) -> Option<Seconds> {
        match (self, units) {
            (Self::Fixed(seconds), None) => Some(seconds),
            (Self::Scaled { base, per_unit }, Some(units)) => {
                let total = per_unit.mul_add(f64::from(units), base);
                Some(Seconds::Decimal((total * 10.0).round() / 10.0))
            }
            (Self::Fixed(_), Some(_)) | (Self::Scaled { .. }, None) => None,
        }
    }
}

/// Whether a run that took `took` broke `budget`.
pub(crate) fn over(took: Duration, budget: Seconds) -> bool {
    took.as_secs_f64() > LIMIT * budget.value()
}

/// A tier that has no budget, or a run over its budget.
#[derive(Debug, PartialEq)]
pub(crate) enum Budget {
    /// The tier is not in the budgets file.
    NoTier {
        /// The tier asked for.
        tier: String,
        /// The tiers the file has.
        known: Vec<String>,
        /// The budgets file's name.
        file: String,
    },
    /// The run took longer than the limit.
    Over {
        /// The tier.
        tier: String,
        /// How long the run took.
        took: Duration,
        /// The tier's budget.
        budget: Seconds,
    },
}

impl From<Budget> for Refusal {
    fn from(found: Budget) -> Self {
        Self::new(Place::Nowhere, found.what(), found.fix())
    }
}

impl Budget {
    /// What is wrong, as a sentence.
    pub(crate) fn what(&self) -> String {
        match self {
            Self::NoTier { tier, .. } => format!("the tier '{tier}' has no budget."),
            Self::Over { tier, took, budget } => format!(
                "the {tier} tier took {:.0} s; its budget is {} s and the limit is {:.0} s.",
                took.as_secs_f64(),
                budget.written(),
                LIMIT * budget.value()
            ),
        }
    }

    /// How to fix it, as a sentence.
    pub(crate) fn fix(&self) -> String {
        match self {
            Self::NoTier { known, file, .. } => {
                format!("Add it to {file}, or use one of: {}.", known.join(", "))
            }
            Self::Over { .. } => "Find the slow tests (nextest prints SLOW) and speed them up, or move them to a later tier.".to_owned(),
        }
    }
}

/// Why the budgets file gave no tiers.
#[derive(Debug, Error)]
pub(crate) enum TiersError {
    /// The budgets file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The budgets file could not be read, or is not TOML.
    #[error(transparent)]
    Toml(#[from] TomlError),
    /// The budgets file has no `[tiers]` table.
    #[error("{0} has no [tiers] table")]
    NoTiers(PathBuf),
    /// The tier asked for has a budget that is no number of seconds and
    /// no table of `base` and `per-unit`.
    #[error("{path} gives the tier '{tier}' a budget that is no number of seconds")]
    NotSeconds {
        /// The budgets file.
        path: PathBuf,
        /// The tier.
        tier: String,
    },
    /// The tier grows with the size of the run, and no `--units` was given.
    #[error("the tier '{0}' grows with the size of the run: give its size with --units")]
    NeedsUnits(String),
    /// The tier has a fixed budget, and `--units` was given.
    #[error("the tier '{0}' has a fixed budget: run it without --units")]
    TakesNoUnits(String),
}

/// Why the command could not run.
#[derive(Debug, Error)]
pub(crate) enum StartError {
    /// No command was given.
    #[error("no command to run after --")]
    NoCommand,
    /// The command could not start.
    #[error("could not run {command}: {source}")]
    Start {
        /// The command.
        command: String,
        /// What failed.
        source: io::Error,
    },
}

/// Why `budget` could not run.
#[derive(Debug, Error)]
pub(crate) enum BudgetError {
    /// The budgets file gave no tiers.
    #[error(transparent)]
    Tiers(#[from] TiersError),
    /// The command could not run.
    #[error(transparent)]
    Start(#[from] StartError),
}

/// How a budgeted run ended.
#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    /// The command passed; the refusals say whether it was too slow.
    Ran(Vec<Budget>),
    /// The command failed with this exit code; it is passed on.
    Failed(u8),
}

/// Run `command` under `tier`'s budget in `budgets`, for a run of `units`
/// when the tier grows with them.
///
/// # Errors
///
/// Fails when the budgets file has no tiers, the units do not fit the
/// tier, or the command cannot start.
pub(crate) fn run(
    budgets: &Path,
    tier: &str,
    units: Option<u32>,
    command: &[String],
) -> Result<Outcome, BudgetError> {
    let tiers = tiers(budgets)?;
    let Some(&written) = tiers.get(tier) else {
        let file = budgets
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        return Ok(Outcome::Ran(vec![Budget::NoTier {
            tier: tier.to_owned(),
            known: tiers.into_keys().collect(),
            file,
        }]));
    };
    let allowance = written.ok_or_else(|| TiersError::NotSeconds {
        path: budgets.to_path_buf(),
        tier: tier.to_owned(),
    })?;
    let budget = allowance.budget(units).ok_or_else(|| match allowance {
        Allowance::Fixed(_) => TiersError::TakesNoUnits(tier.to_owned()),
        Allowance::Scaled { .. } => TiersError::NeedsUnits(tier.to_owned()),
    })?;
    let Some((program, args)) = command.split_first() else {
        return Err(StartError::NoCommand.into());
    };
    let (status, took) = time_command(program, args, command)?;
    if !status.success() {
        // A command killed by signal N exits as Python's script did:
        // with 256 - N.
        let code = status
            .code()
            .or_else(|| status.signal().map(|n| 256 - n))
            .and_then(|c| u8::try_from(c).ok())
            .unwrap_or(1);
        return Ok(Outcome::Failed(code));
    }
    Ok(Outcome::Ran(if over(took, budget) {
        vec![Budget::Over {
            tier: tier.to_owned(),
            took,
            budget,
        }]
    } else {
        Vec::new()
    }))
}

/// Run `program` with `args` and how long it took. The one place
/// xtask reads real time, which does not depend on `wmonad-comp`.
///
/// # Errors
///
/// Fails when the command cannot start.
#[expect(
    clippy::disallowed_methods,
    reason = "real time: xtask's one timing helper, which does not depend on wmonad-comp"
)]
fn time_command(
    program: &str,
    args: &[String],
    command: &[String],
) -> Result<(ExitStatus, Duration), BudgetError> {
    let start = Instant::now();
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|source| StartError::Start {
            command: command.join(" "),
            source,
        })?;
    Ok((status, start.elapsed()))
}

/// The `[tiers]` table: each tier's budget, sorted by name, or `None`
/// for a budget that is no number of seconds and no scaled table.
fn tiers(budgets: &Path) -> Result<BTreeMap<String, Option<Allowance>>, TiersError> {
    let table = files::read_toml(budgets)?;
    let tiers = table
        .get("tiers")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| TiersError::NoTiers(budgets.to_path_buf()))?;
    Ok(tiers
        .iter()
        .map(|(name, value)| {
            let allowance = match value {
                toml::Value::Table(scaled) => {
                    let part = |key| scaled.get(key).and_then(seconds).map(Seconds::value);
                    match (part("base"), part("per-unit"), scaled.len()) {
                        (Some(base), Some(per_unit), 2) => {
                            Some(Allowance::Scaled { base, per_unit })
                        }
                        _ => None,
                    }
                }
                other => seconds(other).map(Allowance::Fixed),
            };
            (name.clone(), allowance)
        })
        .collect())
}

/// A number of seconds as written, if `value` is one.
const fn seconds(value: &toml::Value) -> Option<Seconds> {
    match value {
        toml::Value::Integer(n) => Some(Seconds::Whole(*n)),
        toml::Value::Float(x) => Some(Seconds::Decimal(*x)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_matches, assert_one, assert_starts_with};

    use super::*;

    const BUDGETS: &str = "[tiers]\nquick = 60\nnone = 0\n";

    fn command(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    /// Run `args` under `tier` with the test budgets.
    #[track_caller]
    fn budgeted(tier: &str, args: &[&str]) -> Outcome {
        let dir = crate::support::tree(&[("test-budgets.toml", BUDGETS)]);
        let budgets = dir.path().join("test-budgets.toml");
        run(&budgets, tier, None, &command(args)).unwrap()
    }

    /// A budgets file with `text`, and the scratch folder that holds it.
    fn budgets_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = crate::support::tree(&[("b.toml", text)]);
        let path = dir.path().join("b.toml");
        (dir, path)
    }

    #[test]
    fn waits_a_run_inside_its_budget_passes() {
        assert_eq!(budgeted("quick", &["true"]), Outcome::Ran(Vec::new()));
    }

    #[test]
    fn waits_a_run_over_a_budget_of_zero_is_refused() {
        let found = assert_matches!(
            "the outcome of a passing run under a budget of zero",
            budgeted("none", &["true"]),
            Outcome::Ran(found) => found
        );
        let only = assert_one!("the refusals of a run under a budget of zero", found);
        assert_starts_with!(
            "what the refusal says",
            "the none tier took 0 s; its budget is 0 s",
            &only.what()
        );
    }

    #[test]
    fn an_unknown_tier_is_refused_and_runs_nothing() {
        let found = assert_matches!(
            "the outcome of a run under a tier that is not there",
            budgeted("nosuch", &["false"]),
            Outcome::Ran(found) => found
        );
        assert_eq!(
            found.into_iter().map(Refusal::from).collect::<Vec<_>>(),
            [Refusal::new(
                Place::Nowhere,
                "the tier 'nosuch' has no budget.",
                "Add it to test-budgets.toml, or use one of: none, quick."
            )]
        );
    }

    #[test]
    fn waits_a_failing_command_passes_its_exit_code_on() {
        assert_eq!(
            budgeted("quick", &["sh", "-c", "echo boom; exit 3"]),
            Outcome::Failed(3)
        );
    }

    #[test]
    fn a_command_that_cannot_start_is_an_error() {
        let (_dir, budgets) = budgets_file(BUDGETS);
        assert_matches!(
            "the run of a program that is not there",
            run(&budgets, "quick", None, &command(&["/no/such/program"])),
            Err(BudgetError::Start(StartError::Start { .. }))
        );
    }

    #[test]
    fn waits_a_decimal_budget_counts() {
        let (_dir, budgets) = budgets_file("[tiers]\nquick = 60.5\n");
        assert_eq!(
            run(&budgets, "quick", None, &command(&["true"])).unwrap(),
            Outcome::Ran(Vec::new())
        );
    }

    #[test]
    fn waits_a_command_killed_by_a_signal_exits_as_python_did() {
        assert_eq!(
            budgeted("quick", &["sh", "-c", "kill -9 $$"]),
            Outcome::Failed(247)
        );
    }

    #[test]
    fn no_command_is_an_error() {
        let (_dir, budgets) = budgets_file(BUDGETS);
        assert_matches!(
            "the run of no command",
            run(&budgets, "quick", None, &[]),
            Err(BudgetError::Start(StartError::NoCommand))
        );
    }

    #[test]
    fn over_is_past_150_percent() {
        assert!(!over(Duration::from_secs(90), Seconds::Whole(60)));
        assert!(over(Duration::from_secs(91), Seconds::Whole(60)));
        assert!(over(Duration::from_millis(1), Seconds::Whole(0)));
    }

    #[test]
    fn times_print_as_python_prints_them() {
        // Python: f"{2.5:.0f}" == "2" and f"{3.5:.0f}" == "4".
        assert_eq!(format!("{:.0}", 2.5_f64), "2");
        assert_eq!(format!("{:.0}", 3.5_f64), "4");
        assert_eq!(Seconds::Whole(60).written(), "60");
        assert_eq!(Seconds::Decimal(60.0).written(), "60.0");
        assert_eq!(Seconds::Decimal(60.5).written(), "60.5");
        assert_eq!(Seconds::Decimal(60.25).written(), "60.25");
        let over = Budget::Over {
            tier: "quick".to_owned(),
            took: Duration::from_millis(181_400),
            budget: Seconds::Whole(120),
        };
        assert_eq!(
            over.what(),
            "the quick tier took 181 s; its budget is 120 s and the limit is 180 s."
        );
    }

    #[test]
    fn a_budgets_file_without_tiers_is_an_error() {
        let (_dir, budgets) = budgets_file("[properties]\nmax-cases = 1\n");
        assert_matches!(
            "the run with a budgets file that has no tiers",
            run(&budgets, "quick", None, &command(&["true"])),
            Err(BudgetError::Tiers(TiersError::NoTiers(_)))
        );
    }

    #[test]
    fn waits_only_the_tier_asked_for_must_be_seconds() {
        let (_dir, budgets) = budgets_file("[tiers]\nquick = 60\nodd = \"soon\"\n");
        assert_eq!(
            run(&budgets, "quick", None, &command(&["true"])).unwrap(),
            Outcome::Ran(Vec::new())
        );
        assert_matches!(
            "the run under a tier whose budget is a text",
            run(&budgets, "odd", None, &command(&["true"])),
            Err(BudgetError::Tiers(TiersError::NotSeconds { .. }))
        );
    }

    #[test]
    fn waits_a_scaled_tier_takes_its_budget_from_the_units() {
        let (_dir, budgets) = budgets_file(
            "[tiers]\nnone = { base = 0, per-unit = 0 }\nample = { base = 0, per-unit = 60 }\n",
        );
        assert_eq!(
            run(&budgets, "ample", Some(2), &command(&["true"])).unwrap(),
            Outcome::Ran(Vec::new())
        );
        let found = assert_matches!(
            "the outcome of a run under a scaled budget of zero",
            run(&budgets, "none", Some(5), &command(&["true"])).unwrap(),
            Outcome::Ran(found) => found
        );
        let only = assert_one!("the refusals under a scaled budget of zero", found);
        assert_starts_with!(
            "what the refusal says",
            "the none tier took 0 s; its budget is 0.0 s",
            &only.what()
        );
    }

    #[test]
    fn a_scaled_budget_is_its_base_and_each_unit_s_time() {
        let scaled = Allowance::Scaled {
            base: 15.0,
            per_unit: 0.6,
        };
        assert_eq!(scaled.budget(Some(152)), Some(Seconds::Decimal(106.2)));
        assert_eq!(scaled.budget(Some(0)), Some(Seconds::Decimal(15.0)));
        assert_eq!(scaled.budget(None), None);
        let fixed = Allowance::Fixed(Seconds::Whole(120));
        assert_eq!(fixed.budget(None), Some(Seconds::Whole(120)));
        assert_eq!(fixed.budget(Some(3)), None);
    }

    #[test]
    fn units_must_fit_the_tier() {
        let (_dir, budgets) = budgets_file(
            "[tiers]\nquick = 60\nmutants = { base = 15, per-unit = 0.6 }\nodd = { base = 15 }\n",
        );
        assert_matches!(
            "a fixed tier with units",
            run(&budgets, "quick", Some(3), &command(&["true"])),
            Err(BudgetError::Tiers(TiersError::TakesNoUnits(_)))
        );
        assert_matches!(
            "a scaled tier with no units",
            run(&budgets, "mutants", None, &command(&["true"])),
            Err(BudgetError::Tiers(TiersError::NeedsUnits(_)))
        );
        assert_matches!(
            "a table without its per-unit time",
            run(&budgets, "odd", Some(3), &command(&["true"])),
            Err(BudgetError::Tiers(TiersError::NotSeconds { .. }))
        );
    }
}
