//! The WM's supervisor: it starts the WM, watches it by pidfd, and starts
//! it again when it fails (`docs/architecture.md`, section 2.4).
//!
//! A WM that fails starts again at once, with no backoff. Three failures
//! within 30 s, the defaults of [`RestartPolicy`], step down to the next
//! WM of the chain, and a refused hello steps down at once, since a retry
//! would be refused again (ADR 0034). Past the last WM the session goes
//! on without one: the session never ends because of the WM. A failure is
//! a start that fails, a WM that does not spawn, or a joined WM that
//! exits. Each WM gets a fresh random seed in its session start.
//!
//! Every start is scheduled on the event loop, so the supervisor never
//! starts a WM inside the callback of the one before; past the last WM
//! that start reports that the supervisor gave up. So the WM is always
//! started on the event loop's thread, which lives as long as the
//! compositor. A death signal follows the thread that started a process,
//! so the tests' fake WMs, which carry one, and ADR 0019's fallback, if
//! its tripwire fires, both depend on that thread. The compositor learns
//! that a joined WM exited from its socket, which reaches end of file.
//!
//! A planned restart, as mod+q asks through [`Restarter`], ends the WM
//! that runs and starts the chain's first WM, which the restart may
//! replace. It is no failure: it clears the count, and it starts a WM
//! again after the supervisor gave up. One WM runs at a time, so the new
//! one starts once the old one has exited and is reaped.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::process::{Child, ExitStatus};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use tracing::{error, info, warn};
use wmonad_proto::generated::session::{
    Clock as StartClock, HelloRefused, HelloVersion, SessionStart, SessionStartFacts,
};

use super::WmSpawnError;
use super::exchange::{Agreed, HelloSide};
use super::output::WmOutput;
use super::start::{
    StartError, StartFailure, StartTimes, WmStart, kill_and_reap, start_wm, terminate, when_exited,
};
use super::tap::{Marker, Tap};
use crate::clock::Clock;

/// A WM program and its arguments: one link of the fallback chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WmCommand {
    /// The program to run.
    pub program: OsString,
    /// Its arguments.
    pub args: Vec<OsString>,
}

/// How many failures, how close together, step down the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartPolicy {
    /// How many failures step down.
    pub failures: usize,
    /// How close together they must come.
    pub within: Duration,
}

impl Default for RestartPolicy {
    /// The owner's: three failures within 30 s.
    fn default() -> Self {
        Self {
            failures: 3,
            within: Duration::from_secs(30),
        }
    }
}

/// What the supervisor does after a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Start the same WM again.
    Restart,
    /// Step down to the next WM of the chain.
    StepDown,
}

/// The recent failures of one WM, under a policy.
#[derive(Debug, Clone)]
pub struct Failures {
    policy: RestartPolicy,
    /// When the failures inside the window came, the oldest first.
    recent: VecDeque<Duration>,
}

impl Failures {
    /// No failures yet.
    #[must_use]
    pub const fn new(policy: RestartPolicy) -> Self {
        Self {
            policy,
            recent: VecDeque::new(),
        }
    }

    /// Count a failure at `at` on the monotonic clock, and say what comes
    /// next. A step down starts the count again.
    pub fn count(&mut self, at: Duration) -> Next {
        self.recent.push_back(at);
        while let Some(&oldest) = self.recent.front() {
            if at.saturating_sub(oldest) < self.policy.within {
                break;
            }
            self.recent.pop_front();
        }
        if self.recent.len() >= self.policy.failures {
            self.recent.clear();
            Next::StepDown
        } else {
            Next::Restart
        }
    }

    /// Forget every failure, as a step down does.
    pub fn clear(&mut self) {
        self.recent.clear();
    }
}

