//! The config's rebuild on mod+q (`docs/architecture.md`, section 6.2).
//!
//! The compositor runs the front door's `build --json` as a child of its
//! own while the WM keeps running. The child's stdout and stderr are one
//! pipe, which a thread reads line by line into the event loop, so the
//! pipe drains whatever the loop does. Each line is a JSON object: an
//! event of the build, which is logged, then the result. A result of
//! `built` restarts the WM with the program it names. One of `no-config`
//! restarts the stock WM it names, with a notice that says how to start a
//! config. One of `failed` keeps the old WM, and raises a diagnostic of
//! the failure's kind with an excerpt of the build log. A failed check of
//! the new WM's config that lists its diagnostics raises each of them
//! instead, as the WM made it. It logs why with
//! the same excerpt and the kept log's path, since that log holds the
//! whole output. The reader thread reads the build log, so the event loop
//! never waits on the file. A line that is no JSON is logged as
//! it is. A build that ends without a result, or that cannot start, raises
//! a diagnostic too. The build ends once its child is reaped and its pipe
//! is closed, whichever comes last.
//!
//! A restart asked for while a build runs follows the action's
//! [`BusyPolicy`]: it queues one more build after the running one, aborts
//! the running one and builds again, or is ignored. An aborted build's
//! process group gets SIGTERM, then SIGKILL once the grace period passes,
//! and its result counts for nothing. When the session ends, a build that
//! still runs is killed with its group and reaped, so that no build of an
//! ended session writes a WM where the next session builds.
//!
//! The rebuild is part of the supervisor, the one part of the compositor
//! that starts processes (`docs/agents/rust.md`).

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use rustix::process::{Pid, Signal, WaitOptions, kill_process_group, waitpid};
use serde::Deserialize;
use smithay::reexports::calloop::channel::{self, Event as Line};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Error as LoopError, LoopHandle};
use thiserror::Error;
use tracing::{debug, error, info, warn};
use wmonad_proto::generated::diagnostics::Diagnostic;
use wmonad_proto::wire::Message as _;

use super::start::{kill_and_reap, pidfd_of, when_exited};
use super::supervisor::WmCommand;
use crate::chords::BusyPolicy;
use crate::diag::{self, BuildAt, BuildOutput};
use crate::log::MESSAGE_MAX;

/// The longest line of the build's output that is kept, the log hub's cap
/// on a message (`docs/architecture.md`, section 4.7); the rest of a longer
/// one is dropped.
const LINE_MAX: usize = MESSAGE_MAX;

/// How many lines may wait for the event loop before the reader waits.
const LINES_IN_FLIGHT: usize = 64;

/// The most bytes of a failed build's log that the reader reads of its
/// start, and again of its end, when the log is longer than both: room
/// for an excerpt from a first error that comes late.
const LOG_READ_MAX: u64 = 1024 * 1024;

/// One line of `wmonad build --json`.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum Said {
    /// A step of the build.
    Event {
        /// How it went.
        event: Severity,
        /// What the front door says of it.
        message: String,
    },
    /// A diagnostic of a failed check of the new WM's config, its CBOR
    /// in hexadecimal, one line each, before the result.
    Diagnostic {
        /// The diagnostic.
        diagnostic: String,
    },
    /// How the build ended.
    Result(Outcome),
}

/// How a step of the build went.
#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
enum Severity {
    Notice,
    Success,
    Warning,
    Failure,
}

/// How a build ended, as its last line says.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "result", rename_all = "kebab-case")]
enum Outcome {
    /// The WM built: its program, then the program's arguments.
    Built { wm: Vec<String> },
    /// There is no config to build, so the stock WM runs: its program,
    /// then its arguments.
    NoConfig { message: String, wm: Vec<String> },
    /// The build failed: its kind, why, and its kept log, when its step
    /// failed, its steps left no WM binary or the new WM's check failed. A
    /// check that found errors in the config gives how many diagnostics
    /// the lines before it listed. At the session's start it names the
    /// check's report instead, which lists them.
    Failed {
        failure: BuildFailure,
        message: String,
        #[serde(default)]
        log: Option<String>,
        #[serde(default)]
        diagnostics: Option<usize>,
        #[serde(default)]
        report: Option<String>,
    },
}

/// The kind of a failed build, as the `failure` of its result names it.
/// Each kind has a code of its own.
#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum BuildFailure {
    /// A step of the build exited with a failure, such as GHC on an error.
    StepFailed,
    /// Every step succeeded, but no WM binary is where it should be.
    LeftNoWm,
    /// The route's tool is not on `PATH`.
    ToolMissing,
    /// The build could not write a folder it builds in.
    CannotWrite,
    /// The new WM's check of its config found errors in it, which the
    /// lines before the result list.
    CheckFoundErrors,
    /// The new WM's check of its config wrote a report that the front door
    /// could not read.
    CheckUnreadable,
    /// The new WM's check of its config ended without a report: it exited
    /// with a code other than 0 or 1, was killed, could not start, or
    /// wrote none.
    CheckGaveNoReport,
    /// The new WM's check of its config did not finish within the front
    /// door's time limit, so the front door stopped it.
    CheckTimedOut,
}

impl BuildFailure {
    /// The word the result names the kind by, such as `step-failed`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::StepFailed => "step-failed",
            Self::LeftNoWm => "left-no-wm",
            Self::ToolMissing => "tool-missing",
            Self::CannotWrite => "cannot-write",
            Self::CheckFoundErrors => "check-found-errors",
            Self::CheckUnreadable => "check-unreadable",
            Self::CheckGaveNoReport => "check-gave-no-report",
            Self::CheckTimedOut => "check-timed-out",
        }
    }
}

