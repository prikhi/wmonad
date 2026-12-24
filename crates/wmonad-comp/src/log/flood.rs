//! The flood guard (`docs/architecture.md`, section 9, "Priority writer
//! and caps"): a WM that logs too much is sent a filter lowered to `info`
//! for a while, so its debug and trace records stop at the source.
//!
//! [`FloodGuard`] counts the joined WM's records, those its queue dropped
//! included, in spans of [`FloodPolicy::over`] from the first record. When
//! a span's records reach [`FloodPolicy::per_second`] a second, the WM
//! floods, at once: a burst of records in one cycle, as the WM sends them,
//! floods as a steady stream does. The filter it is sent is lowered for a
//! window, [`FloodPolicy::window`] at first. When the window ends, the WM gets the live filter back. A flood
//! within the next window lowers it again for twice as long, up to
//! [`FloodPolicy::longest`], so a WM that keeps flooding still gets the live
//! filter back at least once per longest window, and one that stops goes
//! back to the first window. The live filter itself never changes, and a
//! change to it resets the guard.
//!
//! Each lowering logs one warning and each restore one info record, both
//! under `comp.log.flood`.

use std::time::Duration;

use tracing::{info, warn};

/// When a WM floods, and for how long its filter stays lowered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloodPolicy {
    /// How many records a second, over a span, are a flood.
    pub per_second: u64,
    /// How long a span is.
    pub over: Duration,
    /// How long the first lowering lasts.
    pub window: Duration,
    /// The longest a lowering lasts.
    pub longest: Duration,
}

impl Default for FloodPolicy {
    /// The architecture's: 2000 records per second for 5 s lower the filter;
    /// the window starts at 5 s and doubles up to 60 s.
    fn default() -> Self {
        Self {
            per_second: 2000,
            over: Duration::from_secs(5),
            window: Duration::from_secs(5),
            longest: Duration::from_secs(60),
        }
    }
}

impl FloodPolicy {
    /// How many records in one span are a flood: `per_second` for each
    /// second of `over`.
    #[must_use]
    pub fn records(&self) -> u64 {
        let millis = u64::try_from(self.over.as_millis()).unwrap_or(u64::MAX);
        let records = u128::from(self.per_second) * u128::from(millis) / 1000;
        u64::try_from(records).unwrap_or(u64::MAX)
    }
}

/// One WM's flood guard. Times are monotonic, from one clock.
#[derive(Debug, Clone, Copy)]
pub struct FloodGuard {
    policy: FloodPolicy,
    state: State,
}

#[derive(Debug, Clone, Copy)]
enum State {
    /// The WM is sent the live filter.
    Live {
        /// The span the last records fell in, once there were any.
        span: Option<Span>,
        /// After a restore, how long a flood before `Again::until` lowers
        /// the filter for.
        again: Option<Again>,
    },
    /// The WM is sent the lowered filter until `until`.
    Lowered { until: Duration, window: Duration },
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: Duration,
    count: u64,
}

#[derive(Debug, Clone, Copy)]
struct Again {
    until: Duration,
    window: Duration,
}

/// Why a guard starts over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetCause {
    /// The live filter changed (`wmonad msg log-level`).
    LogLevel,
    /// The timer that would end the lowering could not start.
    NoTimer,
}

impl ResetCause {
    /// The cause as a log field.
    const fn as_str(self) -> &'static str {
        match self {
            Self::LogLevel => "log-level",
            Self::NoTimer => "no-timer",
        }
    }
}

/// Where a lowering stands at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// The WM is sent the live filter.
    Live,
    /// The lowering ends after this long.
    Wait(Duration),
    /// The lowering ended now: send the WM the live filter.
    Restored,
}

impl FloodGuard {
    /// A guard that keeps to `policy`, with the WM on the live filter.
    #[must_use]
    pub const fn new(policy: FloodPolicy) -> Self {
        Self {
            policy,
            state: State::Live {
                span: None,
                again: None,
            },
        }
    }

    /// Whether the WM is sent the lowered filter.
    #[must_use]
    pub const fn lowered(&self) -> bool {
        matches!(self.state, State::Lowered { .. })
    }

