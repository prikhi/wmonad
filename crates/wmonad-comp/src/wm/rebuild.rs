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
//! process group gets SIGTERM, and its result counts for nothing.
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

use rustix::process::{Pid, Signal, kill_process_group};
use serde::Deserialize;
use smithay::reexports::calloop::channel::{self, Event as Line};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction};
use tracing::{debug, error, info, warn};

use super::start::{kill_and_reap, pidfd_of};
use super::supervisor::WmCommand;
use crate::chords::BusyPolicy;

/// The longest line of the build's output that is kept; the rest of a
/// longer one is dropped.
const LINE_MAX: usize = 64 * 1024;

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
    /// calls `restart` with the WM to start after a build.
    pub fn new(
        handle: &LoopHandle<'static, D>,
        program: PathBuf,
        restart: impl FnMut(WmCommand, &mut D) + 'static,
    ) -> Self {
        Self(Rc::new(Shared {
            state: RefCell::new(State {
                handle: handle.clone(),
                program,
                running: None,
                again: false,
                builds: 0,
            }),
            restart: RefCell::new(Box::new(restart)),
        }))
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
                info!("aborting the running build of the config to build it again");
                // Until it is reaped, its pid is its group's, and no other.
                if matches!(running.reap, Reap::Waiting)
                    && let Err(err) = kill_process_group(running.pid, Signal::TERM)
                {
                    debug!(%err, "could not signal the build");
                }
            }
            BusyPolicy::Ignore => {
                info!("a build of the config runs; this restart is ignored");
            }
        }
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
fn try_start<D: 'static>(shared: &Rc<Shared<D>>) -> io::Result<()> {
    let (handle, program, id) = {
        let mut state = shared.state.borrow_mut();
        state.builds += 1;
        (state.handle.clone(), state.program.clone(), state.builds)
    };
    // Std makes the pipe close-on-exec. The reader starts first: when the
    // build then cannot start, the `Command` drops the write end and the
    // reader ends at end of file.
    let (pipe, writes) = io::pipe()?;
    let stderr = writes.try_clone()?;
    let (sender, lines) = channel::sync_channel(LINES_IN_FLIGHT);
    thread::Builder::new()
        .name("wm-build-output".to_owned())
        .spawn(move || read_lines(pipe, |line| sender.send(line).is_ok()))?;
    let mut command = Command::new(&program);
    command
        .args(["build", "--json"])
        .stdin(Stdio::null())
        .stdout(writes)
        .stderr(stderr)
        .process_group(0);
    let mut child = command.spawn()?;
    // The write ends go with the `Command`, so only the build holds them
    // and the reader sees end of file when it exits.
    drop(command);
    let pid = match pid_of(&child) {
        Ok(pid) => pid,
        Err(err) => {
            kill_and_reap(&mut child);
            return Err(err);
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
        return Err(io::Error::other(err.error));
    }
    watch(shared, id, child)
}

/// The pid of `child`, which nothing has reaped.
fn pid_of(child: &Child) -> io::Result<Pid> {
    Pid::from_raw(i32::try_from(child.id()).map_err(io::Error::other)?)
        .ok_or_else(|| io::Error::other("the build has no pid"))
}

/// Reap the build once its pidfd says it exited.
fn watch<D: 'static>(shared: &Rc<Shared<D>>, id: u64, mut child: Child) -> io::Result<()> {
    let handle = shared.state.borrow().handle.clone();
    let pidfd = match pidfd_of(&child) {
        Ok(pidfd) => pidfd,
        Err(err) => {
            // Without a pidfd nothing can tell when it exits: end it here.
            let status = kill_and_reap(&mut child);
            exited(shared, id, killed(status));
            return Err(err);
        }
    };
    let slot = Rc::new(RefCell::new(Some(child)));
    let watched = Rc::clone(&slot);
    let reaped = Rc::clone(shared);
    let inserted = handle.insert_source(
        Generic::new(pidfd, Interest::READ, Mode::Level),
        move |_, _, data| {
            let mut held = watched.borrow_mut();
            let Some(running) = held.as_mut() else {
                return Ok(PostAction::Remove);
            };
            let status = match running.try_wait() {
                Ok(Some(status)) => Reap::Exited(status),
                Ok(None) => return Ok(PostAction::Continue),
                Err(err) => {
                    // Only a child that is not ours fails here, so watching
                    // on would spin; stop, and say so.
                    error!(%err, "could not reap the config's build");
                    Reap::Lost
                }
            };
            *held = None;
            drop(held);
            exited(&reaped, id, status);
            finish_if_done(&reaped, id, data);
            Ok(PostAction::Remove)
        },
    );
    if let Err(err) = inserted {
        if let Some(mut running) = slot.borrow_mut().take() {
            let status = kill_and_reap(&mut running);
            exited(shared, id, killed(status));
        }
        return Err(io::Error::other(err.error));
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