/// What the reader thread gives the event loop.
#[derive(Debug)]
enum Heard {
    /// A line of the build's output, without its newline.
    Line(String),
    /// The build log that a `failed` line named, as read, or why it could
    /// not be.
    Output(io::Result<BuildOutput>),
}

/// The failed result a line says, when the line is a `failed` result.
/// Any other line, a non-JSON line, an event, a `built` or `no-config`
/// result, or a kind this reader does not know, gives none.
pub(crate) fn failed_from_line(line: &str) -> Option<FailedResult> {
    match read_said(line) {
        Some(Said::Result(Outcome::Failed {
            failure,
            message,
            log,
            diagnostics,
            report,
        })) => Some(FailedResult {
            failure,
            message,
            log,
            diagnostics,
            report,
        }),
        _ => None,
    }
}

/// The log path of a line that says the build failed in a step, or left
/// no WM.
fn failed_log(line: &str) -> Option<String> {
    failed_from_line(line).and_then(|failed| failed.log)
}

/// The build log at `path`, as the reader reads it: whole when it
/// holds two reads of [`LOG_READ_MAX`] bytes or fewer. A longer one gives
/// its first read up to its last newline, and its last read from its first
/// whole line, or the whole last read when no line starts in it. A byte
/// that is not UTF-8 shows as U+FFFD.
pub(crate) fn read_log(path: &str) -> io::Result<BuildOutput> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let mut head = Vec::new();
    if length <= 2 * LOG_READ_MAX {
        (&mut file).take(2 * LOG_READ_MAX).read_to_end(&mut head)?;
        return Ok(BuildOutput::whole(
            String::from_utf8_lossy(&head).into_owned(),
        ));
    }
    (&mut file).take(LOG_READ_MAX).read_to_end(&mut head)?;
    // The first read ends at its last whole line, when one ends in it.
    if let Some(newline) = head.iter().rposition(|byte| *byte == b'\n') {
        head.truncate(newline + 1);
    }
    // From the byte before the end's first, to see whether a line starts
    // there. The log is longer than two reads, so the reads never meet.
    let start = length - LOG_READ_MAX;
    file.seek(SeekFrom::Start(start - 1))?;
    let mut tail = Vec::new();
    file.take(LOG_READ_MAX + 1).read_to_end(&mut tail)?;
    // The end's lines start after the first newline, unless none ends.
    let whole_lines = tail
        .iter()
        .position(|byte| *byte == b'\n')
        .and_then(|newline| tail.get(newline + 1..))
        .filter(|rest| !rest.is_empty())
        .or_else(|| tail.get(1..))
        .unwrap_or(&tail);
    Ok(BuildOutput {
        head: String::from_utf8_lossy(&head).into_owned(),
        tail: Some(String::from_utf8_lossy(whole_lines).into_owned()),
    })
}

/// Each line of the check's report at `path`, without its newline: one
/// diagnostic a line, its CBOR in hexadecimal, as the WM's check writes
/// it. A line past [`LINE_MAX`] keeps its first bytes, as a line of the
/// build's output does.
pub(crate) fn read_report(path: &str) -> io::Result<Vec<String>> {
    let file = File::open(path)?;
    let mut listed = Vec::new();
    read_lines(file, |line| {
        listed.push(line);
        true
    });
    Ok(listed)
}

/// Read one line of the build's output, or none when it is no JSON line
/// the build writes.
fn read_said(line: &str) -> Option<Said> {
    serde_json::from_str(line).ok()
}