/// What the supervisor tells the compositor.
#[derive(Debug)]
pub enum Supervised {
    /// A WM joined its session.
    Joined(JoinedWm),
    /// The joined WM exited, and no restart asked it to, with how it
    /// exited. The supervisor starts a WM again or steps down after it.
    Exited(ExitStatus),
    /// The compositor refused a WM's hello, with the refusal it sent. The
    /// supervisor steps down after it.
    Refused(HelloRefused),
    /// A WM failed before it joined: it did not spawn, it exited or closed
    /// its socket before or during its hello, its hello did not come by
    /// the deadline, or the compositor could not watch it once its hello
    /// came. The supervisor counts it as a failure.
    StartFailed(NotStarted),
    /// No WM is left to start; the session goes on without one.
    GaveUp,
}

/// A WM that failed before it joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotStarted {
    /// The WM's program, as its command names it.
    pub program: String,
    /// Why it did not start.
    pub why: String,
}

/// A WM that joined, for the manage cycle to run on.
#[derive(Debug)]
pub struct JoinedWm {
    /// Which WM of the chain it is, from 0.
    pub link: usize,
    /// The session start it was sent.
    pub start: SessionStart,
    /// The agreed version and the socket.
    pub agreed: Agreed,
    /// Ends the WM, for a session the compositor gave up on.
    pub stop: WmStop,
}

/// Ends a joined WM: SIGTERM, then SIGKILL once the grace period passes.
/// The supervisor still reaps it and counts its exit as a failure.
pub struct WmStop(Box<dyn FnOnce()>);

impl WmStop {
    /// End the WM.
    pub fn stop(self) {
        (self.0)();
    }
}

impl std::fmt::Debug for WmStop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WmStop")
    }
}

/// What the supervisor starts each WM with.
#[derive(Debug, Clone)]
pub struct SupervisorSettings {
    /// The hello deadline and the grace period of an ended WM.
    pub times: StartTimes,
    /// When failures step down.
    pub restarts: RestartPolicy,
    /// The versions the compositor speaks.
    pub ours: Vec<HelloVersion>,
    /// What this session has.
    pub facts: SessionStartFacts,
    /// Hears every byte between the compositor and each WM.
    pub tap: Rc<dyn Tap>,
    /// Where each WM's stdout and stderr go.
    pub output: WmOutput,
}

/// Where the supervisor reports.
type Report<D> = Box<dyn FnMut(Supervised, &mut D)>;

/// The supervisor's state, shared by the event loop's callbacks.
struct State<D: 'static> {
    handle: LoopHandle<'static, D>,
    chain: Vec<WmCommand>,
    /// The WM of the chain that starts now.
    link: usize,
    settings: SupervisorSettings,
    clock: Arc<dyn Clock>,
    seeds: Box<dyn FnMut() -> u64>,
    /// How many WMs this supervisor started: each one that spawned.
    spawns: u32,
    failures: Failures,
    /// Where the current WM is.
    phase: Phase,
    /// Whether the current WM ends for a restart, so its end is no
    /// failure and the chain's first WM starts next.
    planned: bool,
}

/// Where the current WM is, for a restart to end it.
enum Phase {
    /// A start is scheduled.
    Due,
    /// The WM spawned and its hello runs.
    Starting,
    /// The WM joined; this ends it.
    Joined(WmStop),
    /// The joined WM was told to end, for a restart.
    Ending,
    /// No WM is left to start.
    GaveUp,
}

/// Restarts the supervised WM, as mod+q asks. [`supervise`] returns it.
pub struct Restarter<D: 'static>(Rc<Supervisor<D>>);

impl<D: 'static> Clone for Restarter<D> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<D: 'static> std::fmt::Debug for Restarter<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Restarter")
    }
}

