//! One start of the WM: spawn it, say hello, and end it if the hello fails
//! (`docs/adr/0034-the-transport-and-a-frozen-hello.md`, "A failed hello is
//! a failed start").
//!
//! [`start_wm`] spawns the WM with its socket as stdin and runs the hello
//! with a deadline counted from the spawn. A WM that joins is handed on
//! with its process and a pidfd to watch it by. A WM whose hello fails is
//! ended as a hung one is: SIGTERM, then SIGKILL once the grace period
//! passes. A refused WM was told why and exits on end of file, writing its
//! reason to its stderr first, so it gets one grace period to exit before
//! SIGTERM. The graces run on the start's clock, as the session's cycle
//! deadlines do: a calloop timer only wakes the loop, and each turn of
//! it looks at the clock, so a clock that a test moves fires them. It is
//! reaped before the start reports, so while the event loop runs, no start
//! leaves a zombie behind.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, ExitStatus};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Error as LoopError, Interest, LoopHandle, Mode, PostAction};
use thiserror::Error;
use tracing::{debug, error, info, warn};
use wmonad_proto::generated::session::HelloRefused;

use super::clock_timer::ClockTimer;
use super::exchange::{Agreed, ExchangeError, HelloEnd, HelloFailure, HelloSide, exchange};
use super::supervisor::WmCommand;
use super::{Wm, WmOutput, WmSpawnError};
use crate::log::Clock;

/// How long a start may take, and how long an ended WM gets to exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartTimes {
    /// How long after the spawn the WM's hello must have come.
    pub hello_deadline: Duration,
    /// How long a WM gets to exit after SIGTERM before SIGKILL. A refused
    /// WM gets it once more before SIGTERM, so a refused WM that stays is
    /// ended after twice this.
    pub kill_grace: Duration,
}

impl Default for StartTimes {
    /// ADR 0034's: a hello within 2 s of the spawn, and SIGKILL 500 ms
    /// after SIGTERM.
    fn default() -> Self {
        Self {
            hello_deadline: Duration::from_secs(2),
            kill_grace: Duration::from_millis(500),
        }
    }
}

/// How a start ended.
#[derive(Debug)]
pub enum WmStart {
    /// The WM said hello and both sides agreed on a version.
    Joined(Joined),
    /// The start failed. The WM is ended and reaped.
    Failed(FailedStart),
}

/// A WM that joined its session.
#[derive(Debug)]
pub struct Joined {
    /// The WM process. Nothing has reaped it.
    pub child: Child,
    /// A pidfd of the WM process, readable once it exits.
    pub pidfd: OwnedFd,
    /// The version both sides speak and the socket the session runs on.
    pub agreed: Agreed,
}

/// A start that failed, and how the WM exited.
#[derive(Debug)]
pub struct FailedStart {
    /// Why the start failed.
    pub why: StartFailure,
    /// How the WM process exited.
    pub status: ExitStatus,
}

/// Why a start failed.
#[derive(Debug, Error)]
pub enum StartFailure {
    /// The compositor refused the WM's hello: they share no major.
    #[error("the compositor refused the WM's hello: {}", .0.reason)]
    Refused(HelloRefused),
    /// The hello failed.
    #[error(transparent)]
    Hello(#[from] HelloFailure),
}

/// Why a start could not begin.
#[derive(Debug, Error)]
pub enum StartError {
    /// The WM did not spawn.
    #[error(transparent)]
    Spawn(#[from] WmSpawnError),
    /// No pidfd of the WM could be opened. The WM was killed and reaped.
    #[error("no pidfd of the WM could be opened: {0}")]
    Pidfd(#[source] io::Error),
    /// The hello did not start. The WM was killed and reaped.
    #[error(transparent)]
    Exchange(#[from] ExchangeError),
}

/// Spawn `command` as the WM, its stdout and stderr where
/// `output` says, run its hello as `hello` says, and call `done` once with
/// how the start ended.
///
/// # Errors
///
/// When the WM does not spawn, or the start cannot be watched. A WM that
/// spawned is then killed and reaped, and `done` is never called.
pub fn start_wm<D: 'static>(
    handle: &LoopHandle<'static, D>,
    command: &WmCommand,
    output: &WmOutput,
    times: StartTimes,
    clock: &Arc<dyn Clock>,
    hello: HelloSide,
    done: impl FnOnce(WmStart, &mut D) + 'static,
) -> Result<(), StartError> {
    let wm = Wm::spawn(&command.program, &command.args, output)?;
    let deadline = clock.mono().saturating_add(times.hello_deadline);
    let (mut child, socket) = wm.into_parts();
    let pidfd = match pidfd_of(&child) {
        Ok(pidfd) => pidfd,
        Err(err) => {
            kill_and_reap(&mut child);
            return Err(StartError::Pidfd(err));
        }
    };
    let shared = Rc::new(RefCell::new(Some(Starting {
        child,
        pidfd,
        grace: times.kill_grace,
        clock: Arc::clone(clock),
        handle: handle.clone(),
        done: Box::new(done),
    })));
    let on_hello = Rc::clone(&shared);
    let begun = exchange(handle, socket, hello, clock, deadline, move |end, data| {
        if let Some(starting) = on_hello.borrow_mut().take() {
            starting.hello_ended(end, data);
        }
    });
    if let Err(err) = begun {
        if let Some(mut starting) = shared.borrow_mut().take() {
            kill_and_reap(&mut starting.child);
        }
        return Err(err.into());
    }
    Ok(())
}

/// Called once, with how the start ended.
type Done<D> = Box<dyn FnOnce(WmStart, &mut D)>;

/// A start whose hello is in flight.
struct Starting<D: 'static> {
    child: Child,
    pidfd: OwnedFd,
    grace: Duration,
    clock: Arc<dyn Clock>,
    handle: LoopHandle<'static, D>,
    done: Done<D>,
}

impl<D: 'static> Starting<D> {
    /// The hello ended: hand the WM on, or end it.
    fn hello_ended(self, end: HelloEnd, data: &mut D) {
        let why = match end {
            HelloEnd::Agreed(agreed) => {
                info!(pid = self.child.id(), "the WM joined its session");
                (self.done)(
                    WmStart::Joined(Joined {
                        child: self.child,
                        pidfd: self.pidfd,
                        agreed,
                    }),
                    data,
                );
                return;
            }
            HelloEnd::Refused(refused) => StartFailure::Refused(refused),
            HelloEnd::Failed(failure) => StartFailure::Hello(failure),
        };
        self.end(why, data);
    }