/// Why a build could not start. The WM keeps running.
#[derive(Debug, Error)]
enum StartError {
    /// The pipe for the build's output could not be made.
    #[error("the pipe for its output could not be made: {0}")]
    Pipe(#[source] io::Error),
    /// The thread that reads the build's output could not start.
    #[error("the thread that reads its output could not start: {0}")]
    Reader(#[source] io::Error),
    /// The front door could not start.
    #[error("the front door could not start: {0}")]
    Spawn(#[source] io::Error),
    /// The build has no pid or pidfd to watch it by. It was killed.
    #[error("it has no pid to watch it by: {0}")]
    Pid(#[source] io::Error),
    /// The event loop cannot watch the build. It was killed.
    #[error("the event loop cannot watch it: {0}")]
    Watch(#[source] LoopError),
}

/// A WM command from its words, the program first.
fn command_of(words: Vec<String>) -> Option<WmCommand> {
    let mut words = words.into_iter();
    let program = words.next().filter(|program| !program.is_empty())?;
    Some(WmCommand {
        program: program.into(),
        args: words.map(Into::into).collect(),
    })
}

/// How a build that counted ended: the WM to restart, or the diagnostics
/// of a failure, while the old WM keeps running.
#[derive(Debug)]
pub enum BuildEnd {
    /// The WM to start in place of the old one.
    Restart(WmCommand),
    /// Why no WM is to start, for the diagnostic ring: one diagnostic of
    /// the failure, or each diagnostic of a check that found errors in
    /// the config, in its order.
    Failed(Vec<Diagnostic>),
}

/// Where a build's end goes.
type Restart<D> = Box<dyn FnMut(BuildEnd, &mut D)>;

/// Builds the config on request and restarts the WM with what built.
pub struct Rebuild<D: 'static>(Rc<Shared<D>>);

impl<D: 'static> std::fmt::Debug for Rebuild<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Rebuild")
    }
}

/// The state and the restart, apart, so a restart never runs while the
/// state is borrowed.
struct Shared<D: 'static> {
    state: RefCell<State<D>>,
    restart: RefCell<Restart<D>>,
}

/// The rebuild's state.
struct State<D: 'static> {
    handle: LoopHandle<'static, D>,
    /// The front door, whose `build --json` builds the config.
    program: PathBuf,
    /// How long an aborted build gets to exit after SIGTERM, before
    /// SIGKILL.
    grace: Duration,
    /// The build that runs, if one does.
    running: Option<Running>,
    /// Whether one more build follows the running one.
    again: bool,
    /// How many builds started, to tell a build's callbacks apart.
    builds: u64,
    /// The home folder, which a diagnostic shows as `~`.
    home: Option<OsString>,
    /// The session's restart chord as the last request gave it, which a
    /// diagnostic names, or none when the session has none to show.
    restart: Option<String>,
}

/// Whether a build's child is reaped.
#[derive(Debug, Clone, Copy)]
enum Reap {
    /// It runs, or it exited and nothing reaped it yet.
    Waiting,
    /// It exited, with this status.
    Exited(ExitStatus),
    /// It could not be reaped, so it counts as ended.
    Lost,
}

/// A build that runs.
struct Running {
    /// Which build it is.
    id: u64,
    /// The child's pid, which is also its process group's.
    pid: Pid,
    /// Whether an abort ended it, so its result counts for nothing.
    aborted: bool,
    /// The last result it wrote.
    outcome: Option<Outcome>,
    /// Each diagnostic that its lines before the result listed, in its
    /// order, as written.
    listed: Vec<String>,
    /// The build log that its `failed` result named, once the reader read
    /// it.
    output: Option<io::Result<BuildOutput>>,
    /// Whether it is reaped, and how it exited.
    reap: Reap,
    /// Whether its pipe is closed and every line read.
    closed: bool,
}

impl<D: 'static> Rebuild<D> {
    /// A rebuild that runs `program build --json` on the event loop, and
    /// calls `ended` with how each build that counts ended: the WM to
    /// start, or the diagnostic of its failure. An aborted build gets
    /// `grace` to exit after SIGTERM. A diagnostic shows a path under
    /// `home` with `~`.
    pub fn new(
        handle: &LoopHandle<'static, D>,
        program: PathBuf,
        grace: Duration,
        home: Option<OsString>,
        ended: impl FnMut(BuildEnd, &mut D) + 'static,
    ) -> Self {
        Self(Rc::new(Shared {
            state: RefCell::new(State {
                handle: handle.clone(),
                program,
                grace,
                running: None,
                again: false,
                builds: 0,
                home,
                restart: None,
            }),
            restart: RefCell::new(Box::new(ended)),
        }))
    }

    /// Whether a build runs.
    #[must_use]
    pub fn building(&self) -> bool {
        self.0.state.borrow().running.is_some()
    }

    /// Build the config, then restart the WM with what built. While a
    /// build runs, `busy` says what this request does. A build that
    /// cannot start gives its diagnostic, for the caller to raise. Each
    /// diagnostic from now on names `restart`, the session's restart
    /// chord, or says to restart the session when it is `None`.
    #[must_use]
    pub fn request(&self, busy: BusyPolicy, restart: Option<&str>) -> Option<Diagnostic> {
        let mut state = self.0.state.borrow_mut();
        state.restart = restart.map(ToOwned::to_owned);
        let State { running, again, .. } = &mut *state;
        let Some(running) = running else {
            drop(state);
            info!("building the config to restart the WM");
            return start(&self.0);
        };
        match busy {
            BusyPolicy::Queue => {
                *again = true;
                info!("a build of the config runs; one more follows it");
            }
            BusyPolicy::Abort => {
                *again = true;
                running.aborted = true;
                let id = running.id;
                drop(state);
                info!("aborting the running build of the config to build it again");
                signal_build(&self.0, id, Signal::TERM);
                self.kill_later(id);
            }
            BusyPolicy::Ignore => {
                info!("a build of the config runs; this restart is ignored");
            }
        }
        None
    }

    /// Kill the aborted build `id` with its group once the grace period
    /// passes, if it still runs then.
    fn kill_later(&self, id: u64) {
        let (handle, grace) = {
            let state = self.0.state.borrow();
            (state.handle.clone(), state.grace)
        };
        let shared = Rc::clone(&self.0);
        let timer = handle.insert_source(Timer::from_duration(grace), move |_, (), _| {
            signal_build(&shared, id, Signal::KILL);
            TimeoutAction::Drop
        });
        if let Err(err) = timer {
            warn!(err = %err.error, "could not time the aborted build's grace period; killing it");
            signal_build(&self.0, id, Signal::KILL);
        }
    }

    /// End a build that still runs, with every process of its group, and
    /// reap it, as the session ends. Nothing of it applies from then on.
    pub fn end(&self) {
        let Some(running) = self.0.state.borrow_mut().running.take() else {
            return;
        };
        if !matches!(running.reap, Reap::Waiting) {
            return;
        }
        info!("the session ends during a build of the config; killing the build");
        if let Err(err) = kill_process_group(running.pid, Signal::KILL) {
            debug!(%err, "could not kill the build");
        }
        if let Err(err) = waitpid(Some(running.pid), WaitOptions::empty()) {
            debug!(%err, "could not reap the build");
        }
    }
}

/// Send `signal` to the build `id` and every process of its group, while
/// it runs and nothing reaped it: until then its pid is its group's, and
/// no other process's.
fn signal_build<D: 'static>(shared: &Rc<Shared<D>>, id: u64, signal: Signal) {
    let pid = shared
        .state
        .borrow()
        .running
        .as_ref()
        .filter(|running| running.id == id && matches!(running.reap, Reap::Waiting))
        .map(|running| running.pid);
    if let Some(pid) = pid
        && let Err(err) = kill_process_group(pid, signal)
    {
        debug!(%err, ?signal, "could not signal the build");
    }
}