    /// Count `count` records of the WM that came at `now`. When they make a
    /// flood, the filter is lowered from now on, and the lowering's window
    /// is returned. Records that come while it is lowered are not counted:
    /// they were made under a filter the WM no longer has.
    pub fn records(&mut self, now: Duration, count: u64) -> Option<Duration> {
        let State::Live { span, again } = &mut self.state else {
            return None;
        };
        let fresh = Span {
            start: now,
            count: 0,
        };
        let mut current = match *span {
            Some(open) if now < open.start.saturating_add(self.policy.over) => open,
            _ => fresh,
        };
        current.count = current.count.saturating_add(count);
        if current.count < self.policy.records() {
            *span = Some(current);
            return None;
        }
        let window = match *again {
            Some(again) if now <= again.until => again.window,
            _ => self.policy.window,
        };
        self.state = State::Lowered {
            until: now.saturating_add(window),
            window,
        };
        warn!(
            window_ms = millis(window),
            per_second = self.policy.per_second,
            over_ms = millis(self.policy.over),
            "the WM's log flooded; the filter it is sent is lowered to info"
        );
        Some(window)
    }

    /// Where the lowering stands at `now`. Once its window has passed, the
    /// WM is back on the live filter, and the next lowering's window is
    /// twice this one's, up to the longest.
    pub fn due(&mut self, now: Duration) -> Due {
        let State::Lowered { until, window } = self.state else {
            return Due::Live;
        };
        if now < until {
            return Due::Wait(until.saturating_sub(now));
        }
        let next = window.saturating_mul(2).min(self.policy.longest);
        self.state = State::Live {
            span: None,
            again: Some(Again {
                until: now.saturating_add(next),
                window: next,
            }),
        };
        info!(
            reason = "window",
            next_window_ms = millis(next),
            "the WM gets the live log filter back"
        );
        Due::Restored
    }

    /// Start over for `cause`: the WM is sent the live filter, nothing is
    /// counted, and the next lowering's window is the first. Returns whether
    /// the filter was lowered.
    pub fn reset(&mut self, cause: ResetCause) -> bool {
        let was = self.lowered();
        self.state = State::Live {
            span: None,
            again: None,
        };
        if was {
            info!(
                reason = cause.as_str(),
                "the WM gets the live log filter back"
            );
        }
        was
    }
}

