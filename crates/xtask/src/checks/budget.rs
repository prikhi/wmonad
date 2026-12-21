//! `budget`: run a test tier and fail it when it takes too long
//! (`docs/agents/testing.md`, "Time budgets").
//!
//! Runs a command, then fails if it took more than 150% of its tier's
//! budget in `checks/test-budgets.toml`. A slow suite fails on its own, so
//! it is fixed before it grows. Exits with the command's exit code when the
//! command fails.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::files::{self, ReadError};
use crate::refusal::Refusal;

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

impl Refusal for Budget {
    const CHECK: &'static str = "budget";

    fn what(&self) -> String {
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

    fn fix(&self) -> String {
        match self {
            Self::NoTier { known, file, .. } => {
                format!("Add it to {file}, or use one of: {}.", known.join(", "))
            }
            Self::Over { .. } => "Find the slow tests (nextest prints SLOW) and speed them up, or move them to a later tier. Rules: docs/agents/testing.md.".to_owned(),
        }
    }
}

/// Why the budgets file gave no tiers.
#[derive(Debug, Error)]
pub(crate) enum TiersError {
    /// The budgets file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The budgets file is not TOML.
    #[error("{path} is not TOML: {source}")]
    Toml {
        /// The budgets file.
        path: PathBuf,
        /// What failed.
        source: toml::de::Error,
    },
    /// The budgets file has no `[tiers]` table.
    #[error("{0} has no [tiers] table")]
    NoTiers(PathBuf),
    /// The tier asked for has a budget that is no number of seconds.
    #[error("{path} gives the tier '{tier}' a budget that is no number of seconds")]
    NotSeconds {
        /// The budgets file.
        path: PathBuf,
        /// The tier.
        tier: String,
    },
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

/// Run `command` under `tier`'s budget in `budgets`.
///
/// # Errors
///
/// Fails when the budgets file has no tiers, or the command cannot start.
pub(crate) fn run(budgets: &Path, tier: &str, command: &[String]) -> Result<Outcome, BudgetError> {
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
    let budget = written.ok_or_else(|| TiersError::NotSeconds {
        path: budgets.to_path_buf(),
        tier: tier.to_owned(),
    })?;
    let Some((program, args)) = command.split_first() else {
        return Err(StartError::NoCommand.into());
    };
    let start = Instant::now();
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|source| StartError::Start {
            command: command.join(" "),
            source,
        })?;
    let took = start.elapsed();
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

/// The `[tiers]` table: each tier's budget, sorted by name, or `None`
/// for a budget that is no number of seconds.
fn tiers(budgets: &Path) -> Result<BTreeMap<String, Option<Seconds>>, TiersError> {
    let table: toml::Table = files::read(budgets)?
        .parse()
        .map_err(|source| TiersError::Toml {
            path: budgets.to_path_buf(),
            source,
        })?;
    let tiers = table
        .get("tiers")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| TiersError::NoTiers(budgets.to_path_buf()))?;
    Ok(tiers
        .iter()
        .map(|(name, value)| {
            let seconds = match value {
                toml::Value::Integer(n) => Some(Seconds::Whole(*n)),
                toml::Value::Float(x) => Some(Seconds::Decimal(*x)),
                _ => None,
            };
            (name.clone(), seconds)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const BUDGETS: &str = "[tiers]\nquick = 60\nnone = 0\n";

    fn command(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    /// Run `args` under `tier` with the test budgets.
    fn budgeted(tier: &str, args: &[&str]) -> Outcome {
        let dir = tempfile::tempdir().unwrap();
        let budgets = dir.path().join("test-budgets.toml");
        fs::write(&budgets, BUDGETS).unwrap();
        run(&budgets, tier, &command(args)).unwrap()
    }

    #[test]
    fn waits_a_run_inside_its_budget_passes() {
        assert_eq!(budgeted("quick", &["true"]), Outcome::Ran(Vec::new()));
    }

    #[test]
    fn waits_a_run_over_a_budget_of_zero_is_refused() {
        let Outcome::Ran(found) = budgeted("none", &["true"]) else {
            unreachable!("true passes")
        };
        assert_eq!(found.len(), 1);
        assert!(
            found[0]
                .what()
                .starts_with("the none tier took 0 s; its budget is 0 s"),
            "{found:?}"
        );
    }

    #[test]
    fn an_unknown_tier_is_refused_and_runs_nothing() {
        let found = budgeted("nosuch", &["false"]);
        let Outcome::Ran(found) = found else {
            unreachable!("refused before running")
        };
        assert_eq!(
            Budget::stderr(&found),
            "\nbudget: the tier 'nosuch' has no budget.\n    Add it to test-budgets.toml, or use one of: none, quick.\n"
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
        let dir = tempfile::tempdir().unwrap();
        let budgets = dir.path().join("b.toml");
        fs::write(&budgets, BUDGETS).unwrap();
        let err = run(&budgets, "quick", &command(&["/no/such/program"])).unwrap_err();
        assert!(
            matches!(err, BudgetError::Start(StartError::Start { .. })),
            "{err}"
        );
    }

    #[test]
    fn waits_a_decimal_budget_counts() {
        let dir = tempfile::tempdir().unwrap();
        let budgets = dir.path().join("b.toml");
        fs::write(&budgets, "[tiers]\nquick = 60.5\n").unwrap();
        assert_eq!(
            run(&budgets, "quick", &command(&["true"])).unwrap(),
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
        let dir = tempfile::tempdir().unwrap();
        let budgets = dir.path().join("b.toml");
        fs::write(&budgets, BUDGETS).unwrap();
        assert!(matches!(
            run(&budgets, "quick", &[]),
            Err(BudgetError::Start(StartError::NoCommand))
        ));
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
        let dir = tempfile::tempdir().unwrap();
        let budgets = dir.path().join("b.toml");
        fs::write(&budgets, "[properties]\nmax-cases = 1\n").unwrap();
        assert!(matches!(
            run(&budgets, "quick", &command(&["true"])),
            Err(BudgetError::Tiers(TiersError::NoTiers(_)))
        ));
    }

    #[test]
    fn waits_only_the_tier_asked_for_must_be_seconds() {
        let dir = tempfile::tempdir().unwrap();
        let budgets = dir.path().join("b.toml");
        fs::write(&budgets, "[tiers]\nquick = 60\nodd = \"soon\"\n").unwrap();
        assert_eq!(
            run(&budgets, "quick", &command(&["true"])).unwrap(),
            Outcome::Ran(Vec::new())
        );
        assert!(matches!(
            run(&budgets, "odd", &command(&["true"])),
            Err(BudgetError::Tiers(TiersError::NotSeconds { .. }))
        ));
    }
}