/// Start a build. One that cannot start is logged, leaves the WM as it is,
/// and gives its diagnostic.
fn start<D: 'static>(shared: &Rc<Shared<D>>) -> Option<Diagnostic> {
    let err = try_start(shared).err()?;
    warn!(%err, "the config's build could not start; the WM keeps running");
    let restart = shared.state.borrow().restart.clone();
    Some(diag::build_did_not_start(
        &err.to_string(),
        restart.as_deref(),
    ))
}

/// Start a build, and watch its output and its exit.
fn try_start<D: 'static>(shared: &Rc<Shared<D>>) -> Result<(), StartError> {
    let (handle, program, id) = {
        let mut state = shared.state.borrow_mut();
        state.builds += 1;
        (state.handle.clone(), state.program.clone(), state.builds)
    };
    // Std makes the pipe close-on-exec. The reader starts first: when the
    // build then cannot start, the `Command` drops the write end and the
    // reader ends at end of file.
    let (pipe, writes) = io::pipe().map_err(StartError::Pipe)?;
    let stderr = writes.try_clone().map_err(StartError::Pipe)?;
    let (sender, lines) = channel::sync_channel(LINES_IN_FLIGHT);
    thread::Builder::new()
        .name("wm-build-output".to_owned())
        .spawn(move || {
            read_lines(pipe, |line| {
                let log = failed_log(&line);
                sender.send(Heard::Line(line)).is_ok()
                    && log.is_none_or(|path| sender.send(Heard::Output(read_log(&path))).is_ok())
            });
        })
        .map_err(StartError::Reader)?;
    let mut command = Command::new(&program);
    command
        .args(["build", "--json"])
        .stdin(Stdio::null())
        .stdout(writes)
        .stderr(stderr)
        .process_group(0);
    let mut child = command.spawn().map_err(StartError::Spawn)?;
    // The write ends go with the `Command`, so only the build holds them
    // and the reader sees end of file when it exits.
    drop(command);
    let pid = match pid_of(&child) {
        Ok(pid) => pid,
        Err(err) => {
            kill_and_reap(&mut child);
            return Err(StartError::Pid(err));
        }
    };
    info!(pid = child.id(), program = %program.display(), "started the config's build");
    shared.state.borrow_mut().running = Some(Running {
        id,
        pid,
        aborted: false,
        outcome: None,
        listed: Vec::new(),
        output: None,
        reap: Reap::Waiting,
        closed: false,
    });
    let read = Rc::clone(shared);
    let inserted = handle.insert_source(lines, move |line, (), data| match line {
        Line::Msg(Heard::Line(line)) => heard(&read, id, &line),
        Line::Msg(Heard::Output(output)) => {
            with_running(&read, id, |running| running.output = Some(output));
        }
        Line::Closed => {
            with_running(&read, id, |running| running.closed = true);
            finish_if_done(&read, id, data);
        }
    });
    if let Err(err) = inserted {
        kill_and_reap(&mut child);
        shared.state.borrow_mut().running = None;
        return Err(StartError::Watch(err.error));
    }
    watch(shared, id, child)
}

/// The pid of `child`, which nothing has reaped.
fn pid_of(child: &Child) -> io::Result<Pid> {
    Pid::from_raw(i32::try_from(child.id()).map_err(io::Error::other)?)
        .ok_or_else(|| io::Error::other("the build has no pid"))
}

/// Reap the build once its pidfd says it exited.
fn watch<D: 'static>(shared: &Rc<Shared<D>>, id: u64, mut child: Child) -> Result<(), StartError> {
    let handle = shared.state.borrow().handle.clone();
    let pidfd = match pidfd_of(&child) {
        Ok(pidfd) => pidfd,
        Err(err) => {
            // Without a pidfd nothing can tell when it exits: end it here.
            let status = kill_and_reap(&mut child);
            exited(shared, id, killed(status));
            return Err(StartError::Pid(err));
        }
    };
    let reaped = Rc::clone(shared);
    let watched = when_exited(&handle, child, pidfd, move |exit, data| {
        let reap = match exit {
            Ok(status) => Reap::Exited(status),
            Err(err) => {
                error!(%err, "could not reap the config's build");
                Reap::Lost
            }
        };
        exited(&reaped, id, reap);
        finish_if_done(&reaped, id, data);
    });
    if let Err((mut running, err)) = watched {
        let status = kill_and_reap(&mut running);
        exited(shared, id, killed(status));
        return Err(StartError::Watch(err));
    }
    Ok(())
}

/// Change the build `id` with `change`, while it runs.
fn with_running<D: 'static>(shared: &Rc<Shared<D>>, id: u64, change: impl FnOnce(&mut Running)) {
    if let Some(running) = shared.state.borrow_mut().running.as_mut()
        && running.id == id
    {
        change(running);
    }
}

/// The build `id` exited, or it could not be reaped, as `reap` says.
fn exited<D: 'static>(shared: &Rc<Shared<D>>, id: u64, reap: Reap) {
    with_running(shared, id, |running| running.reap = reap);
}

/// The reap of a child that `kill_and_reap` ended.
fn killed(status: Option<ExitStatus>) -> Reap {
    status.map_or(Reap::Lost, Reap::Exited)
}

