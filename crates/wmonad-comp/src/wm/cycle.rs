//! The manage cycle's bookkeeping (`docs/architecture.md`, sections 4.1
//! and 4.7).
//!
//! One cycle is in flight at a time. Events that come while it is coalesce
//! into the next `ManageStart`, in the order they happened. An answer is
//! taken only for the cycle in flight; one with another number is late,
//! and is dropped by its number.
//!
//! The answer to the cycle in flight logs its round trip at `debug`, on
//! the session's clock: from the cycle's start, just before its
//! `ManageStart` is encoded and written, to the turn of the event loop that
//! reads the answer. A clock that went back gives 0.

use std::cell::Cell;
use std::mem;
use std::rc::Rc;
use std::time::Duration;

use tracing::{debug, info_span};
use wmonad_proto::generated::input::Point;
use wmonad_proto::generated::session::{Command, Event, ManageFinish, ManageStart};

use super::deadline::Waiting;

/// The number of the last cycle started in the compositor's session.
///
/// It is 0 before the first. Each WM's [`Cycles`] count on one counter, so
/// a cycle's number, which is the event id of its records, stays unique
/// across WM restarts. Its clones share it.
#[derive(Debug, Clone, Default)]
pub struct CycleCounter(Rc<Cell<u64>>);

impl CycleCounter {
    /// The number of the last cycle started, 0 before the first.
    #[must_use]
    pub fn last(&self) -> u64 {
        self.0.get()
    }

    /// Count one more cycle and give its number.
    fn next(&self) -> u64 {
        let next = self.0.get() + 1;
        self.0.set(next);
        next
    }
}

/// The cycles of one WM session.
#[derive(Debug, Default)]
pub struct Cycles {
    /// The events no cycle has carried yet, oldest first.
    pending: Vec<Event>,
    /// The cycle in flight.
    in_flight: Option<Waiting>,
    /// Numbers the cycles.
    counter: CycleCounter,
    /// The state the last WM saved, which the first cycle hands on.
    handing: Option<Vec<u8>>,
    /// Where the pointer is, as the compositor last said.
    pointer: Option<Point>,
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
    /// No events and no cycle yet, numbered from 1 on a counter of their
    /// own.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// No events and no cycle yet, numbered after the last cycle of
    /// `counter`.
    #[must_use]
    pub fn counting(counter: CycleCounter) -> Self {
        Self {
            counter,
            ..Self::default()
        }
    }

    /// These cycles, with `state` for the first one to hand to the WM.
    #[must_use]
    pub fn handing(self, state: Option<Vec<u8>>) -> Self {
        Self {
            handing: state,
            ..self
        }
    }

    /// Keep an event for the next cycle. A window's change replaces one
    /// for the same window that waits already, since a change carries the
    /// window's whole props: the waiting events stay bounded however often
    /// a client renames its window while a cycle is in flight.
    pub fn push(&mut self, event: Event) {
        if let Event::WindowChanged(changed) = &event
            && let Some(waiting) = self.pending.iter_mut().find(
                |waiting| matches!(waiting, Event::WindowChanged(w) if w.window == changed.window),
            )
        {
            *waiting = event;
            return;
        }
        self.pending.push(event);
    }

    /// Keep where the pointer is now, for each cycle from the next on to
    /// carry. It starts no cycle.
    pub const fn pointer_at(&mut self, point: Point) {
        self.pointer = Some(point);
    }

    /// Whether events wait and no cycle is in flight, so a cycle can start.
    #[must_use]
    pub const fn ready(&self) -> bool {
        self.in_flight.is_none() && !self.pending.is_empty()
    }

    /// The cycle in flight, which waits for its answer.
    #[must_use]
    pub const fn waiting(&self) -> Option<Waiting> {
        self.in_flight
    }

    /// Whether no cycle is in flight and no event waits for one, so the WM
    /// has nothing left to decide.
    #[must_use]
    pub const fn idle(&self) -> bool {
        self.in_flight.is_none() && self.pending.is_empty()
    }