impl<D: 'static> Restarter<D> {
    /// End the WM that runs and start the chain's first WM, which
    /// `command` replaces when given. A WM whose hello runs is ended once
    /// it joins; a start that is due starts the new first WM. After the
    /// supervisor gave up, the first WM starts again.
    pub fn restart(&self, command: Option<WmCommand>) {
        let supervisor = &self.0;
        let ending = {
            let mut state = supervisor.state.borrow_mut();
            if let Some(command) = command {
                if let Some(first) = state.chain.first_mut() {
                    *first = command;
                } else {
                    state.chain.push(command);
                }
            }
            state.link = 0;
            state.failures.clear();
            match std::mem::replace(&mut state.phase, Phase::Due) {
                Phase::Due => None,
                Phase::Starting => {
                    state.planned = true;
                    state.phase = Phase::Starting;
                    None
                }
                Phase::Joined(stop) => {
                    state.planned = true;
                    state.phase = Phase::Ending;
                    Some(stop)
                }
                Phase::Ending => {
                    state.phase = Phase::Ending;
                    None
                }
                Phase::GaveUp => {
                    drop(state);
                    info!("restarting the WM after the supervisor gave up");
                    schedule(supervisor);
                    return;
                }
            }
        };
        if let Some(stop) = ending {
            info!("ending the WM for its restart");
            stop.stop();
        }
    }
}

/// The state and the report, apart, so a report never runs while the
/// state is borrowed.
struct Supervisor<D: 'static> {
    state: RefCell<State<D>>,
    report: RefCell<Report<D>>,
}

/// Start the first WM of `chain` on the event loop, and keep a WM running
/// from then on, as the module says.
///
/// `seeds` gives each WM its random seed. `clock` times the failures,
/// the session start and each WM's grace periods. `report` hears of
/// each WM that joins, and of the end of the chain.
pub fn supervise<D: 'static>(
    handle: &LoopHandle<'static, D>,
    chain: Vec<WmCommand>,
    settings: SupervisorSettings,
    clock: Arc<dyn Clock>,
    seeds: impl FnMut() -> u64 + 'static,
    report: impl FnMut(Supervised, &mut D) + 'static,
) -> Restarter<D> {
    let failures = Failures::new(settings.restarts);
    let supervisor = Rc::new(Supervisor {
        state: RefCell::new(State {
            handle: handle.clone(),
            chain,
            link: 0,
            settings,
            clock,
            seeds: Box::new(seeds),
            spawns: 0,
            failures,
            phase: Phase::Due,
            planned: false,
        }),
        report: RefCell::new(Box::new(report)),
    });
    schedule(&supervisor);
    Restarter(supervisor)
}

/// A seed from the kernel's random source, or from `clock`'s wall
/// time when it fails.
#[must_use]
pub fn random_seed(clock: &dyn Clock) -> u64 {
    let mut bytes = [0_u8; 8];
    match rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty()) {
        Ok(8) => u64::from_ne_bytes(bytes),
        outcome => {
            warn!(
                ?outcome,
                "no random seed came from the kernel; seeding from the clock"
            );
            seed_from_wall(clock.wall())
        }
    }
}

/// The seed a wall time gives when the kernel gives no random
/// source: its nanoseconds since the epoch, or 0 before it.
fn seed_from_wall(wall: jiff::Timestamp) -> u64 {
    if wall < jiff::Timestamp::UNIX_EPOCH {
        return 0;
    }
    let nanos = wall.duration_since(jiff::Timestamp::UNIX_EPOCH).as_nanos();
    u64::try_from(nanos & i128::from(u64::MAX)).unwrap_or(0)
}

/// Start the current WM on the loop's next turn, or give up when the chain
/// is spent. A timer that is due at once, not an idle callback: the loop
/// polls without waiting while a timer is due, but idle callbacks run only
/// after its poll returns. So an idle start queued before the loop runs,
/// or by the idle of a failed start, would wait for some event that has
/// nothing to do with the WM.
fn schedule<D: 'static>(supervisor: &Rc<Supervisor<D>>) {
    let handle = {
        let mut state = supervisor.state.borrow_mut();
        state.phase = Phase::Due;
        state.handle.clone()
    };
    let next = Rc::clone(supervisor);
    let timer = handle.insert_source(Timer::immediate(), move |_, (), data| {
        start(&next, data);
        TimeoutAction::Drop
    });
    if let Err(err) = timer {
        // calloop 0.14.5 never refuses a timer; were it to, the start
        // waits for some other event to wake the loop.
        warn!(err = %err.error, "the WM's start could not get its timer; it waits for the next event of the loop");
        let retry = Rc::clone(supervisor);
        handle.insert_idle(move |data| start(&retry, data));
    }
}