/// A line of the build `id`'s output: log an event, keep a result.
fn heard<D: 'static>(shared: &Rc<Shared<D>>, id: u64, line: &str) {
    match read_said(line) {
        Some(Said::Event { event, message }) => match event {
            Severity::Notice | Severity::Success => info!(said = %message, "the config's build"),
            Severity::Warning | Severity::Failure => warn!(said = %message, "the config's build"),
        },
        Some(Said::Diagnostic { diagnostic }) => with_running(shared, id, |running| {
            running.listed.push(diagnostic);
        }),
        Some(Said::Result(outcome)) => with_running(shared, id, |running| {
            running.outcome = Some(outcome);
        }),
        None => info!(line, "the config's build printed"),
    }
}

/// Once the build `id` is reaped and its pipe is closed, act on its
/// result, then start the build that follows it, if one does.
fn finish_if_done<D: 'static>(shared: &Rc<Shared<D>>, id: u64, data: &mut D) {
    let (ended, again) = {
        let mut state = shared.state.borrow_mut();
        let done = state.running.as_ref().is_some_and(|running| {
            running.id == id && running.closed && !matches!(running.reap, Reap::Waiting)
        });
        if !done {
            return;
        }
        (state.running.take(), std::mem::take(&mut state.again))
    };
    let (home, chord) = {
        let state = shared.state.borrow();
        (state.home.clone(), state.restart.clone())
    };
    if let Some(ended) = ended {
        if ended.aborted {
            info!("the aborted build of the config ended");
        } else if let Some(end) = end_of(ended, home.as_deref(), chord.as_deref()) {
            let mut restart = shared.restart.borrow_mut();
            restart(end, data);
        }
    }
    if again {
        info!("building the config again, as a restart asked during the last build");
        if let Some(diagnostic) = start(shared) {
            let mut restart = shared.restart.borrow_mut();
            restart(BuildEnd::Failed(vec![diagnostic]), data);
        }
    }
}

/// A `failed` result of the config's build, as its last line says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FailedResult {
    /// The kind of the failure.
    pub(crate) failure: BuildFailure,
    /// Why, as the front door says it.
    pub(crate) message: String,
    /// The kept build log, when the result names one.
    pub(crate) log: Option<String>,
    /// How many diagnostics a check that found errors in the config
    /// listed on the lines before the result.
    pub(crate) diagnostics: Option<usize>,
    /// The check's report, which lists the diagnostics of a check that
    /// found errors, when the result names one: at the session's start,
    /// where one argument cannot carry them all.
    pub(crate) report: Option<String>,
}

/// The diagnostics and the log record of a build that failed, from its
/// `failed` result and the read of the log it names.
///
/// A failed check whose `listed` diagnostics, the lines before its
/// result, each came and read gives each of them, as the new WM made
/// them. Any other failed build gives one diagnostic of its kind. `read` is what [`read_log`] gave of the log: `None`
/// when the result named no log, `Some(Ok)` with what it read, or
/// `Some(Err)` when the log could not be read. A path under `home` shows
/// with `~`, and the diagnostic names `restart`, the session's restart
/// chord. `at` picks the words: mod+q's rebuild keeps the running WM,
/// the session's start starts the last WM that built. Both paths call
/// this one, so a failed build is worded once.
pub(crate) fn failed_diagnostics(
    failed: &FailedResult,
    listed: &[String],
    read: Option<io::Result<BuildOutput>>,
    home: Option<&std::ffi::OsStr>,
    restart: Option<&str>,
    at: BuildAt,
) -> Vec<Diagnostic> {
    let FailedResult {
        failure,
        message,
        log,
        diagnostics,
        ..
    } = failed;
    let (failure, log) = (*failure, log.as_deref());
    let checked = check_diagnostics(failure, *diagnostics, listed);
    if let Some(found) = checked.found {
        match at {
            BuildAt::Rebuild => warn!(
                failure = failure.word(),
                said = %message,
                log,
                diagnostics = found.len(),
                "the new WM's config fails to load; the WM keeps running"
            ),
            BuildAt::Start => warn!(
                failure = failure.word(),
                said = %message,
                log,
                diagnostics = found.len(),
                "the new WM's config fails to load; the last WM that built starts"
            ),
        }
        return found;
    }
    let (output, unread) = match read {
        Some(Ok(output)) => (Some(output), None),
        Some(Err(err)) => (None, Some(err.to_string())),
        None => (None, None),
    };
    let shown = log.map(|log| diag::shown_path(log, home));
    let diagnostic = diag::build_failed(
        failure,
        message,
        shown.as_deref(),
        output.as_ref(),
        restart,
        at,
    );
    let unreadable = checked.unreadable.as_deref();
    // The record carries the diagnostic's excerpt: the whole output
    // is in the kept log it names.
    match at {
        BuildAt::Rebuild => warn!(
            failure = failure.word(),
            said = %message,
            log,
            output = diagnostic.output.as_deref(),
            unread,
            unreadable,
            "the config's build failed; the WM keeps running"
        ),
        BuildAt::Start => warn!(
            failure = failure.word(),
            said = %message,
            log,
            output = diagnostic.output.as_deref(),
            unread,
            unreadable,
            "the config's build failed; the last WM that built starts"
        ),
    }
    vec![diagnostic]
}