    /// Start a cycle at `now`, the compositor's monotonic clock, with
    /// every pending event; `None` when a cycle is in flight or no event
    /// waits. Cycles are numbered from 1 up on their counter, and the
    /// `ManageStart` carries `now` in whole milliseconds and where the
    /// pointer was last said to be.
    pub fn start(&mut self, now: Duration) -> Option<ManageStart> {
        if !self.ready() {
            return None;
        }
        let seq = self.counter.next();
        self.in_flight = Some(Waiting { seq, started: now });
        Some(ManageStart {
            seq,
            now: u64::try_from(now.as_millis()).unwrap_or(u64::MAX),
            events: mem::take(&mut self.pending),
            saved_state: self.handing.take(),
            pointer: self.pointer,
        })
    }

    /// Take the WM's answer, which came at `now` on the clock the cycle
    /// started by. An answer to the cycle in flight logs its round trip.
    pub fn finish(&mut self, finish: ManageFinish, now: Duration) -> Answer {
        match self.in_flight {
            Some(cycle) if cycle.seq == finish.seq => {
                self.in_flight = None;
                let took = now.saturating_sub(cycle.started);
                // The hub gives the record its cycle from the span.
                let _cycle = info_span!("manage", event = cycle.seq).entered();
                debug!(
                    took_us = u64::try_from(took.as_micros()).unwrap_or(u64::MAX),
                    commands = finish.commands.len(),
                    "the WM answered the cycle"
                );
                Answer::Apply(finish.commands)
            }
            _ => Answer::Late { seq: finish.seq },
        }
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_none, assert_some};
    use wmonad_proto::generated::session::{Clock, ClockChanged};
    use wmonad_proto::generated::windows::{Closed, Raise};

    use super::*;

    fn closed(window: u64) -> Event {
        Event::WindowClosed(Closed { window })
    }

    fn raise(window: u64) -> Command {
        Command::Raise(Raise { window })
    }

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn a_cycle_carries_every_pending_event_in_order() {
        let mut cycles = Cycles::new();
        cycles.push(closed(1));
        cycles.push(closed(2));
        let start = assert_some!("the first cycle", cycles.start(ms(5)));
        assert_eq!(
            (start.seq, start.now, start.events),
            (1, 5, vec![closed(1), closed(2)])
        );
    }

    #[test]
    fn each_cycle_carries_where_the_pointer_was_last_said_to_be() {
        let mut cycles = Cycles::new();
        cycles.push(closed(1));
        let before = assert_some!("the cycle before any place", cycles.start(ms(5)));
        assert_none!("the pointer before any place", before.pointer);
        cycles.finish(
            ManageFinish {
                seq: before.seq,
                commands: Vec::new(),
                saved_state: None,
            },
            ms(5),
        );
        cycles.pointer_at(Point { x: 3, y: 4 });
        assert!(cycles.idle(), "a place of the pointer starts no cycle");
        cycles.push(closed(2));
        let first = assert_some!("the next cycle", cycles.start(ms(6)));
        assert_eq!(first.pointer, Some(Point { x: 3, y: 4 }));
        cycles.finish(
            ManageFinish {
                seq: first.seq,
                commands: Vec::new(),
                saved_state: None,
            },
            ms(6),
        );
        cycles.push(closed(3));
        let again = assert_some!("the cycle after it", cycles.start(ms(7)));
        assert_eq!(
            again.pointer,
            Some(Point { x: 3, y: 4 }),
            "the place stays for later cycles"
        );
    }

    #[test]
    fn no_cycle_starts_without_events() {
        assert_none!("a cycle with nothing to carry", Cycles::new().start(ms(5)));
    }