/// Start the current WM.
fn start<D: 'static>(supervisor: &Rc<Supervisor<D>>, data: &mut D) {
    let (handle, command, link, times, ours, tap, output, start, clock) = {
        let mut state = supervisor.state.borrow_mut();
        let Some(command) = state.chain.get(state.link).cloned() else {
            drop(state);
            give_up(supervisor, data);
            return;
        };
        let start = SessionStart {
            rng_seed: (state.seeds)(),
            spawn: state.spawns,
            facts: state.settings.facts,
            clock: start_clock(state.clock.as_ref()),
        };
        (
            state.handle.clone(),
            command,
            state.link,
            state.settings.times,
            state.settings.ours.clone(),
            Rc::clone(&state.settings.tap),
            state.settings.output.clone(),
            start,
            Arc::clone(&state.clock),
        )
    };
    let ended = Rc::clone(supervisor);
    let sent = start;
    let spawn = start.spawn;
    let begun = start_wm(
        &handle,
        &command,
        &output,
        times,
        &clock,
        HelloSide {
            ours,
            start,
            tap: Rc::clone(&tap),
        },
        move |end, at_end| started(&ended, link, sent, end, at_end),
    );
    // The schema counts the WMs started: a WM that never spawned takes no
    // number, and one that spawned and then failed took one, so the next
    // WM's number tells the two apart in a trace.
    let did_spawn = spawned(&begun);
    if did_spawn {
        supervisor.state.borrow_mut().spawns += 1;
    }
    match begun {
        Ok(()) => {
            tap.marker(Marker::WmSpawned { spawn });
            supervisor.state.borrow_mut().phase = Phase::Starting;
        }
        Err(err) => {
            warn!(%err, link, "the WM could not start");
            let why = match &err {
                StartError::Spawn(WmSpawnError::Spawn(io)) => {
                    format!("its program could not run: {io}")
                }
                other => other.to_string(),
            };
            let program = command.program.to_string_lossy().into_owned();
            supervisor.report.borrow_mut()(
                Supervised::StartFailed(NotStarted { program, why }),
                data,
            );
            if did_spawn {
                // `start_wm` killed and reaped the WM, so its spawn and
                // exit both happened.
                tap.marker(Marker::WmSpawned { spawn });
                tap.marker(Marker::WmExited { spawn });
            }
            failed(supervisor);
        }
    }
}

/// Whether a start spawned its WM: one that failed after spawning did,
/// and `start_wm` killed and reaped it, while a spawn failure started
/// nothing.
const fn spawned(begun: &Result<(), StartError>) -> bool {
    !matches!(begun, Err(StartError::Spawn(_)))
}

/// The time of a session start, from the supervisor's clock.
fn start_clock(clock: &dyn Clock) -> StartClock {
    StartClock {
        monotonic: u64::try_from(clock.mono().as_millis()).unwrap_or(u64::MAX),
        unix: clock.wall().as_millisecond(),
    }
}