/// How a build that ended ends, with its log lines: the WM it restarts, the
/// diagnostic of its failure, or nothing when it named no WM. A path under
/// `home` shows with `~`, and the diagnostic names `restart`, the
/// session's restart chord.
fn end_of(
    ended: Running,
    home: Option<&std::ffi::OsStr>,
    restart: Option<&str>,
) -> Option<BuildEnd> {
    let status = match ended.reap {
        Reap::Exited(status) => Some(status),
        Reap::Waiting | Reap::Lost => None,
    };
    match ended.outcome {
        Some(Outcome::Built { wm }) => {
            let command = command_of(wm);
            if command.is_some() {
                info!("the config built; restarting the WM");
            } else {
                warn!("the config's build named no WM; the WM keeps running");
            }
            command.map(BuildEnd::Restart)
        }
        Some(Outcome::NoConfig { message, wm }) => {
            let command = command_of(wm);
            if command.is_some() {
                info!(said = %message, "there is no config to build; restarting the stock WM");
            } else {
                warn!(said = %message, "there is no config to build, and the build named no stock WM; the WM keeps running");
            }
            command.map(BuildEnd::Restart)
        }
        Some(Outcome::Failed {
            failure,
            message,
            log,
            diagnostics,
            report,
        }) => Some(BuildEnd::Failed(failed_diagnostics(
            &FailedResult {
                failure,
                message,
                log,
                diagnostics,
                report,
            },
            &ended.listed,
            ended.output,
            home,
            restart,
            BuildAt::Rebuild,
        ))),
        None => {
            warn!(status = ?status, "the config's build ended without a result; the WM keeps running");
            Some(BuildEnd::Failed(vec![diag::build_no_result(
                status, restart,
            )]))
        }
    }
}

/// What a failed build's listed diagnostics give.
#[derive(Debug, PartialEq)]
struct Checked {
    /// Each diagnostic of a failed check that lists one or more, when
    /// every one of them came and reads.
    found: Option<Vec<Diagnostic>>,
    /// Why the listed diagnostics do not read, if they do not.
    unreadable: Option<String>,
}

/// The diagnostics a failed build lists: each, when the failure is a
/// failed check whose result counts one or more, and each of the
/// `listed` lines before it came and reads. Otherwise none, with why,
/// such as a line that did not come whole. A build of another kind lists
/// none.
fn check_diagnostics(failure: BuildFailure, counted: Option<usize>, listed: &[String]) -> Checked {
    let none = Checked {
        found: None,
        unreadable: None,
    };
    if failure != BuildFailure::CheckFoundErrors {
        return none;
    }
    let counted = counted.unwrap_or(0);
    if counted == 0 && listed.is_empty() {
        return none;
    }
    if listed.len() != counted {
        return Checked {
            found: None,
            unreadable: Some(format!(
                "its result counts {counted} diagnostics, and {} came whole",
                listed.len()
            )),
        };
    }
    match listed
        .iter()
        .map(|text| read_diagnostic(text))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(found) => Checked {
            found: Some(found),
            unreadable: None,
        },
        Err(why) => Checked {
            found: None,
            unreadable: Some(why),
        },
    }
}

/// The diagnostic whose CBOR the text holds in hexadecimal, or why it
/// holds none.
fn read_diagnostic(text: &str) -> Result<Diagnostic, String> {
    let bytes = from_hex(text).ok_or_else(|| format!("{text:?} is not hexadecimal"))?;
    Diagnostic::from_bytes(&bytes).map_err(|err| format!("{text:?} holds no diagnostic: {err}"))
}

/// The bytes that the text writes as hexadecimal, two digits a byte, or
/// none for a text that is not.
fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| {
            // `from_str_radix` takes a sign too: only two digits make a byte.
            if !pair.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()
        })
        .collect()
}

