//! Runs of failures at one log site, logged once and counted: a site
//! that fails every frame, such as a draw, does not log one line a
//! frame. The first failure of a run logs. Repeats are counted. One
//! second with no repeat ends the run, and the caller logs how many
//! failures it held. The run ends on time, never on a count of good
//! frames: refresh rates run from 60 to over 500 a second, so a good
//! frame says nothing about how long the site has been quiet.
//!
//! [`FailureStreak`] reads the compositor's one [`Clock`]. Call
//! [`FailureStreak::check`] on each turn before
//! [`FailureStreak::failed`], so a run that has gone quiet ends before
//! a new failure joins it. Nothing here drops a line: a first failure
//! always logs, and every run ends with its count.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::clock::Clock;

/// How long a run of failures at one log site stays open with no
/// repeat: a second.
pub const FAILURE_QUIET: Duration = Duration::from_secs(1);

/// One run of failures at one log site, ended by [`FailureStreak::check`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreakEnded {
    /// The log site the run was at.
    pub site: &'static str,
    /// How many failures the run held, the first included.
    pub failures: u64,
}

/// One open run: when its last failure came, and how many it held.
#[derive(Clone, Copy, Debug)]
struct Run {
    last: Duration,
    failures: u64,
}

/// Runs of failures at each log site, by site.
pub struct FailureStreak {
    clock: Arc<dyn Clock>,
    runs: BTreeMap<&'static str, Run>,
}

impl fmt::Debug for FailureStreak {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FailureStreak")
            .field("runs", &self.runs)
            .finish_non_exhaustive()
    }
}

impl FailureStreak {
    /// A streak with no runs, timing itself on `clock`.
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            runs: BTreeMap::new(),
        }
    }

    /// Count a failure at `site`, and return whether it is the first of
    /// its run, so the caller logs it. Repeats return false and are only
    /// counted. Call [`FailureStreak::check`] before this on each turn.
    pub fn failed(&mut self, site: &'static str) -> bool {
        let now = self.clock.mono();
        if let Some(run) = self.runs.get_mut(site) {
            run.last = now;
            run.failures = run.failures.saturating_add(1);
            false
        } else {
            self.runs.insert(
                site,
                Run {
                    last: now,
                    failures: 1,
                },
            );
            true
        }
    }

    /// End every run quiet for [`FAILURE_QUIET`], and return them in
    /// site order. A run still quiet ends once: it is gone from the
    /// streak, so a later failure at its site starts a new run.
    pub fn check(&mut self) -> Vec<StreakEnded> {
        let now = self.clock.mono();
        let mut ended = Vec::new();
        self.runs.retain(|site, run| {
            if run.last.saturating_add(FAILURE_QUIET) <= now {
                ended.push(StreakEnded {
                    site,
                    failures: run.failures,
                });
                false
            } else {
                true
            }
        });
        ended
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use jiff::Timestamp;

    use super::{FailureStreak, StreakEnded};
    use crate::clock::Clock;

    /// A clock tests move by hand, sharing one time through clones. A
    /// local one, not test-support's: a unit test in this crate sees a
    /// second copy of the crate under test, so test-support's clock
    /// implements the other copy's `Clock`.
    #[derive(Clone, Debug, Default)]
    struct FakeClock(Arc<Mutex<Duration>>);

    impl FakeClock {
        fn advance(&self, by: Duration) {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) += by;
        }
    }

    impl Clock for FakeClock {
        fn mono(&self) -> Duration {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn wall(&self) -> Timestamp {
            Timestamp::UNIX_EPOCH
        }
    }

    fn streak() -> (FailureStreak, FakeClock) {
        let clock = FakeClock::default();
        (FailureStreak::new(Arc::new(clock.clone())), clock)
    }

    fn ended(site: &'static str, failures: u64) -> StreakEnded {
        StreakEnded { site, failures }
    }

    #[test]
    fn a_runs_first_failure_logs_and_its_repeats_do_not() {
        let (mut streak, clock) = streak();
        assert!(streak.failed("draw"), "the first failure of a run logs");
        assert!(!streak.failed("draw"), "a repeat is counted, not logged");
        assert!(!streak.failed("draw"), "a third failure is counted too");
        assert_eq!(streak.check(), Vec::new(), "no quiet time has passed");
        clock.advance(Duration::from_millis(999));
        assert_eq!(streak.check(), Vec::new(), "999 ms is not a second");
        clock.advance(Duration::from_millis(1));
        assert_eq!(
            streak.check(),
            vec![ended("draw", 3)],
            "the run ends one second after its last failure"
        );
        // Positive control: the run is gone, so it is not reported again.
        assert_eq!(streak.check(), Vec::new(), "an ended run stays ended");
    }

    #[test]
    fn a_failure_after_a_run_ends_starts_a_new_run() {
        let (mut streak, clock) = streak();
        assert!(streak.failed("draw"));
        assert!(!streak.failed("draw"));
        clock.advance(Duration::from_secs(1));
        assert_eq!(streak.check(), vec![ended("draw", 2)]);
        assert!(streak.failed("draw"), "the first failure of a new run logs");
        assert!(!streak.failed("draw"));
        clock.advance(Duration::from_secs(1));
        assert_eq!(streak.check(), vec![ended("draw", 2)]);
    }

    #[test]
    fn each_log_site_keeps_its_own_run() {
        let (mut streak, clock) = streak();
        assert!(streak.failed("draw"), "draw's first failure logs");
        assert!(streak.failed("bind"), "bind's first failure logs too");
        assert!(!streak.failed("draw"), "draw's repeat is counted");
        clock.advance(Duration::from_millis(500));
        assert!(!streak.failed("bind"), "bind's repeat is counted");
        clock.advance(Duration::from_millis(500));
        // Draw has been quiet a second; bind, 500 ms.
        assert_eq!(streak.check(), vec![ended("draw", 2)]);
        clock.advance(Duration::from_millis(500));
        assert_eq!(streak.check(), vec![ended("bind", 2)]);
    }

    #[test]
    fn a_repeat_extends_a_run_from_the_repeat() {
        let (mut streak, clock) = streak();
        assert!(streak.failed("draw"));
        clock.advance(Duration::from_millis(900));
        assert!(!streak.failed("draw"));
        clock.advance(Duration::from_millis(900));
        assert_eq!(
            streak.check(),
            Vec::new(),
            "900 ms since the repeat is not a second"
        );
        clock.advance(Duration::from_millis(100));
        assert_eq!(streak.check(), vec![ended("draw", 2)]);
    }

    #[test]
    fn check_with_no_run_ends_nothing() {
        let (mut streak, _) = streak();
        assert_eq!(streak.check(), Vec::new());
        // Positive control: a failure after an empty check still logs.
        assert!(streak.failed("draw"));
    }
}