/// A start ended: watch the WM that joined, or count the failure.
fn started<D: 'static>(
    supervisor: &Rc<Supervisor<D>>,
    link: usize,
    start: SessionStart,
    end: WmStart,
    data: &mut D,
) {
    match end {
        WmStart::Joined(joined) => {
            let stop = stopper(supervisor, &joined.pidfd);
            let ours = stopper(supervisor, &joined.pidfd);
            if let Err(why) = watch(supervisor, joined.child, joined.pidfd, start.spawn) {
                // Killed and reaped already: a WM no one watches never joins.
                let program = program_of(supervisor, link);
                supervisor.report.borrow_mut()(
                    Supervised::StartFailed(NotStarted { program, why }),
                    data,
                );
                failed(supervisor);
                return;
            }
            if supervisor.state.borrow().planned {
                // A restart came during the hello: this WM never joins
                // the compositor, and the first WM starts once it exits.
                supervisor.state.borrow_mut().phase = Phase::Ending;
                info!("ending the WM that joined during its restart");
                drop(joined.agreed);
                stop.stop();
                return;
            }
            supervisor.state.borrow_mut().phase = Phase::Joined(ours);
            let mut report = supervisor.report.borrow_mut();
            report(
                Supervised::Joined(JoinedWm {
                    link,
                    start,
                    agreed: joined.agreed,
                    stop,
                }),
                data,
            );
        }
        WmStart::Failed(_) if take_planned(supervisor) => {
            supervisor
                .state
                .borrow()
                .settings
                .tap
                .marker(Marker::WmExited { spawn: start.spawn });
            info!("starting the WM again for its restart");
            schedule(supervisor);
        }
        WmStart::Failed(failure) => {
            supervisor
                .state
                .borrow()
                .settings
                .tap
                .marker(Marker::WmExited { spawn: start.spawn });
            match failure.why {
                StartFailure::Refused(refused) => {
                    supervisor.report.borrow_mut()(Supervised::Refused(refused), data);
                    step_down(supervisor);
                }
                StartFailure::Hello(hello) => {
                    let program = program_of(supervisor, link);
                    let why = hello.to_string();
                    supervisor.report.borrow_mut()(
                        Supervised::StartFailed(NotStarted { program, why }),
                        data,
                    );
                    failed(supervisor);
                }
            }
        }
    }
}

/// How to end the joined WM whose pidfd is `pidfd`.
fn stopper<D: 'static>(supervisor: &Rc<Supervisor<D>>, pidfd: &OwnedFd) -> WmStop {
    let state = supervisor.state.borrow();
    let handle = state.handle.clone();
    let grace = state.settings.times.kill_grace;
    let clock = Arc::clone(&state.clock);
    match pidfd.try_clone() {
        Ok(pidfd) => WmStop(Box::new(move || {
            let _kill = terminate(&handle, &clock, &pidfd, grace);
        })),
        Err(err) => {
            warn!(%err, "no second pidfd of the WM; it cannot be ended, only its socket shut");
            WmStop(Box::new(|| {}))
        }
    }
}

/// The program of the chain's WM `link`, as its command names it.
fn program_of<D: 'static>(supervisor: &Rc<Supervisor<D>>, link: usize) -> String {
    supervisor
        .state
        .borrow()
        .chain
        .get(link)
        .map_or_default(|command| command.program.to_string_lossy().into_owned())
}

/// Reap the joined WM once its pidfd says it exited, and count that as a
/// failure, unless it ended for a restart. A WM that cannot be watched is
/// killed and reaped here, and the error says why, for the caller to
/// report and count.
fn watch<D: 'static>(
    supervisor: &Rc<Supervisor<D>>,
    child: Child,
    pidfd: OwnedFd,
    spawn: u32,
) -> Result<(), String> {
    let handle = supervisor.state.borrow().handle.clone();
    let pid = child.id();
    let exited = Rc::clone(supervisor);
    let watched = when_exited(&handle, child, pidfd, move |reaped, data| match reaped {
        Ok(status) if take_planned(&exited) => {
            exited
                .state
                .borrow()
                .settings
                .tap
                .marker(Marker::WmExited { spawn });
            info!(pid, %status, "the WM exited for its restart");
            schedule(&exited);
        }
        Ok(status) => {
            exited
                .state
                .borrow()
                .settings
                .tap
                .marker(Marker::WmExited { spawn });
            warn!(pid, %status, "the WM exited");
            exited.report.borrow_mut()(Supervised::Exited(status), data);
            failed(&exited);
        }
        Err(err) => {
            // Its pidfd woke, so it exited; only reaping failed.
            exited
                .state
                .borrow()
                .settings
                .tap
                .marker(Marker::WmExited { spawn });
            error!(pid, %err, "could not reap the WM; it is no longer watched");
        }
    });
    match watched {
        Ok(()) => Ok(()),
        Err((mut running, err)) => {
            // Nothing can watch the WM, so end it here: a WM no one watches
            // could not be restarted.
            warn!(pid, %err, "could not watch the WM; killing it");
            let _ = kill_and_reap(&mut running);
            supervisor
                .state
                .borrow()
                .settings
                .tap
                .marker(Marker::WmExited { spawn });
            Err(format!("the compositor could not watch it: {err}"))
        }
    }
}