    #[test]
    fn events_during_a_cycle_wait_for_the_next() {
        let mut cycles = Cycles::new();
        cycles.push(closed(1));
        let first = assert_some!("the first cycle", cycles.start(ms(5)));
        cycles.push(closed(2));
        cycles.push(Event::ClockChanged(ClockChanged {
            clock: Clock {
                monotonic: 6,
                unix: 7,
            },
        }));
        assert_none!(
            "a second cycle while the first is in flight",
            cycles.start(ms(6))
        );
        let answer = cycles.finish(
            ManageFinish {
                seq: first.seq,
                commands: vec![raise(1)],
                saved_state: None,
            },
            ms(6),
        );
        assert_eq!(answer, Answer::Apply(vec![raise(1)]));
        let second = assert_some!("the cycle after the answer", cycles.start(ms(7)));
        assert_eq!((second.seq, second.events.len()), (2, 2));
    }

    #[test]
    fn an_answer_to_no_cycle_in_flight_is_late() {
        let mut cycles = Cycles::new();
        cycles.push(closed(1));
        let first = assert_some!("the first cycle", cycles.start(ms(5)));
        let late = ManageFinish {
            seq: first.seq + 1,
            commands: vec![raise(1)],
            saved_state: None,
        };
        assert_eq!(
            cycles.finish(late, ms(6)),
            Answer::Late { seq: first.seq + 1 }
        );
        // The cycle is still in flight, so its own answer is taken.
        let own = ManageFinish {
            seq: first.seq,
            commands: Vec::new(),
            saved_state: None,
        };
        assert_eq!(cycles.finish(own.clone(), ms(6)), Answer::Apply(Vec::new()));
        assert_eq!(cycles.finish(own, ms(7)), Answer::Late { seq: first.seq });
    }

    #[test]
    fn cycles_are_idle_only_with_no_event_and_no_cycle_in_flight() {
        let mut cycles = Cycles::new();
        assert!(cycles.idle(), "no event and no cycle yet");
        cycles.push(closed(1));
        assert!(!cycles.idle(), "an event waits");
        let first = assert_some!("the first cycle", cycles.start(ms(5)));
        assert!(!cycles.idle(), "a cycle is in flight");
        let late = ManageFinish {
            seq: first.seq + 1,
            commands: Vec::new(),
            saved_state: None,
        };
        cycles.finish(late, ms(6));
        assert!(!cycles.idle(), "a late answer leaves the cycle in flight");
        cycles.finish(
            ManageFinish {
                seq: first.seq,
                commands: Vec::new(),
                saved_state: None,
            },
            ms(7),
        );
        assert!(cycles.idle(), "the cycle was answered");
    }

    #[test]
    fn cycles_on_one_counter_number_on_from_the_last() {
        let counter = CycleCounter::default();
        let mut first_wm = Cycles::counting(counter.clone());
        first_wm.push(closed(1));
        let first = assert_some!("the first WM's cycle", first_wm.start(ms(5)));
        let mut second_wm = Cycles::counting(counter.clone());
        second_wm.push(closed(2));
        let second = assert_some!("the next WM's cycle", second_wm.start(ms(6)));
        assert_eq!((first.seq, second.seq, counter.last()), (1, 2, 2));
    }

    fn renamed(window: u64, title: &str) -> Event {
        Event::WindowChanged(wmonad_proto::generated::windows::Changed {
            window,
            props: wmonad_proto::generated::windows::Props {
                title: title.to_owned(),
                app_id: String::new(),
                x11: None,
            },
        })
    }

    #[test]
    fn a_window_change_replaces_the_one_that_waits_for_the_same_window() {
        let mut cycles = Cycles::new();
        cycles.push(renamed(1, "a"));
        cycles.push(closed(9));
        cycles.push(renamed(2, "b"));
        cycles.push(renamed(1, "c"));
        let start = assert_some!("the cycle", cycles.start(ms(5)));
        assert_eq!(
            start.events,
            vec![renamed(1, "c"), closed(9), renamed(2, "b")]
        );
    }
}