    /// End the WM, and report once the process has exited and is reaped.
    /// A refused WM gets SIGTERM once the grace period passes, any other
    /// gets it now, and SIGKILL follows SIGTERM by one grace period.
    fn end(self, why: StartFailure, data: &mut D) {
        let kill = match &why {
            StartFailure::Refused(_) => arm_grace(
                &self.handle,
                &self.clock,
                &self.pidfd,
                self.grace,
                &[Signal::TERM, Signal::KILL],
                None,
            ),
            StartFailure::Hello(_) => terminate(&self.handle, &self.clock, &self.pidfd, self.grace),
        };
        self.watch(why, kill, data);
    }

    /// Reap the WM once its pidfd says it exited, and report the start.
    fn watch(self, why: StartFailure, kill: Option<Grace<D>>, data: &mut D) {
        let Self {
            child,
            pidfd,
            handle,
            done,
            ..
        } = self;
        let pending = Rc::new(RefCell::new(Some((why, done))));
        let reported = Rc::clone(&pending);
        let fallback_kill = kill.clone();
        let watched = when_exited(&handle, child, pidfd, move |reaped, exit_data| {
            if let Some(kill) = &kill {
                kill.cancel();
            }
            match reaped {
                Ok(status) => {
                    if let Some((failure, report_to)) = reported.borrow_mut().take() {
                        report(failure, status, report_to, exit_data);
                    }
                }
                Err(err) => {
                    error!(%err, "could not reap the ended WM; it is no longer watched");
                }
            }
        });
        if let Err((mut running, err)) = watched {
            // Nothing can watch the WM, so end it here: SIGKILL makes the
            // wait short, and no start may leave a zombie.
            warn!(%err, "could not watch the ended WM; killing it");
            if let Some(grace) = fallback_kill {
                grace.cancel();
            }
            if let Some(status) = kill_and_reap(&mut running)
                && let Some((failure, report_to)) = pending.borrow_mut().take()
            {
                report(failure, status, report_to, data);
            }
        }
    }
}

/// Report a failed start.
fn report<D>(why: StartFailure, status: ExitStatus, done: Done<D>, data: &mut D) {
    warn!(%why, %status, "the WM did not start");
    done(WmStart::Failed(FailedStart { why, status }), data);
}

/// A child that runs, and what hears of its exit, until it exits.
type Watched<D> = Option<(Child, Box<dyn FnOnce(io::Result<ExitStatus>, &mut D)>)>;

/// Reap `child` once `pidfd` says it exited, and call `exited` once with
/// its exit status. A child that cannot be reaped is no longer watched,
/// and `exited` gets the error: only a child that is not ours fails so,
/// and watching on would spin. When the event loop cannot watch the
/// child, the child comes back unreaped with the loop's error, and
/// `exited` is never called.
pub(super) fn when_exited<D: 'static>(
    handle: &LoopHandle<'static, D>,
    child: Child,
    pidfd: OwnedFd,
    exited: impl FnOnce(io::Result<ExitStatus>, &mut D) + 'static,
) -> Result<(), (Child, LoopError)> {
    let slot: Rc<RefCell<Watched<D>>> = Rc::new(RefCell::new(Some((child, Box::new(exited)))));
    let watched = Rc::clone(&slot);
    let inserted = handle.insert_source(
        Generic::new(pidfd, Interest::READ, Mode::Level),
        move |_, _, data| {
            let mut held = watched.borrow_mut();
            let Some((running, _)) = held.as_mut() else {
                return Ok(PostAction::Remove);
            };
            let reaped = match running.try_wait() {
                Ok(Some(status)) => Ok(status),
                Ok(None) => return Ok(PostAction::Continue),
                Err(err) => Err(err),
            };
            if let Some((_, report)) = held.take() {
                drop(held);
                report(reaped, data);
            }
            Ok(PostAction::Remove)
        },
    );
    match inserted {
        Ok(_) => Ok(()),
        Err(err) => match slot.borrow_mut().take() {
            Some((unwatched, _)) => Err((unwatched, err.error)),
            // The source took the child only once it ran, and it never ran.
            None => Ok(()),
        },
    }
}

