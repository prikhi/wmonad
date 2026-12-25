//! The config's rebuild on mod+q (`docs/architecture.md`, section 6.2).
//!
//! The compositor runs the front door's `build --json` as a child of its
//! own while the WM keeps running. The child's stdout and stderr are one
//! pipe, which a thread reads line by line into the event loop, so the
//! pipe drains whatever the loop does. Each line is a JSON object: an
//! event of the build, which is logged, then the result. A result of
//! `built` restarts the WM with the program it names. One of `no-config`
//! restarts the stock WM it names, with a notice that says how to start a
//! config. One of `failed` keeps the old WM and logs why. A line that is
//! no JSON is logged as it is. The build ends once its child is reaped and
//! its pipe is closed, whichever comes last.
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
use std::io::{self, BufRead, BufReader, Read};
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

use super::start::{kill_and_reap, pidfd_of, when_exited};
use super::supervisor::WmCommand;
use crate::chords::BusyPolicy;
use crate::log::MESSAGE_MAX;

/// The longest line of the build's output that is kept, the log hub's cap
/// on a message (`docs/architecture.md`, section 4.7); the rest of a longer
/// one is dropped.
const LINE_MAX: usize = MESSAGE_MAX;

/// How many lines may wait for the event loop before the reader waits.
const LINES_IN_FLIGHT: usize = 64;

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
    /// The build failed, and the log of the tool that ran, if one did.
    Failed {
        message: String,
        #[serde(default)]
        log: Option<String>,
    },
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

/// Where a build's restart goes: the WM to start.
type Restart<D> = Box<dyn FnMut(WmCommand, &mut D)>;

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
    /// Whether it is reaped, and how it exited.
    reap: Reap,
    /// Whether its pipe is closed and every line read.
    closed: bool,
}

impl<D: 'static> Rebuild<D> {
    /// A rebuild that runs `program build --json` on the event loop, and
    /// calls `restart` with the WM to start after a build. An aborted
    /// build gets `grace` to exit after SIGTERM.
    pub fn new(
        handle: &LoopHandle<'static, D>,
        program: PathBuf,
        grace: Duration,
        restart: impl FnMut(WmCommand, &mut D) + 'static,
    ) -> Self {
        Self(Rc::new(Shared {
            state: RefCell::new(State {
                handle: handle.clone(),
                program,
                grace,
                running: None,
                again: false,
                builds: 0,
            }),
            restart: RefCell::new(Box::new(restart)),
        }))
    }

    /// Whether a build runs.
    #[must_use]
    pub fn building(&self) -> bool {
        self.0.state.borrow().running.is_some()
    }

    /// Build the config, then restart the WM with what built. While a
    /// build runs, `busy` says what this request does.
    pub fn request(&self, busy: BusyPolicy) {
        let mut state = self.0.state.borrow_mut();
        let State { running, again, .. } = &mut *state;
        let Some(running) = running else {
            drop(state);
            info!("building the config to restart the WM");
            start(&self.0);
            return;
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

/// Start a build. One that cannot start is logged and leaves the WM as it
/// is.
fn start<D: 'static>(shared: &Rc<Shared<D>>) {
    if let Err(err) = try_start(shared) {
        warn!(%err, "the config's build could not start; the WM keeps running");
    }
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
        .spawn(move || read_lines(pipe, |line| sender.send(line).is_ok()))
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
        reap: Reap::Waiting,
        closed: false,
    });
    let read = Rc::clone(shared);
    let inserted = handle.insert_source(lines, move |line, (), data| match line {
        Line::Msg(line) => heard(&read, id, &line),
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
    if let Some(ended) = ended {
        if ended.aborted {
            info!("the aborted build of the config ended");
        } else if let Some(command) = restart_for(ended) {
            let mut restart = shared.restart.borrow_mut();
            restart(command, data);
        }
    }
    if again {
        info!("building the config again, as a restart asked during the last build");
        start(shared);
    }
}

/// The WM a build that ended restarts, if it restarts one, with its log
/// lines.
fn restart_for(ended: Running) -> Option<WmCommand> {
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
            command
        }
        Some(Outcome::NoConfig { message, wm }) => {
            let command = command_of(wm);
            if command.is_some() {
                info!(said = %message, "there is no config to build; restarting the stock WM");
            } else {
                warn!(said = %message, "there is no config to build, and the build named no stock WM; the WM keeps running");
            }
            command
        }
        Some(Outcome::Failed { message, log }) => {
            warn!(said = %message, log, "the config's build failed; the WM keeps running");
            None
        }
        None => {
            warn!(status = ?status, "the config's build ended without a result; the WM keeps running");
            None
        }
    }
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
            read_said(r#"{"result":"failed","message":"broke"}"#),
            Some(Said::Result(Outcome::Failed {
                message: "broke".to_owned(),
                log: None
            }))
        );
        assert_eq!(
            read_said(r#"{"result":"failed","message":"broke","log":"/l"}"#),
            Some(Said::Result(Outcome::Failed {
                message: "broke".to_owned(),
                log: Some("/l".to_owned())
            }))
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
