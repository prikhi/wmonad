//! Runs a repository's checks from one registry (ADR 0037).
//!
//! The crate has two layers. The lower one is the outcome: a typed
//! [`Refusal`], the [`Report`] of a run with its exit code, and the
//! [`Runner`] that starts outside programs. Any repository task can use it.
//! The upper one is the registry: a list of [`Entry`] values, one per check,
//! each with its kind and its files. [`cli`] turns the list into the `check`
//! command, and [`hooks`] writes the git hooks from it.
//!
//! The crate depends on nothing of the repository it checks. Paths, limits
//! and rule files are data in the entries.

#![forbid(unsafe_code)]

pub mod cli;
mod console;
pub mod files;
pub mod hooks;
pub mod refusal;
pub mod registry;
pub mod report;
pub mod runner;
#[cfg(test)]
mod testing;

pub use refusal::{CouldNotRun, Detail, Place, Refusal, refusals};
pub use registry::{Entry, FilesCheck, Input, Kind, Rules, Scope};
pub use report::{Outcome, Report};
pub use runner::{Program, Ran, RunError, Runner, System};
