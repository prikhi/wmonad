//! The manage cycle's bookkeeping (`docs/architecture.md`, sections 4.1
//! and 4.7).
//!
//! One cycle is in flight at a time. Events that come while it is coalesce
//! into the next `ManageStart`, in the order they happened. An answer is
//! taken only for the cycle in flight; one with another number is late,
//! and is dropped by its number.

use std::mem;

use wmonad_proto::generated::session::{Command, Event, ManageFinish, ManageStart};

/// The cycles of one WM session.
#[derive(Debug, Default)]
pub struct Cycles {
    /// The events no cycle has carried yet, oldest first.
    pending: Vec<Event>,
    /// The number of the cycle in flight.
    in_flight: Option<u64>,
    /// The number of the last cycle started, 0 before the first.
    last: u64,
}

/// What an answer from the WM means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The answer to the cycle in flight: its commands, to apply together.
    Apply(Vec<Command>),
    /// An answer to no cycle in flight, dropped.
    Late {
        /// The number the answer carried.
        seq: u64,
    },
}

impl Cycles {
    /// No events and no cycle yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep an event for the next cycle.
    pub fn push(&mut self, event: Event) {
        self.pending.push(event);
    }

    /// Whether events wait and no cycle is in flight, so a cycle can start.
    #[must_use]
    pub const fn ready(&self) -> bool {
        self.in_flight.is_none() && !self.pending.is_empty()
    }

    /// Start a cycle at `now`, the compositor's monotonic clock in
    /// milliseconds, with every pending event; `None` when a cycle is in
    /// flight or no event waits. Cycles are numbered from 1.
    pub fn start(&mut self, now: u64) -> Option<ManageStart> {
        if !self.ready() {
            return None;
        }
        self.last += 1;
        self.in_flight = Some(self.last);
        Some(ManageStart {
            seq: self.last,
            now,
            events: mem::take(&mut self.pending),
        })
    }

    /// Take the WM's answer.
    pub fn finish(&mut self, finish: ManageFinish) -> Answer {
        if self.in_flight == Some(finish.seq) {
            self.in_flight = None;
            Answer::Apply(finish.commands)
        } else {
            Answer::Late { seq: finish.seq }
        }
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_none, assert_some};
    use wmonad_proto::generated::session::Clock;
    use wmonad_proto::generated::session::ClockChanged;
    use wmonad_proto::generated::windows::{Closed, Raise};

    use super::*;

    fn closed(window: u64) -> Event {
        Event::WindowClosed(Closed { window })
    }

    fn raise(window: u64) -> Command {
        Command::Raise(Raise { window })
    }

    #[test]
    fn a_cycle_carries_every_pending_event_in_order() {
        let mut cycles = Cycles::new();
        cycles.push(closed(1));
        cycles.push(closed(2));
        let start = assert_some!("the first cycle", cycles.start(5));
        assert_eq!(
            (start.seq, start.now, start.events),
            (1, 5, vec![closed(1), closed(2)])
        );
    }

    #[test]
    fn no_cycle_starts_without_events() {
        assert_none!("a cycle with nothing to carry", Cycles::new().start(5));
    }

    #[test]
    fn events_during_a_cycle_wait_for_the_next() {
        let mut cycles = Cycles::new();
        cycles.push(closed(1));
        let first = assert_some!("the first cycle", cycles.start(5));
        cycles.push(closed(2));
        cycles.push(Event::ClockChanged(ClockChanged {
            clock: Clock {
                monotonic: 6,
                unix: 7,
            },
        }));
        assert_none!(
            "a second cycle while the first is in flight",
            cycles.start(6)
        );
        let answer = cycles.finish(ManageFinish {
            seq: first.seq,
            commands: vec![raise(1)],
        });
        assert_eq!(answer, Answer::Apply(vec![raise(1)]));
        let second = assert_some!("the cycle after the answer", cycles.start(7));
        assert_eq!((second.seq, second.events.len()), (2, 2));
    }

    #[test]
    fn an_answer_to_no_cycle_in_flight_is_late() {
        let mut cycles = Cycles::new();
        cycles.push(closed(1));
        let first = assert_some!("the first cycle", cycles.start(5));
        let late = ManageFinish {
            seq: first.seq + 1,
            commands: vec![raise(1)],
        };
        assert_eq!(cycles.finish(late), Answer::Late { seq: first.seq + 1 });
        // The cycle is still in flight, so its own answer is taken.
        let own = ManageFinish {
            seq: first.seq,
            commands: Vec::new(),
        };
        assert_eq!(cycles.finish(own.clone()), Answer::Apply(Vec::new()));
        assert_eq!(cycles.finish(own), Answer::Late { seq: first.seq });
    }
}
