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
//! a new failure joins it. Arm a wake for [`FailureStreak::next_deadline`]
//! on a failure, so a run with no failure after it still ends on time,
//! and call [`FailureStreak::end_all`] at teardown. Nothing here drops a
//! line: a first failure always logs, and every run ends with its count.
//!
//! [`FailureWake`] is the whole helper for a caller: it keeps the
//! streak, arms a [`ClockTimer`] wake for the next deadline on each
//! failure, logs each run's count when the wake, a turn's check or
//! teardown ends it, and warns once per run when arming the wake
//! itself fails. The caller gives it those lines as a [`StreakLog`],
//! so they log under the caller's own target, beside its first
//! failure's line.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::clock::Clock;
use crate::wm::clock_timer::ClockTimer;
use smithay::reexports::calloop::{Error as LoopError, LoopHandle};

/// How long a run of failures at one log site stays open with no
/// repeat: a second.
pub const FAILURE_QUIET: Duration = Duration::from_secs(1);

/// The lines a [`FailureWake`] logs, written in the caller's module so
/// they carry its target: a filter that shows a site's first failure
/// shows its count too.
#[derive(Clone, Copy, Debug)]
pub struct StreakLog {
    /// Log one run that ended, with its site and count.
    pub ended: fn(&StreakEnded),
    /// Warn that the wake for a run's end could not be armed.
    pub wake_failed: fn(&LoopError),
}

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

    /// The time the next run goes quiet, or none when no run is open.
    /// A caller arms a wake for it, so a run ends on time even when no
    /// failure comes after it.
    #[must_use]
    pub fn next_deadline(&self) -> Option<Duration> {
        self.runs
            .values()
            .map(|run| run.last.saturating_add(FAILURE_QUIET))
            .min()
    }

    /// End every open run, quiet or not, and return them in site
    /// order. A caller uses it at teardown, when no wake will come
    /// after the run's last failure.
    pub fn end_all(&mut self) -> Vec<StreakEnded> {
        std::mem::take(&mut self.runs)
            .into_iter()
            .map(|(site, run)| StreakEnded {
                site,
                failures: run.failures,
            })
            .collect()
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

/// A [`FailureStreak`] with a wake that ends each run on time.
///
/// A failure arms a [`ClockTimer`] wake for the run's quiet deadline,
/// so the run ends even when no failure comes after it, and
/// [`FailureWake::finish`] ends every open run at teardown.
pub struct FailureWake<D: 'static> {
    streak: Rc<RefCell<FailureStreak>>,
    /// Failures to arm the wake itself, as their own run: the first
    /// warns, repeats are counted, and the run ends like any other.
    wake_streak: Rc<RefCell<FailureStreak>>,
    timer: ClockTimer<D>,
    log: StreakLog,
}

impl<D: 'static> fmt::Debug for FailureWake<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FailureWake")
            .field("streak", &self.streak)
            .field("wake_streak", &self.wake_streak)
            .finish_non_exhaustive()
    }
}