/// Count a failure of the current WM, and start it again or step down.
fn failed<D: 'static>(supervisor: &Rc<Supervisor<D>>) {
    let next = {
        let mut state = supervisor.state.borrow_mut();
        let now = state.clock.mono();
        state.failures.count(now)
    };
    match next {
        Next::Restart => {
            info!("starting the WM again");
            schedule(supervisor);
        }
        Next::StepDown => step_down(supervisor),
    }
}

/// Move to the next WM of the chain. Its start gives up past the end.
fn step_down<D: 'static>(supervisor: &Rc<Supervisor<D>>) {
    let link = {
        let mut state = supervisor.state.borrow_mut();
        state.link += 1;
        state.failures.clear();
        // Past the chain's end nothing is stepped down to: the supervisor
        // gives up, and the trace shows the last WM's exit alone.
        if state.link < state.chain.len() {
            state.settings.tap.marker(Marker::Fallback);
        }
        state.link
    };
    warn!(link, "stepping down to the next WM of the chain");
    schedule(supervisor);
}

/// Whether the current WM ended for a restart, clearing the mark.
fn take_planned<D: 'static>(supervisor: &Rc<Supervisor<D>>) -> bool {
    std::mem::take(&mut supervisor.state.borrow_mut().planned)
}

/// Report that no WM is left to start.
fn give_up<D: 'static>(supervisor: &Rc<Supervisor<D>>, data: &mut D) {
    supervisor.state.borrow_mut().phase = Phase::GaveUp;
    error!("no WM is left to start; the session goes on without one");
    let mut report = supervisor.report.borrow_mut();
    report(Supervised::GaveUp, data);
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::Duration;

    use super::super::exchange::ExchangeError;
    use super::*;

    /// A clock that always reads one wall time.
    struct FixedClock(jiff::Timestamp);

    impl Clock for FixedClock {
        fn mono(&self) -> Duration {
            Duration::ZERO
        }

        fn wall(&self) -> jiff::Timestamp {
            self.0
        }
    }

    #[test]
    fn a_wall_time_before_the_epoch_seeds_zero_and_after_it_seeds_its_nanos() {
        let before = FixedClock(
            jiff::Timestamp::UNIX_EPOCH
                .checked_sub(std::time::Duration::from_secs(1))
                .unwrap(),
        );
        assert_eq!(seed_from_wall(before.wall()), 0);
        let after = FixedClock(
            jiff::Timestamp::UNIX_EPOCH
                .checked_add(std::time::Duration::from_secs(2))
                .unwrap(),
        );
        assert_eq!(seed_from_wall(after.wall()), 2_000_000_000);
    }

    /// A WM that joined its hello but whose pidfd cannot be watched, here a
    /// regular file that epoll refuses, is killed and reaped, reported as a
    /// start that failed, with why, and counted as a failure.
    #[test]
    fn a_joined_wm_that_cannot_be_watched_is_reported_and_counted_as_not_started() {
        use std::os::unix::net::UnixStream;

        use smithay::reexports::calloop::EventLoop;
        use wmonad_proto::generated::session::{HelloAck, SessionStartFacts};

        use super::super::exchange::Agreed;
        use super::super::start::Joined;
        use super::super::tap::NoTap;
        use crate::clock::SystemClock;

        let event_loop: EventLoop<'static, Vec<String>> =
            EventLoop::try_new().expect("an event loop");
        let program = OsString::from("true");
        let restarter = supervise(
            &event_loop.handle(),
            vec![WmCommand {
                program: program.clone(),
                args: Vec::new(),
            }],
            SupervisorSettings {
                times: StartTimes::default(),
                restarts: RestartPolicy::default(),
                ours: Vec::new(),
                facts: SessionStartFacts {
                    nested: true,
                    xwayland: false,
                },
                tap: Rc::new(NoTap),
                output: WmOutput::Inherited,
            },
            Arc::new(SystemClock::new()),
            || 7,
            |report, heard: &mut Vec<String>| {
                if let Supervised::StartFailed(failed) = report {
                    heard.push(format!("{}: {}", failed.program, failed.why));
                }
            },
        );
        // Each start that cannot be watched is reported, and counted: the
        // third within the policy's window steps down the chain.
        let mut heard = Vec::new();
        let mut links = Vec::new();
        for _ in 0..3 {
            let child = std::process::Command::new(&program)
                .spawn()
                .expect("a child");
            let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
                .expect("a regular file");
            let (socket, _peer) = UnixStream::pair().expect("a socket pair");
            let joined = Joined {
                child,
                pidfd: OwnedFd::from(file),
                agreed: Agreed {
                    ack: HelloAck { major: 1, minor: 0 },
                    build: None,
                    socket,
                    rest: Vec::new(),
                    spawn: 0,
                },
            };
            let start = SessionStart {
                rng_seed: 7,
                spawn: 0,
                facts: SessionStartFacts {
                    nested: true,
                    xwayland: false,
                },
                clock: StartClock {
                    monotonic: 0,
                    unix: 0,
                },
            };
            started(&restarter.0, 0, start, WmStart::Joined(joined), &mut heard);
            links.push(restarter.0.state.borrow().link);
        }
        assert_eq!(links, [0, 0, 1], "the chain's link after each failure");
        let [line, _, _] = test_assert::assert_exactly!("the starts reported as failed", heard);
        test_assert::assert_contains!(
            "the failed start",
            "true: the compositor could not watch it",
            &line
        );
    }

    #[test]
    fn a_start_that_spawned_counts_whether_or_not_it_then_failed() {
        assert!(spawned(&Ok(())));
        for err in [
            StartError::Pidfd(io::Error::other("no pidfd")),
            StartError::Exchange(ExchangeError::NonBlocking(io::Error::other("no socket"))),
        ] {
            assert!(spawned(&Err(err)), "a start that failed after spawning");
        }
        assert!(
            !spawned(&Err(StartError::Spawn(WmSpawnError::Spawn(
                io::Error::other("no such WM")
            )))),
            "a WM that never spawned takes no spawn number"
        );
    }

    const fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn the_third_failure_within_the_window_steps_down() {
        let mut failures = Failures::new(RestartPolicy::default());
        assert_eq!(
            [
                failures.count(at(0)),
                failures.count(at(10)),
                failures.count(at(29))
            ],
            [Next::Restart, Next::Restart, Next::StepDown]
        );
    }

    #[test]
    fn failures_further_apart_than_the_window_restart_forever() {
        let mut failures = Failures::new(RestartPolicy::default());
        let nexts: Vec<Next> = (0..10).map(|n| failures.count(at(n * 15))).collect();
        assert_eq!(nexts, vec![Next::Restart; 10]);
    }

    #[test]
    fn a_failure_exactly_the_window_after_another_does_not_count_it() {
        let mut failures = Failures::new(RestartPolicy::default());
        failures.count(at(0));
        failures.count(at(1));
        // The window drops the failure at 0 s, so two are left.
        assert_eq!(failures.count(at(30)), Next::Restart);
        // 1 s, 30 s and 30.5 s lie within 30 s.
        assert_eq!(
            failures.count(Duration::from_millis(30_500)),
            Next::StepDown
        );
    }

    #[test]
    fn a_step_down_starts_the_count_again() {
        let mut failures = Failures::new(RestartPolicy {
            failures: 2,
            within: at(30),
        });
        assert_eq!(failures.count(at(0)), Next::Restart);
        assert_eq!(failures.count(at(1)), Next::StepDown);
        assert_eq!(failures.count(at(2)), Next::Restart);
    }
}