/// Give each line of `pipe`, without its newline, to `send`, until end of
/// file or until `send` says no one listens. A line past [`LINE_MAX`]
/// keeps its first bytes, and a byte that is not UTF-8 shows as U+FFFD.
fn read_lines(pipe: impl Read, mut send: impl FnMut(String) -> bool) {
    let mut pipe = BufReader::new(pipe);
    let mut line = Vec::new();
    loop {
        line.clear();
        let limit = u64::try_from(LINE_MAX).unwrap_or(u64::MAX);
        match (&mut pipe).take(limit).read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                warn!(%err, "the output of the config's build could not be read");
                break;
            }
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() >= LINE_MAX && pipe.skip_until(b'\n').is_err() {
            break;
        }
        if !send(String::from_utf8_lossy(&line).into_owned()) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{
        assert_ends_with, assert_not_contains, assert_ok, assert_some, assert_starts_with, hint,
    };

    use super::*;

    #[test]
    fn an_event_line_reads_with_its_severity() {
        assert_eq!(
            read_said(r#"{"event":"warning","message":"slow"}"#),
            Some(Said::Event {
                event: Severity::Warning,
                message: "slow".to_owned()
            })
        );
    }

    #[test]
    fn each_result_reads() {
        assert_eq!(
            read_said(r#"{"result":"built","wm":["/wm","-v"]}"#),
            Some(Said::Result(Outcome::Built {
                wm: vec!["/wm".to_owned(), "-v".to_owned()]
            }))
        );
        assert_eq!(
            read_said(r#"{"result":"no-config","message":"none","wm":["/front","stock-wm"]}"#),
            Some(Said::Result(Outcome::NoConfig {
                message: "none".to_owned(),
                wm: vec!["/front".to_owned(), "stock-wm".to_owned()]
            }))
        );
        assert_eq!(
            read_said(r#"{"result":"failed","failure":"tool-missing","message":"broke"}"#),
            Some(Said::Result(Outcome::Failed {
                failure: BuildFailure::ToolMissing,
                message: "broke".to_owned(),
                log: None,
                diagnostics: None,
                report: None
            }))
        );
        assert_eq!(
            read_said(
                r#"{"result":"failed","failure":"step-failed","message":"broke","log":"/l"}"#
            ),
            Some(Said::Result(Outcome::Failed {
                failure: BuildFailure::StepFailed,
                message: "broke".to_owned(),
                log: Some("/l".to_owned()),
                diagnostics: None,
                report: None
            }))
        );
    }

    #[test]
    fn a_failed_checks_result_reads_with_its_count_and_each_diagnostic_a_line() {
        assert_eq!(
            read_said(
                r#"{"result":"failed","failure":"check-found-errors","message":"broke","log":"/l","diagnostics":2}"#
            ),
            Some(Said::Result(Outcome::Failed {
                failure: BuildFailure::CheckFoundErrors,
                message: "broke".to_owned(),
                log: Some("/l".to_owned()),
                diagnostics: Some(2),
                report: None
            }))
        );
        assert_eq!(
            read_said(r#"{"diagnostic":"a0"}"#),
            Some(Said::Diagnostic {
                diagnostic: "a0".to_owned()
            })
        );
        assert_eq!(
            [
                BuildFailure::CheckFoundErrors,
                BuildFailure::CheckUnreadable,
                BuildFailure::CheckGaveNoReport,
                BuildFailure::CheckTimedOut
            ]
            .map(BuildFailure::word),
            [
                "check-found-errors",
                "check-unreadable",
                "check-gave-no-report",
                "check-timed-out"
            ]
        );
    }

    #[test]
    fn hexadecimal_reads_two_digits_a_byte_and_nothing_else() {
        assert_eq!(from_hex("00ff7A"), Some(vec![0x00, 0xff, 0x7a]));
        assert_eq!(from_hex(""), Some(Vec::new()));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex("+1"), None);
        assert_eq!(from_hex("é0"), None);
    }

    /// A diagnostic of the WM's load, as a check lists it.
    fn listed() -> (Diagnostic, String) {
        let diagnostic = Diagnostic {
            code: wmonad_proto::generated::diagnostics::Code::KeyReserved,
            severity: wmonad_proto::generated::diagnostics::Severity::Error,
            what: "reserved".to_owned(),
            next: "Bind another key, then rebuild the config.".to_owned(),
            location: None,
            subject: None,
            output: None,
        };
        let bytes = assert_ok!("the diagnostic's bytes", diagnostic.to_bytes());
        (diagnostic, test_assert::bytes::hex(&bytes))
    }

    #[test]
    fn a_failed_check_gives_each_diagnostic_it_lists_when_each_reads() {
        let (diagnostic, text) = listed();
        assert_eq!(
            check_diagnostics(
                BuildFailure::CheckFoundErrors,
                Some(2),
                &[text.clone(), text.clone()]
            ),
            Checked {
                found: Some(vec![diagnostic.clone(), diagnostic]),
                unreadable: None
            }
        );
        // One that does not read gives none, with why.
        let not_hex = check_diagnostics(
            BuildFailure::CheckFoundErrors,
            Some(2),
            &[text.clone(), "zz".to_owned()],
        );
        assert_eq!(not_hex.found, None);
        assert_some!("why a listed diagnostic does not read", not_hex.unreadable);
        let not_a_diagnostic =
            check_diagnostics(BuildFailure::CheckFoundErrors, Some(1), &["a0".to_owned()]);
        assert_some!("why bytes hold no diagnostic", not_a_diagnostic.unreadable);
        // Fewer lines than the result counts, as when one was cut, or more,
        // give none, with why.
        let missing = check_diagnostics(
            BuildFailure::CheckFoundErrors,
            Some(2),
            std::slice::from_ref(&text),
        );
        assert_eq!(missing.found, None);
        assert_eq!(
            missing.unreadable.as_deref(),
            Some("its result counts 2 diagnostics, and 1 came whole")
        );
        let uncounted = check_diagnostics(
            BuildFailure::CheckFoundErrors,
            None,
            std::slice::from_ref(&text),
        );
        assert_some!(
            "why lines the result does not count do not read",
            uncounted.unreadable
        );
        // A check that lists none, and a build of another kind, give none.
        let none = Checked {
            found: None,
            unreadable: None,
        };
        assert_eq!(
            check_diagnostics(BuildFailure::CheckFoundErrors, None, &[]),
            none
        );
        assert_eq!(
            check_diagnostics(BuildFailure::CheckFoundErrors, Some(0), &[]),
            none
        );
        assert_eq!(
            check_diagnostics(BuildFailure::StepFailed, Some(1), &[text]),
            none
        );
    }

    #[test]
    fn a_line_that_is_no_build_json_reads_as_none() {
        assert_eq!(read_said("ghc: panic"), None);
        assert_eq!(read_said(r#"{"result":"exploded"}"#), None);
    }

    #[test]
    fn a_command_takes_its_program_first_and_needs_one() {
        assert_eq!(
            command_of(vec!["/wm".to_owned(), "a".to_owned()]),
            Some(WmCommand {
                program: "/wm".into(),
                args: vec!["a".into()],
            })
        );
        assert_eq!(command_of(Vec::new()), None);
        assert_eq!(command_of(vec![String::new()]), None);
    }

    /// The lines `read_lines` gives of `bytes`.
    fn lines_of(bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        read_lines(bytes, |line| {
            lines.push(line);
            true
        });
        lines
    }

    #[test]
    fn lines_end_at_newlines_and_a_last_line_needs_none() {
        assert_eq!(lines_of(b"one\ntwo\nthree"), ["one", "two", "three"]);
    }

    #[test]
    fn a_long_line_keeps_its_first_bytes_and_the_next_line_follows() {
        let mut bytes = vec![b'x'; LINE_MAX + 10];
        bytes.extend_from_slice(b"\nnext\n");
        let lines = lines_of(&bytes);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].len(), LINE_MAX);
        assert_eq!(lines[1], "next");
    }

    /// The build log `read_log` reads of a file holding `bytes`.
    #[track_caller]
    fn read_of(bytes: &[u8]) -> BuildOutput {
        let folder = assert_ok!("a folder for the log", tempfile::tempdir());
        let path = folder.path().join("build-error.log");
        assert_ok!("the log's write", std::fs::write(&path, bytes));
        let path = assert_some!("a UTF-8 path", path.to_str());
        assert_ok!("the read of the log", read_log(path))
    }

    /// One read's bytes, as a size.
    fn one_read() -> usize {
        usize::try_from(LOG_READ_MAX).unwrap_or(usize::MAX)
    }

    /// Numbered lines of 8 bytes, `count` of them from `from`.
    fn numbered(from: usize, count: usize) -> Vec<u8> {
        (from..from + count)
            .flat_map(|n| format!("{:07}\n", n % 10_000_000).into_bytes())
            .collect()
    }

    #[test]
    fn a_short_log_reads_whole() {
        assert_eq!(
            read_of(b"one\ntwo\n"),
            BuildOutput::whole("one\ntwo\n".to_owned())
        );
    }

    #[test]
    fn a_log_of_two_reads_or_less_reads_whole() {
        let mut bytes = b"abc".to_vec();
        bytes.extend(numbered(0, (2 * one_read() - 3) / 8));
        assert!(bytes.len() <= 2 * one_read(), "two reads or less");
        assert!(bytes.len() > one_read() + 1000, "more than one read");
        let read = read_of(&bytes);
        assert_eq!(
            read,
            BuildOutput::whole(String::from_utf8_lossy(&bytes).into_owned())
        );
    }

    #[test]
    fn a_log_of_exactly_two_reads_reads_whole() {
        let mut bytes = b"ab\n".to_vec();
        bytes.extend(numbered(0, 2 * one_read() / 8));
        bytes.truncate(2 * one_read());
        assert_eq!(bytes.len(), 2 * one_read());
        let read = read_of(&bytes);
        assert_eq!(
            read,
            BuildOutput::whole(String::from_utf8_lossy(&bytes).into_owned())
        );
    }

    #[test]
    fn a_long_log_reads_its_start_to_a_whole_line_and_its_end_from_one() {
        // Three bytes before the numbered lines, so no read ends at a line's end.
        let mut bytes = b"ab\n".to_vec();
        bytes.extend(numbered(0, 2 * one_read() / 8 + 1000));
        bytes.extend_from_slice(b"the end\n");
        let read = read_of(&bytes);
        assert_ends_with!("the start", "\n", &read.head);
        assert!(
            read.head.len() <= one_read(),
            "the start is at most one read"
        );
        let last_of_start = assert_some!("the start's last line", read.head.lines().last());
        assert_eq!(last_of_start.len(), 7, "the start's last line is whole");
        let tail = assert_some!("the log's end", read.tail);
        assert_ends_with!("the end", "\nthe end\n", &tail);
        assert!(tail.len() <= one_read(), "the end is at most one read");
        let first_of_end = assert_some!("the end's first line", tail.lines().next());
        assert_eq!(first_of_end.len(), 7, "the end's first line is whole");
    }

    #[test]
    fn a_last_line_longer_than_one_read_gives_its_end_read() {
        let mut bytes = vec![b'a'; one_read()];
        bytes.extend(std::iter::repeat_n(b'b', one_read() + 10));
        bytes.push(b'\n');
        let read = read_of(&bytes);
        // The one line has no start in the read: its end is kept, and no
        // byte of the read before it.
        let tail = assert_some!("the log's end", read.tail);
        assert_eq!(tail.len(), one_read());
        assert_ends_with!("the line's end", "bb\n", &tail);
        assert_not_contains!("the line's end", "a", &tail);
    }

    /// A GHC error of three lines, its header at line 5 of wmonad.hs.
    const ERROR: &str = "wmonad.hs:5:9: error: [GHC-88464]\n    Variable not in scope: tal\n    Suggested fix: use tall\n";

    #[test]
    fn a_ghc_error_across_the_first_reads_end_is_found_whole() {
        // The first read's end falls before the error's mark, just after
        // it, and in its body.
        for before_end in [3, 20, 40, 60] {
            let hint = hint!("the excerpt").with(format_args!(
                "{before_end} bytes before the first read's end"
            ));
            let mut bytes = vec![b'x'; one_read() - before_end - 1];
            bytes.push(b'\n');
            bytes.extend_from_slice(ERROR.as_bytes());
            bytes.extend(numbered(0, 20_000));
            let (excerpt, place) = read_of(&bytes).excerpt();
            assert_starts_with(&hint, ERROR.trim_end(), &excerpt);
            assert_eq!(
                place.map(|at| at.line),
                Some(5),
                "{before_end} bytes before the end"
            );
        }
    }

    #[test]
    fn an_excerpt_that_stops_at_the_first_reads_end_is_marked_cut() {
        let mut bytes = vec![b'x'; one_read() - 60];
        bytes.push(b'\n');
        bytes.extend_from_slice(ERROR.as_bytes());
        bytes.extend(numbered(0, one_read() / 8 + 1000));
        let read = read_of(&bytes);
        let (excerpt, _) = read.excerpt();
        assert_starts_with!("the excerpt", "wmonad.hs:5:9: error:", &excerpt);
        assert_ends_with!("the excerpt", &format!("\n{}", diag::CUT_MARKER), &excerpt);
    }

    #[test]
    fn reading_stops_once_no_one_listens() {
        let mut heard = 0;
        read_lines(&b"a\nb\nc\n"[..], |_| {
            heard += 1;
            false
        });
        assert_eq!(heard, 1);
    }
}