impl<D: 'static> FailureWake<D> {
    /// A wake with no runs, timing its streaks on `clock` and logging
    /// through `log`. The wake reads the same clock as the streaks, so
    /// it fires at their deadlines.
    pub(crate) fn new(
        handle: &LoopHandle<'static, D>,
        clock: Arc<dyn Clock>,
        log: StreakLog,
    ) -> Self {
        let streak = Rc::new(RefCell::new(FailureStreak::new(Arc::clone(&clock))));
        let wake_streak = Rc::new(RefCell::new(FailureStreak::new(Arc::clone(&clock))));
        let timer_streak = Rc::clone(&streak);
        let timer_wake = Rc::clone(&wake_streak);
        let timer = ClockTimer::new(handle, clock, move |_, _| {
            let mut ended = timer_streak.borrow_mut().check();
            ended.extend(timer_wake.borrow_mut().check());
            log_ended(log, &ended);
            earliest(
                timer_streak.borrow().next_deadline(),
                timer_wake.borrow().next_deadline(),
            )
        });
        Self {
            streak,
            wake_streak,
            timer,
            log,
        }
    }

    /// Count a failure at `site`, and return whether it is the first
    /// of its run, so the caller logs it. Repeats return false and are
    /// only counted. The wake is armed for the run's quiet deadline,
    /// so a run with no failure after it still ends on time. A wake
    /// that cannot be armed warns once per run of arm failures, as
    /// [`FailureWake::warn_wake`] says.
    pub(crate) fn failed(&self, site: &'static str) -> bool {
        let first = self.streak.borrow_mut().failed(site);
        if let Some(due) = self.streak.borrow().next_deadline()
            && let Err(err) = self.timer.arm(due)
        {
            self.warn_wake(&err);
        }
        first
    }

    /// Warn when the wake cannot be armed, once per run of arm
    /// failures. Arming fails on every failure while it fails, so
    /// repeats are counted in the wake's own run instead of logging
    /// one line a frame.
    fn warn_wake(&self, err: &LoopError) {
        if self.wake_streak.borrow_mut().failed("wake") {
            (self.log.wake_failed)(err);
        }
    }

    /// End every run that has gone quiet, and log each with its count.
    pub(crate) fn check(&self) {
        let mut ended = self.streak.borrow_mut().check();
        ended.extend(self.wake_streak.borrow_mut().check());
        log_ended(self.log, &ended);
    }

    /// End every open run and log each with its count, at teardown,
    /// when no wake will come after the run's last failure.
    pub(crate) fn finish(&self) {
        self.timer.cancel();
        let mut ended = self.streak.borrow_mut().end_all();
        ended.extend(self.wake_streak.borrow_mut().end_all());
        log_ended(self.log, &ended);
    }
}

/// The earlier of two deadlines, either of which may be absent: when a
/// wake over two streaks is next due, or never when neither has a run.
fn earliest(first: Option<Duration>, second: Option<Duration>) -> Option<Duration> {
    match (first, second) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (one, None) | (None, one) => one,
    }
}

