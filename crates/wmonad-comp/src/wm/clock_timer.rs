//! A timer due at a time on a [`Clock`]: the one kind of wait the
//! compositor times.
//!
//! A calloop timer only wakes the loop at the due time. A check on each
//! turn of the loop reads the clock, so a clock that a test moves fires
//! the timer too. The check says when the next time comes, or none when
//! the wait is over. The owner arms the timer for a due time, cancels
//! it, and looks at it now with [`ClockTimer::check`].

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Error as LoopError, LoopHandle, RegistrationToken};
use tracing::warn;

use crate::log::Clock;

/// The check a [`ClockTimer`] runs on each turn: given the clock's
/// monotonic time, what it did and when the next time comes, or none
/// when the wait is over.
type Check<D> = Box<dyn FnMut(&mut D, Duration) -> Option<Duration>>;

/// A timer due at a time on a clock. Clones share the timer.
pub struct ClockTimer<D: 'static> {
    inner: Rc<RefCell<Inner<D>>>,
}

impl<D: 'static> Clone for ClockTimer<D> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<D: 'static> std::fmt::Debug for ClockTimer<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClockTimer")
    }
}

/// The timer's state.
struct Inner<D: 'static> {
    handle: LoopHandle<'static, D>,
    clock: Arc<dyn Clock>,
    check: Check<D>,
    /// The due time the timer was armed for, if one was set.
    due: Option<Duration>,
    /// The calloop timer that wakes the loop at `due`, if it is armed.
    timer: Option<RegistrationToken>,
    /// Whether the owner cancelled the timer. A check that says no
    /// due time stops the timer and its turns, but a later check
    /// looks again; only a cancel stops every check.
    stopped: bool,
    /// Whether a check on the loop's next turn is queued already.
    idle: bool,
}