/// A pidfd of `child`, which nothing has reaped, so its pid is still its.
pub(super) fn pidfd_of(child: &Child) -> io::Result<OwnedFd> {
    let pid = Pid::from_raw(i32::try_from(child.id()).map_err(io::Error::other)?)
        .ok_or_else(|| io::Error::other("the WM has no pid"))?;
    pidfd_open(pid, PidfdFlags::empty()).map_err(io::Error::from)
}

/// End the process: SIGTERM now, and SIGKILL once `grace` passes on
/// `clock`. Whoever watches the process reaps it. A watcher that keeps
/// the grace cancels it once the process exits. A watcher that drops
/// it lets the SIGKILL reach the exited process, without effect.
pub(super) fn terminate<D: 'static>(
    handle: &LoopHandle<'static, D>,
    clock: &Arc<dyn Clock>,
    pidfd: &OwnedFd,
    grace: Duration,
) -> Option<Grace<D>> {
    arm_grace(
        handle,
        clock,
        pidfd,
        grace,
        &[Signal::KILL],
        Some(Signal::TERM),
    )
}

/// A grace period's signals, due on a clock: `immediate` now, if given,
/// then `signals` in turn. Each is due once `grace` passes on the clock
/// after the one before was sent. A [`ClockTimer`] wakes the loop at
/// the next due time, and a check on each turn reads the clock, so a
/// clock that a test moves fires them too. Without a timer, the
/// process gets SIGKILL now. The grace is the caller's to cancel, as
/// [`terminate`] says.
fn arm_grace<D: 'static>(
    handle: &LoopHandle<'static, D>,
    clock: &Arc<dyn Clock>,
    pidfd: &OwnedFd,
    grace: Duration,
    signals: &[Signal],
    immediate: Option<Signal>,
) -> Option<Grace<D>> {
    if let Some(first) = immediate {
        signal(pidfd, first);
    }
    if signals.is_empty() {
        return None;
    }
    let Ok(signaled) = pidfd.try_clone() else {
        // Without a second pidfd the grace period cannot be timed.
        signal(pidfd, Signal::KILL);
        return None;
    };
    let state = Rc::new(RefCell::new(GraceState {
        pidfd: signaled,
        grace,
        signals: signals.iter().copied().collect(),
        next_due: clock.mono().saturating_add(grace),
    }));
    // The check keeps the state strongly: dropping the returned grace
    // must not end it, as `terminate` says. The calloop timer and idle
    // hold the timer until the last signal goes, and the state holds no
    // timer, so nothing is kept after that.
    let held_state = Rc::clone(&state);
    let timer = ClockTimer::new(handle, Arc::clone(clock), move |_, now| {
        let mut held = held_state.borrow_mut();
        if held.next_due > now {
            return Some(held.next_due);
        }
        let next = held.signals.pop_front()?;
        debug!(signal = ?next, "the WM's grace period passed; signaling it");
        signal(&held.pidfd, next);
        if held.signals.is_empty() {
            return None;
        }
        held.next_due = now.saturating_add(held.grace);
        Some(held.next_due)
    });
    let due = state.borrow().next_due;
    if let Err(err) = timer.arm(due) {
        warn!(err = %err, "could not time the WM's grace period; killing it");
        signal(&state.borrow().pidfd, Signal::KILL);
        timer.cancel();
    }
    Some(Grace { timer })
}

/// The grace's state: what is left to send, and when the next is due.
struct GraceState {
    pidfd: OwnedFd,
    grace: Duration,
    signals: VecDeque<Signal>,
    next_due: Duration,
}

/// A grace period's signals, still to come on its clock. Cancelling it
/// stops its timer and its checks. Clones share the grace.
pub(super) struct Grace<D: 'static> {
    timer: ClockTimer<D>,
}