/// `duration` in whole milliseconds, for a log field.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 records a second over 3 s, so 30 records in a span, flood; the
    /// window is 5 s, doubling up to 20 s.
    const POLICY: FloodPolicy = FloodPolicy {
        per_second: 10,
        over: Duration::from_secs(3),
        window: Duration::from_secs(5),
        longest: Duration::from_secs(20),
    };

    /// The records of one span that flood.
    const FLOOD: u64 = 30;

    const fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    const fn millis(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Give `guard` a flood's worth of records at each of `seconds`, and
    /// return what each call returned.
    fn floods(guard: &mut FloodGuard, seconds: &[u64]) -> Vec<Option<Duration>> {
        seconds
            .iter()
            .map(|at| guard.records(secs(*at), FLOOD))
            .collect()
    }

    /// A guard that lowered at 2 s.
    fn lowered_at_two() -> FloodGuard {
        let mut guard = FloodGuard::new(POLICY);
        assert_eq!(floods(&mut guard, &[2]), [Some(secs(5))]);
        guard
    }

    #[test]
    fn a_burst_of_a_spans_records_lowers_the_filter_at_once() {
        // Positive control: one record short.
        let mut short = FloodGuard::new(POLICY);
        assert_eq!(short.records(secs(0), FLOOD - 1), None);
        assert!(!short.lowered());
        let mut guard = FloodGuard::new(POLICY);
        assert_eq!(guard.records(secs(0), 1_000_000), Some(secs(5)));
        assert!(guard.lowered());
    }

    #[test]
    fn the_records_of_one_span_add_up() {
        let mut guard = FloodGuard::new(POLICY);
        assert_eq!(guard.records(secs(0), 10), None);
        assert_eq!(guard.records(secs(1), 10), None);
        assert_eq!(guard.records(millis(2_999), 9), None);
        assert_eq!(guard.records(millis(2_999), 1), Some(secs(5)));
    }

    #[test]
    fn a_span_ends_its_length_after_its_first_record() {
        let mut guard = FloodGuard::new(POLICY);
        // Spans run from 0.5 s to 3.5 s and on: whole-second spans would
        // put 3.4 s in the second one.
        assert_eq!(guard.records(millis(500), 15), None);
        assert_eq!(guard.records(millis(3_400), 14), None);
        // 3.5 s starts a new span, so the first one's 29 records are gone.
        assert_eq!(guard.records(millis(3_500), 15), None);
        assert_eq!(guard.records(millis(6_499), 15), Some(secs(5)));
    }

    #[test]
    fn records_while_lowered_are_not_counted() {
        let mut guard = lowered_at_two();
        assert_eq!(guard.records(secs(3), 1_000_000), None);
        assert_eq!(guard.due(secs(7)), Due::Restored);
        // Counting starts again after the restore: the million records
        // are not in the new span.
        assert_eq!(guard.records(secs(7), FLOOD - 1), None);
        assert!(!guard.lowered());
    }

    #[test]
    fn the_lowering_ends_when_its_window_has_passed() {
        assert_eq!(FloodGuard::new(POLICY).due(secs(0)), Due::Live);
        let mut guard = lowered_at_two();
        assert_eq!(guard.due(millis(2_001)), Due::Wait(millis(4_999)));
        assert_eq!(guard.due(millis(6_999)), Due::Wait(millis(1)));
        assert!(guard.lowered());
        assert_eq!(guard.due(secs(7)), Due::Restored);
        assert!(!guard.lowered());
        assert_eq!(guard.due(secs(8)), Due::Live);
    }

    #[test]
    fn a_flood_within_the_next_window_doubles_the_window_up_to_the_longest() {
        let mut guard = lowered_at_two();
        assert_eq!(guard.due(secs(7)), Due::Restored);
        // Within 10 s of the restore: 10 s.
        assert_eq!(floods(&mut guard, &[17]), [Some(secs(10))]);
        assert_eq!(guard.due(secs(27)), Due::Restored);
        assert_eq!(floods(&mut guard, &[27]), [Some(secs(20))]);
        assert_eq!(guard.due(secs(47)), Due::Restored);
        // Capped at the longest, 20 s.
        assert_eq!(floods(&mut guard, &[50]), [Some(secs(20))]);
    }

    #[test]
    fn a_calm_next_window_goes_back_to_the_first() {
        let mut guard = lowered_at_two();
        assert_eq!(guard.due(secs(7)), Due::Restored);
        // The next window ran from 7 s to 17 s.
        assert_eq!(guard.records(millis(17_001), FLOOD), Some(secs(5)));
        // Positive control: a flood at 17 s doubles.
        let mut within = lowered_at_two();
        assert_eq!(within.due(secs(7)), Due::Restored);
        assert_eq!(within.records(secs(17), FLOOD), Some(secs(10)));
    }

    #[test]
    fn a_reset_restores_and_forgets_the_doubling() {
        let mut guard = lowered_at_two();
        assert!(guard.reset(ResetCause::LogLevel));
        assert!(!guard.lowered());
        assert_eq!(guard.due(secs(3)), Due::Live);
        // After a restore, a flood within the next window would get 10 s;
        // after a reset it gets the first window.
        let mut restored = lowered_at_two();
        assert_eq!(restored.due(secs(7)), Due::Restored);
        assert!(!restored.reset(ResetCause::LogLevel));
        assert_eq!(floods(&mut restored, &[8]), [Some(secs(5))]);
        // A reset of a guard on the live filter restores nothing.
        let mut live = FloodGuard::new(POLICY);
        assert!(!live.reset(ResetCause::LogLevel));
    }

    #[test]
    fn a_reset_forgets_the_span() {
        let mut guard = FloodGuard::new(POLICY);
        assert_eq!(guard.records(secs(0), FLOOD - 1), None);
        assert!(!guard.reset(ResetCause::LogLevel));
        assert_eq!(guard.records(secs(1), 1), None);
        // Positive control: the span after the reset floods on its own.
        assert_eq!(guard.records(secs(1), FLOOD - 1), Some(secs(5)));
    }

    #[test]
    fn the_default_is_the_architectures() {
        let policy = FloodPolicy::default();
        assert_eq!(
            policy,
            FloodPolicy {
                per_second: 2000,
                over: secs(5),
                window: secs(5),
                longest: secs(60),
            }
        );
        assert_eq!(policy.records(), 10_000);
    }

    #[test]
    fn a_spans_records_follow_its_length_in_milliseconds() {
        let half = FloodPolicy {
            over: millis(1_500),
            ..POLICY
        };
        assert_eq!(half.records(), 15);
        let huge = FloodPolicy {
            per_second: u64::MAX,
            over: Duration::MAX,
            ..POLICY
        };
        assert_eq!(huge.records(), u64::MAX);
    }
}