impl<D: 'static> ClockTimer<D> {
    /// A timer whose `check` runs on each turn of the loop, given the
    /// clock's monotonic time. Arm it with [`ClockTimer::arm`], or look
    /// at it now with [`ClockTimer::check`], which arms it from what
    /// `check` says.
    pub fn new(
        handle: &LoopHandle<'static, D>,
        clock: Arc<dyn Clock>,
        check: impl FnMut(&mut D, Duration) -> Option<Duration> + 'static,
    ) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                handle: handle.clone(),
                clock,
                check: Box::new(check),
                due: None,
                timer: None,
                stopped: false,
                idle: false,
            })),
        }
    }

    /// Set the due time, and wake the loop at it. A check on each turn
    /// of the loop looks at the clock until the wait is over.
    ///
    /// # Errors
    ///
    /// When the event loop does not take the timer. The timer is then
    /// not armed, and no check runs until it is armed again.
    pub fn arm(&self, due: Duration) -> Result<(), LoopError> {
        {
            let mut inner = self.inner.borrow_mut();
            inner.stopped = false;
            inner.due = Some(due);
        }
        match self.arm_timer(due) {
            Ok(()) => {
                self.queue_idle();
                Ok(())
            }
            Err(err) => {
                let mut inner = self.inner.borrow_mut();
                inner.stopped = true;
                inner.due = None;
                Err(err)
            }
        }
    }

    /// Stop the timer: no check runs, and no timer wakes the loop. A
    /// check already queued for the loop's next turn does not run
    /// after a cancel.
    pub fn cancel(&self) {
        let (handle, timer) = {
            let mut inner = self.inner.borrow_mut();
            inner.stopped = true;
            inner.due = None;
            (inner.handle.clone(), inner.timer.take())
        };
        if let Some(timer) = timer {
            handle.remove(timer);
        }
    }

    /// Look at the clock now and run the check. What the check says
    /// arms the timer for the next due time, or ends the wait.
    pub fn check(&self, data: &mut D) {
        let clock = {
            let inner = self.inner.borrow();
            if inner.stopped {
                return;
            }
            Arc::clone(&inner.clock)
        };
        let now = clock.mono();
        let mut check = {
            let mut inner = self.inner.borrow_mut();
            std::mem::replace(&mut inner.check, Box::new(|_, _| None))
        };
        let next = check(data, now);
        {
            let mut inner = self.inner.borrow_mut();
            inner.check = check;
        }
        // A check that cancelled the timer stays cancelled, whatever
        // it said.
        if self.inner.borrow().stopped {
            return;
        }
        match next {
            None => {
                let (handle, timer) = {
                    let mut inner = self.inner.borrow_mut();
                    inner.due = None;
                    (inner.handle.clone(), inner.timer.take())
                };
                if let Some(timer) = timer {
                    handle.remove(timer);
                }
            }
            Some(due) => {
                let keep = {
                    let inner = self.inner.borrow();
                    !inner.stopped && inner.due == Some(due) && inner.timer.is_some()
                };
                if !keep {
                    {
                        let mut inner = self.inner.borrow_mut();
                        inner.due = Some(due);
                    }
                    if let Err(err) = self.arm_timer(due) {
                        warn!(
                            err = %err,
                            "could not time a clock timer; the next turn looks again"
                        );
                    }
                }
                self.queue_idle();
            }
        }
    }

    /// Arm the calloop timer for `due`, in place of the one armed
    /// before. The remaining time is counted from the clock, so the
    /// timer wakes the loop when the clock's due time comes on the
    /// clock the owner gave.
    fn arm_timer(&self, due: Duration) -> Result<(), LoopError> {
        let (handle, old, remaining) = {
            let mut inner = self.inner.borrow_mut();
            let old = inner.timer.take();
            let remaining = due.saturating_sub(inner.clock.mono());
            (inner.handle.clone(), old, remaining)
        };
        if let Some(old) = old {
            handle.remove(old);
        }
        let waking = self.clone();
        let inserted = handle.insert_source(Timer::from_duration(remaining), move |_, (), data| {
            waking.inner.borrow_mut().timer = None;
            waking.check(data);
            TimeoutAction::Drop
        });
        match inserted {
            Ok(token) => {
                self.inner.borrow_mut().timer = Some(token);
                Ok(())
            }
            Err(err) => Err(err.error),
        }
    }

    /// Queue a check on the loop's next turn, unless one is queued
    /// already or the wait is over.
    fn queue_idle(&self) {
        let handle = {
            let mut inner = self.inner.borrow_mut();
            if inner.stopped || inner.due.is_none() || inner.idle {
                return;
            }
            inner.idle = true;
            inner.handle.clone()
        };
        let checking = self.clone();
        handle.insert_idle(move |data| {
            checking.inner.borrow_mut().idle = false;
            // A timer that already fired may have ended the wait.
            if checking.inner.borrow().due.is_some() {
                checking.check(data);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc as SyncArc, Mutex};

    use crate::log::SystemClock;
    use jiff::Timestamp;
    use smithay::reexports::calloop::EventLoop;
    use wmonad_test_support::turns::finished_within;

    use super::*;

    /// A clock that tests move by hand.
    #[derive(Debug, Default)]
    struct ManualClock {
        mono: Mutex<Duration>,
    }

    impl ManualClock {
        fn advance(&self, by: Duration) {
            *self.mono.lock().expect("the manual clock's lock") += by;
        }
    }

    impl Clock for ManualClock {
        fn mono(&self) -> Duration {
            *self.mono.lock().expect("the manual clock's lock")
        }

        fn wall(&self) -> Timestamp {
            Timestamp::UNIX_EPOCH
        }
    }

    type Fires = Rc<RefCell<Vec<Duration>>>;

    /// The clock as the timer takes it.
    fn arc_clock(clock: &SyncArc<ManualClock>) -> Arc<dyn Clock> {
        SyncArc::<ManualClock>::clone(clock)
    }

    /// A check that fires when `now` reaches `due`, then stops.
    fn firing(due: Duration, fires: Fires) -> impl FnMut(&mut (), Duration) -> Option<Duration> {
        move |(), now| {
            if now < due {
                Some(due)
            } else {
                fires.borrow_mut().push(now);
                None
            }
        }
    }

    #[track_caller]
    fn turn(event_loop: &mut EventLoop<'static, ()>) {
        event_loop
            .dispatch(Some(Duration::ZERO), &mut ())
            .expect("dispatch");
    }

    /// An event loop and a timer armed for `due` on `clock`, and
    /// what the timer fired.
    #[track_caller]
    fn armed(
        due: Duration,
        clock: &SyncArc<ManualClock>,
    ) -> (EventLoop<'static, ()>, ClockTimer<()>, Fires) {
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let fires: Fires = Rc::default();
        let timer = ClockTimer::new(
            &event_loop.handle(),
            arc_clock(clock),
            firing(due, Rc::clone(&fires)),
        );
        timer.arm(due).expect("arm the timer");
        (event_loop, timer, fires)
    }

    #[test]
    fn a_clock_moved_past_the_due_fires_on_the_next_turn() {
        let clock = SyncArc::new(ManualClock::default());
        let (mut event_loop, _timer, fires) = armed(Duration::from_secs(1), &clock);
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[]);
        clock.advance(Duration::from_millis(999));
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[]);
        clock.advance(Duration::from_millis(1));
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[Duration::from_secs(1)]);
        clock.advance(Duration::from_secs(10));
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[Duration::from_secs(1)]);
    }

    #[test]
    fn waits_a_timer_wakes_a_loop_that_blocks_with_no_timeout() {
        let dispatches = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&dispatches);
        let fires = finished_within(
            Duration::from_secs(2),
            "a timer waking a loop that blocks with no timeout",
            move || {
                let mut event_loop = EventLoop::try_new().expect("make an event loop");
                let clock = Arc::new(SystemClock::new());
                let fires = Arc::new(AtomicUsize::new(0));
                let heard = Arc::clone(&fires);
                let due = clock.mono() + Duration::from_millis(50);
                let clock: Arc<dyn Clock> = clock;
                let timer =
                    ClockTimer::new(&event_loop.handle(), Arc::clone(&clock), move |(), now| {
                        if now < due {
                            Some(due)
                        } else {
                            heard.fetch_add(1, Ordering::SeqCst);
                            None
                        }
                    });
                timer.arm(due).expect("arm the timer");
                event_loop.dispatch(None, &mut ()).expect("dispatch");
                counted.fetch_add(1, Ordering::SeqCst);
                fires.load(Ordering::SeqCst)
            },
            || {
                format!(
                    "{} dispatches with no timeout returned",
                    dispatches.load(Ordering::SeqCst)
                )
            },
        );
        assert_eq!(fires, 1, "fires of a timer that woke a blocking loop");
    }

    #[test]
    fn waits_a_blocking_loop_wakes_for_a_second_due_a_check_returns() {
        let dispatches = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&dispatches);
        let fires = Arc::new(AtomicUsize::new(0));
        let heard = Arc::clone(&fires);
        let fires = finished_within(
            Duration::from_secs(2),
            "a blocking loop waking for a second due time",
            move || {
                let mut event_loop = EventLoop::try_new().expect("make an event loop");
                let clock = Arc::new(SystemClock::new());
                let first = clock.mono() + Duration::from_millis(50);
                let second = first + Duration::from_millis(50);
                let clock: Arc<dyn Clock> = clock;
                let hearing = Arc::clone(&heard);
                let mut stage = 0;
                let timer =
                    ClockTimer::new(&event_loop.handle(), Arc::clone(&clock), move |(), now| {
                        match stage {
                            0 if now < first => Some(first),
                            0 => {
                                stage = 1;
                                heard.fetch_add(1, Ordering::SeqCst);
                                Some(second)
                            }
                            _ if now < second => Some(second),
                            _ => {
                                heard.fetch_add(1, Ordering::SeqCst);
                                None
                            }
                        }
                    });
                timer.arm(first).expect("arm the timer");
                while hearing.load(Ordering::SeqCst) < 2 {
                    event_loop.dispatch(None, &mut ()).expect("dispatch");
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                hearing.load(Ordering::SeqCst)
            },
            || {
                format!(
                    "{} dispatches, {} fires",
                    dispatches.load(Ordering::SeqCst),
                    fires.load(Ordering::SeqCst)
                )
            },
        );
        assert_eq!(fires, 2, "fires of a timer re-armed for a second due time");
    }

    #[test]
    fn a_check_after_cancel_runs_nothing() {
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let clock = SyncArc::new(ManualClock::default());
        let calls = Rc::new(std::cell::Cell::new(0_usize));
        let counting = Rc::clone(&calls);
        let timer = ClockTimer::new(&event_loop.handle(), arc_clock(&clock), move |(), _| {
            counting.set(counting.get() + 1);
            Some(Duration::from_secs(1))
        });
        timer.arm(Duration::from_secs(1)).expect("arm the timer");
        timer.cancel();
        timer.check(&mut ());
        assert_eq!(calls.get(), 0, "checks after a cancel");
    }

    #[test]
    fn cancel_stops_the_timer() {
        let clock = SyncArc::new(ManualClock::default());
        let (mut event_loop, timer, fires) = armed(Duration::from_secs(1), &clock);
        timer.cancel();
        clock.advance(Duration::from_secs(10));
        turn(&mut event_loop);
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[]);
    }

    #[test]
    fn a_check_that_cancels_itself_stays_cancelled() {
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let clock = SyncArc::new(ManualClock::default());
        let holder: Rc<RefCell<Option<ClockTimer<()>>>> = Rc::new(RefCell::new(None));
        let cancelling = Rc::clone(&holder);
        let timer = ClockTimer::new(&event_loop.handle(), arc_clock(&clock), move |(), now| {
            if let Some(timer) = cancelling.borrow().as_ref() {
                timer.cancel();
            }
            Some(now + Duration::from_secs(10))
        });
        *holder.borrow_mut() = Some(timer.clone());
        timer.arm(Duration::from_secs(1)).expect("arm the timer");
        timer.check(&mut ());
        let inner = timer.inner.borrow();
        assert!(
            inner.stopped,
            "a check that cancelled itself stops the timer"
        );
        assert!(inner.due.is_none(), "a cancelled check leaves no due time");
        assert!(inner.timer.is_none(), "a cancelled check arms no timer");
    }

    #[test]
    fn waits_arm_sets_a_new_due_time() {
        // The check holds only the second due time. One blocking
        // dispatch must return at it: if the second `arm` left the
        // first timer armed, the dispatch returns at the first due
        // time and the check has not fired, so the test fails at
        // once instead of a later turn re-arming the timer.
        let dispatches = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&dispatches);
        let fires = finished_within(
            Duration::from_secs(2),
            "a re-armed timer waking at its new due time",
            move || {
                let mut event_loop = EventLoop::try_new().expect("make an event loop");
                let clock = Arc::new(SystemClock::new());
                let first = clock.mono() + Duration::from_millis(50);
                let second = clock.mono() + Duration::from_millis(250);
                let fires = Arc::new(AtomicUsize::new(0));
                let heard = Arc::clone(&fires);
                let clock: Arc<dyn Clock> = clock;
                let timer =
                    ClockTimer::new(&event_loop.handle(), Arc::clone(&clock), move |(), now| {
                        if now < second {
                            Some(second)
                        } else {
                            heard.fetch_add(1, Ordering::SeqCst);
                            None
                        }
                    });
                timer.arm(first).expect("arm the timer");
                timer.arm(second).expect("re-arm the timer");
                event_loop.dispatch(None, &mut ()).expect("dispatch");
                counted.fetch_add(1, Ordering::SeqCst);
                fires.load(Ordering::SeqCst)
            },
            || {
                format!(
                    "{} dispatches with no timeout returned",
                    dispatches.load(Ordering::SeqCst)
                )
            },
        );
        assert_eq!(fires, 1, "fires at the re-armed due time");
    }

    #[test]
    fn a_check_after_no_due_looks_again() {
        let mut event_loop = EventLoop::try_new().expect("make an event loop");
        let clock = SyncArc::new(ManualClock::default());
        let fires: Fires = Rc::default();
        let armed = Rc::new(std::cell::Cell::new(true));
        let checking = Rc::clone(&armed);
        let heard = Rc::clone(&fires);
        let timer = ClockTimer::new(&event_loop.handle(), arc_clock(&clock), move |(), now| {
            if !checking.get() {
                None
            } else if now < Duration::from_secs(1) {
                Some(Duration::from_secs(1))
            } else {
                heard.borrow_mut().push(now);
                None
            }
        });
        timer.check(&mut ());
        clock.advance(Duration::from_secs(1));
        armed.set(false);
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[]);
        armed.set(true);
        timer.check(&mut ());
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[Duration::from_secs(1)]);
    }

    #[test]
    fn a_check_that_returns_a_new_due_arms_the_timer_again() {
        let mut event_loop = EventLoop::try_new().expect("make an event loop");
        let clock = SyncArc::new(ManualClock::default());
        let fires: Fires = Rc::default();
        let mut second_due: Option<Duration> = None;
        let heard = Rc::clone(&fires);
        let timer =
            ClockTimer::new(
                &event_loop.handle(),
                arc_clock(&clock),
                move |(), now| match second_due {
                    None if now < Duration::from_secs(1) => Some(Duration::from_secs(1)),
                    None => {
                        second_due = Some(now + Duration::from_secs(1));
                        heard.borrow_mut().push(now);
                        second_due
                    }
                    Some(second) if now < second => Some(second),
                    Some(_) => {
                        heard.borrow_mut().push(now);
                        None
                    }
                },
            );
        timer.arm(Duration::from_secs(1)).expect("arm the timer");
        clock.advance(Duration::from_secs(1));
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[Duration::from_secs(1)]);
        clock.advance(Duration::from_millis(999));
        turn(&mut event_loop);
        assert_eq!(fires.borrow().as_slice(), &[Duration::from_secs(1)]);
        clock.advance(Duration::from_millis(1));
        turn(&mut event_loop);
        assert_eq!(
            fires.borrow().as_slice(),
            &[Duration::from_secs(1), Duration::from_secs(2)]
        );
    }
}