impl<D: 'static> Clone for Grace<D> {
    fn clone(&self) -> Self {
        Self {
            timer: self.timer.clone(),
        }
    }
}

impl<D: 'static> Grace<D> {
    /// Stop the grace: no signal it had left is sent.
    fn cancel(&self) {
        self.timer.cancel();
    }
}

/// Send `signal` to the process. One that has exited already takes it
/// without effect.
fn signal(pidfd: &OwnedFd, signal: Signal) {
    if let Err(err) = pidfd_send_signal(pidfd, signal) {
        debug!(%err, "could not signal the WM");
    }
}

/// Kill `child` and wait for it, for a start that cannot be watched, and
/// its exit status.
pub(super) fn kill_and_reap(child: &mut Child) -> Option<ExitStatus> {
    if let Err(err) = child.kill() {
        debug!(%err, "could not kill the WM");
    }
    match child.wait() {
        Ok(status) => Some(status),
        Err(err) => {
            warn!(%err, "could not reap the WM");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt as _;
    use std::sync::Arc as SyncArc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use smithay::reexports::calloop::EventLoop;
    use wmonad_test_support::process::Running;
    use wmonad_test_support::turns::{finished_within, until_filled};

    use super::*;
    use crate::log::SystemClock;

    #[test]
    fn waits_a_dropped_grace_still_kills_a_wm_that_ignores_sigterm() {
        // The child marks a file once SIGTERM is ignored, so the
        // SIGTERM from `terminate` cannot land before its trap.
        let ready =
            std::env::temp_dir().join(format!("wmonad-dropped-grace-{}.ready", std::process::id()));
        std::fs::remove_file(&ready).ok();
        let grace = Duration::from_millis(50);
        let dispatches = SyncArc::new(AtomicUsize::new(0));
        let counted = SyncArc::clone(&dispatches);
        let ready_in_work = ready.clone();
        let (exited, waited) = finished_within(
            Duration::from_secs(2),
            "a dropped grace sending SIGKILL at its grace",
            move || {
                let mut event_loop: EventLoop<'static, ()> =
                    EventLoop::try_new().expect("make an event loop");
                let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
                let script = format!(
                    "trap '' TERM; touch {}; exec tail -f /dev/null",
                    ready_in_work.display()
                );
                let spawned = Wm::spawn("/bin/sh", ["-c", &script], &WmOutput::Inherited)
                    .expect("start the deaf WM");
                let (child, _socket) = spawned.into_parts();
                let pidfd = pidfd_of(&child).expect("open the pidfd");
                // `Running` kills and reaps the child if this work
                // ends before the grace kills it.
                let mut child = Running::new(child);
                until_filled("the deaf WM ignoring SIGTERM", &mut None, |found| {
                    event_loop
                        .dispatch(Some(Duration::from_millis(10)), &mut ())
                        .expect("dispatch");
                    if ready_in_work.exists() {
                        *found = Some(());
                    }
                });
                // Dropping the grace must not end it: a watcher may
                // drop it, as the supervisor's stopper does, and
                // SIGKILL must still follow SIGTERM once the grace
                // passes. The grace is armed for SIGTERM and then
                // SIGKILL, so the second signal needs the timer
                // re-armed from the first check.
                drop(arm_grace(
                    &event_loop.handle(),
                    &clock,
                    &pidfd,
                    grace,
                    &[Signal::TERM, Signal::KILL],
                    None,
                ));
                // The loop blocks with no timeout, so only the
                // grace's timer wakes it, once at each grace.
                let started = Instant::now();
                event_loop.dispatch(None, &mut ()).expect("dispatch");
                counted.fetch_add(1, Ordering::SeqCst);
                event_loop.dispatch(None, &mut ()).expect("dispatch");
                counted.fetch_add(1, Ordering::SeqCst);
                let waited = started.elapsed();
                let exited = until_filled("SIGKILL from a dropped grace", &mut None, |found| {
                    if let Some(status) = child.exited() {
                        *found = Some(status);
                    } else {
                        event_loop
                            .dispatch(Some(Duration::from_millis(10)), &mut ())
                            .expect("dispatch");
                    }
                });
                (exited, waited)
            },
            || {
                format!(
                    "{} dispatches with no timeout returned",
                    dispatches.load(Ordering::SeqCst)
                )
            },
        );
        // The timer, not an unrelated event, woke the loop: the
        // two blocking dispatches waited one grace each, up to
        // the time each timer's remaining was counted from.
        assert!(
            waited + Duration::from_millis(5) >= grace * 2,
            "the blocking dispatches waited {waited:?} of two {grace:?} graces"
        );
        assert_eq!(exited.signal(), Some(9), "{exited:?}");
        std::fs::remove_file(&ready).ok();
    }
}
