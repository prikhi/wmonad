//! The manage cycle's deadlines (`docs/architecture.md`, section 2.4):
//! what a cycle's wait for its answer means at a moment of the session's
//! clock.
//!
//! A cycle unanswered past the soft deadline is a soft miss, counted once
//! for that cycle. A cycle unanswered past the hard deadline, or the soft
//! miss that makes [`Deadlines::misses`] of them within
//! [`Deadlines::within`], means the WM is hung.

use std::collections::VecDeque;
use std::time::Duration;

use thiserror::Error;

/// The deadlines of a WM's manage cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deadlines {
    /// How long a cycle waits for its answer before it is a soft miss.
    pub soft: Duration,
    /// How long a cycle waits for its answer before the WM is hung.
    pub hard: Duration,
    /// How many soft misses within [`Deadlines::within`] mean the WM is
    /// hung.
    pub misses: usize,
    /// The window the soft misses are counted in.
    pub within: Duration,
}

impl Default for Deadlines {
    /// Architecture section 2.4's, measured against in ADR 0040: a soft
    /// 100 ms, a hard 2 s, and three soft misses within 10 s.
    fn default() -> Self {
        Self {
            soft: Duration::from_millis(100),
            hard: Duration::from_secs(2),
            misses: 3,
            within: Duration::from_secs(10),
        }
    }
}

/// A cycle that waits for its answer: its number, and when it started on
/// the session's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    /// The cycle's number.
    pub seq: u64,
    /// When it started.
    pub started: Duration,
}

/// What a cycle's wait means now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Nothing is due yet; the next deadline comes after this long, or
    /// never when no cycle waits.
    Wait(Option<Duration>),
    /// The cycle just passed the soft deadline.
    SoftMiss {
        /// The cycle's number.
        seq: u64,
        /// How long it has waited.
        waited: Duration,
    },
    /// The WM is hung.
    Hung(Hung),
}

/// Why the WM is hung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Hung {
    /// A cycle waited past the hard deadline.
    #[error("cycle {seq} had no answer for {} ms, past the hard deadline", waited.as_millis())]
    Unanswered {
        /// The cycle's number.
        seq: u64,
        /// How long it waited.
        waited: Duration,
    },
    /// Too many cycles passed the soft deadline within the window.
    #[error("{count} cycles passed the soft deadline within {} s", within.as_secs())]
    Misses {
        /// How many soft misses came within the window.
        count: usize,
        /// The window.
        within: Duration,
    },
}

/// The soft misses of one WM's session, and which cycle was counted last.
#[derive(Debug, Default)]
pub struct Watch {
    /// When each soft miss within the window came, oldest first.
    misses: VecDeque<Duration>,
    /// The cycle whose soft miss is counted already.
    counted: Option<u64>,
}

impl Watch {
    /// What the wait of `waiting`, the cycle in flight if there is one,
    /// means at `now` under `deadlines`. A soft miss is given once for
    /// each cycle: asking again gives the time to the hard deadline.
    pub fn check(&mut self, deadlines: Deadlines, waiting: Option<Waiting>, now: Duration) -> Due {
        let Some(cycle) = waiting else {
            return Due::Wait(None);
        };
        let waited = now.saturating_sub(cycle.started);
        if waited >= deadlines.hard {
            return Due::Hung(Hung::Unanswered {
                seq: cycle.seq,
                waited,
            });
        }
        if waited < deadlines.soft {
            return Due::Wait(Some(deadlines.soft.saturating_sub(waited)));
        }
        if self.counted == Some(cycle.seq) {
            return Due::Wait(Some(deadlines.hard.saturating_sub(waited)));
        }
        self.counted = Some(cycle.seq);
        self.misses.push_back(now);
        while self
            .misses
            .front()
            .is_some_and(|miss| now.saturating_sub(*miss) >= deadlines.within)
        {
            self.misses.pop_front();
        }
        if self.misses.len() >= deadlines.misses {
            return Due::Hung(Hung::Misses {
                count: self.misses.len(),
                within: deadlines.within,
            });
        }
        Due::SoftMiss {
            seq: cycle.seq,
            waited,
        }
    }
}

#[cfg(test)]
mod tests {
    use test_assert::assert_matches;

    use super::*;

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    const fn waiting(seq: u64, started: u64) -> Waiting {
        Waiting {
            seq,
            started: ms(started),
        }
    }

    #[test]
    fn with_no_cycle_in_flight_nothing_is_due() {
        assert_eq!(
            Watch::default().check(Deadlines::default(), None, ms(5000)),
            Due::Wait(None)
        );
    }

    #[test]
    fn a_cycle_waits_to_the_soft_deadline_then_misses_it_once_then_waits_to_the_hard() {
        let mut watch = Watch::default();
        let deadlines = Deadlines::default();
        assert_eq!(
            watch.check(deadlines, Some(waiting(1, 10)), ms(40)),
            Due::Wait(Some(ms(70)))
        );
        assert_eq!(
            watch.check(deadlines, Some(waiting(1, 10)), ms(110)),
            Due::SoftMiss {
                seq: 1,
                waited: ms(100)
            }
        );
        assert_eq!(
            watch.check(deadlines, Some(waiting(1, 10)), ms(110)),
            Due::Wait(Some(ms(1900)))
        );
        assert_eq!(
            watch.check(deadlines, Some(waiting(1, 10)), ms(2010)),
            Due::Hung(Hung::Unanswered {
                seq: 1,
                waited: ms(2000)
            })
        );
    }

    #[test]
    fn the_third_soft_miss_within_the_window_is_a_hung_wm() {
        let mut watch = Watch::default();
        let deadlines = Deadlines::default();
        assert_matches!(
            "the first miss",
            watch.check(deadlines, Some(waiting(1, 0)), ms(150)),
            Due::SoftMiss { seq: 1, .. }
        );
        assert_matches!(
            "the second miss",
            watch.check(deadlines, Some(waiting(2, 1000)), ms(1150)),
            Due::SoftMiss { seq: 2, .. }
        );
        assert_eq!(
            watch.check(deadlines, Some(waiting(3, 9000)), ms(9150)),
            Due::Hung(Hung::Misses {
                count: 3,
                within: deadlines.within
            })
        );
    }

    #[test]
    fn soft_misses_further_apart_than_the_window_never_add_up() {
        let mut watch = Watch::default();
        let deadlines = Deadlines::default();
        for (seq, started) in [(1, 0), (2, 6000), (3, 12000), (4, 18000)] {
            assert_matches!(
                "a miss 6 s after the last",
                watch.check(deadlines, Some(waiting(seq, started)), ms(started + 100)),
                Due::SoftMiss { .. }
            );
        }
    }
}