/// Log each ended run once, with its count, through `log`.
fn log_ended(log: StreakLog, ended: &[StreakEnded]) {
    for run in ended {
        (log.ended)(run);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::{FailureStreak, StreakEnded};
    use crate::clock::fake::FakeClock;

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

    #[test]
    fn the_next_deadline_is_the_earliest_quiet_second() {
        let (mut streak, clock) = streak();
        assert_eq!(streak.next_deadline(), None, "no run has a deadline");
        assert!(streak.failed("draw"));
        clock.advance(Duration::from_millis(500));
        assert!(streak.failed("bind"));
        assert_eq!(
            streak.next_deadline(),
            Some(Duration::from_secs(1)),
            "draw's quiet second ends first"
        );
        // Positive control: a repeat moves only its own deadline.
        assert!(!streak.failed("draw"));
        assert_eq!(
            streak.next_deadline(),
            Some(Duration::from_millis(1500)),
            "bind's quiet second is next"
        );
    }

    /// The lines a test's wake logs, as a caller's module writes them.
    const TEST_LOG: super::StreakLog = super::StreakLog {
        ended: |run| {
            tracing::info!(
                site = %run.site,
                failures = run.failures,
                "a run of failures ended"
            );
        },
        wake_failed: |err| {
            tracing::warn!(error = %err, "could not wake for a run of failures to end");
        },
    };

    #[test]
    fn the_earliest_deadline_is_the_earlier_of_those_there() {
        let secs = Duration::from_secs;
        for (first, second, earliest, case) in [
            (
                Some(secs(1)),
                Some(secs(2)),
                Some(secs(1)),
                "the first is earlier",
            ),
            (
                Some(secs(2)),
                Some(secs(1)),
                Some(secs(1)),
                "the second is earlier",
            ),
            (Some(secs(1)), None, Some(secs(1)), "only the first"),
            (None, Some(secs(1)), Some(secs(1)), "only the second"),
            (None, None, None, "neither"),
        ] {
            assert_eq!(super::earliest(first, second), earliest, "{case}");
        }
    }

    #[test]
    fn each_open_run_of_a_wake_ends_on_its_own_deadline() {
        use smithay::reexports::calloop::{Error as LoopError, EventLoop};

        use test_assert::assert_len;

        use super::FailureWake;
        use crate::clock::fake::FakeClock;
        use crate::log::capture::capturing;
        use crate::log::{Hub, Value};
        let clock = FakeClock::default();
        capturing("info", clock.clone(), |hub| {
            let mut event_loop: EventLoop<'static, ()> =
                EventLoop::try_new().expect("make an event loop");
            let wake = FailureWake::new(&event_loop.handle(), Arc::new(clock.clone()), TEST_LOG);
            let ended_sites = |seen: &Hub| -> Vec<Value> {
                seen.ring()
                    .iter()
                    .map(|record| record.draft().clone())
                    .filter(|draft| draft.message == "a run of failures ended")
                    .filter_map(|draft| {
                        draft
                            .fields
                            .iter()
                            .find_map(|(name, value)| (name == "site").then(|| value.clone()))
                    })
                    .collect()
            };
            let mut at = |millis: u64| {
                clock.advance(Duration::from_millis(millis));
                event_loop
                    .dispatch(Some(Duration::ZERO), &mut ())
                    .expect("dispatch");
            };
            // A draw run due at 1 s, an arm failure's run due at 1.5 s,
            // and a bind run due at 1.6 s are open at once.
            assert!(wake.failed("draw"));
            at(500);
            wake.warn_wake(&LoopError::InvalidToken);
            at(100);
            assert!(wake.failed("bind"));
            at(400);
            assert_eq!(ended_sites(hub), [Value::Text("draw".to_owned())], "at 1 s");
            at(499);
            assert_len!("nothing more before 1.5 s", 1, &ended_sites(hub));
            at(1);
            assert_eq!(
                ended_sites(hub),
                [
                    Value::Text("draw".to_owned()),
                    Value::Text("wake".to_owned())
                ],
                "the arm failure's run ends at 1.5 s, before the bind run"
            );
            at(100);
            assert_len!("the bind run ends at 1.6 s", 3, &ended_sites(hub));
        });
    }

    #[test]
    fn warn_wake_warns_once_per_run_of_arm_failures() {
        use smithay::reexports::calloop::{Error as LoopError, EventLoop};
        use test_assert::{assert_exactly, assert_one};

        use super::FailureWake;
        use crate::clock::fake::FakeClock;
        use crate::log::Level;
        use crate::log::capture::capturing;
        let clock = FakeClock::default();
        capturing("info", clock.clone(), |hub| {
            let event_loop: EventLoop<'static, ()> =
                EventLoop::try_new().expect("make an event loop");
            let wake = FailureWake::new(&event_loop.handle(), Arc::new(clock.clone()), TEST_LOG);
            let warned = |seen: &crate::log::Hub| {
                seen.ring()
                    .iter()
                    .filter(|record| {
                        let draft = record.draft();
                        draft.level == Level::Warn
                            && draft.message == "could not wake for a run of failures to end"
                    })
                    .count()
            };
            wake.warn_wake(&LoopError::InvalidToken);
            wake.warn_wake(&LoopError::InvalidToken);
            assert_eq!(warned(hub), 1, "a run of arm failures warns once");
            clock.advance(Duration::from_secs(1));
            wake.check();
            let ended = assert_one!(
                "the wake run ends after a quiet second",
                hub.ring()
                    .iter()
                    .map(|record| record.draft().clone())
                    .filter(|draft| draft.message == "a run of failures ended")
            );
            let [site, failures] = assert_exactly!("the ended run's fields", ended.fields);
            assert_eq!(site.0, "site");
            assert_eq!(site.1, crate::log::Value::Text("wake".to_owned()));
            assert_eq!(failures.1, crate::log::Value::Uint(2));
            // Positive control: a new arm failure after the run ends warns again.
            wake.warn_wake(&LoopError::InvalidToken);
            assert_eq!(warned(hub), 2, "a new run of arm failures warns");
        });
    }

    #[test]
    fn end_all_ends_every_open_run_in_site_order() {
        let (mut streak, clock) = streak();
        assert_eq!(streak.end_all(), Vec::new(), "no run is open");
        assert!(streak.failed("draw"));
        assert!(!streak.failed("draw"));
        clock.advance(Duration::from_millis(100));
        assert!(streak.failed("bind"));
        assert_eq!(
            streak.end_all(),
            vec![ended("bind", 1), ended("draw", 2)],
            "every open run ends, quiet or not, in site order"
        );
        // Positive control: an ended run is gone, so a failure logs again.
        assert_eq!(streak.end_all(), Vec::new(), "nothing is left open");
        assert!(streak.failed("draw"));
    }
}
