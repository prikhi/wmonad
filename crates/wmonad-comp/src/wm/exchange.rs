//! The hello on the WM's socket, run in the event loop
//! (`docs/adr/0034-the-transport-and-a-frozen-hello.md`).
//!
//! [`exchange`] reads the WM's hello from its socket without blocking,
//! answers it in one write, and reports how the hello ended. The WM's
//! hello must come, and its answer be written, before the hello deadline.
//! A hello that comes late, ends early or is not a hello is a failed WM
//! start, as is an answer the WM does not read in time. A refusal is written and
//! the socket closed. An agreement hands the socket back for the session.

use std::cell::RefCell;
use std::io;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use thiserror::Error;
use tracing::{info, warn};
use wmonad_proto::EncodeError;
use wmonad_proto::generated::session::{HelloAck, HelloRefused, HelloVersion, SessionStart};

use super::clock_timer::ClockTimer;
use super::hello::{Answer, HelloError, agree, answer_bytes, read_hello};
use super::tap::{Direction, Tap};
use crate::chords::ReservedChords;
use crate::clock::Clock;
use crate::nonblocking::{self, Got, Sent};

/// How a hello ended.
#[derive(Debug)]
pub enum HelloEnd {
    /// Both sides speak a version, and the answer is written.
    Agreed(Agreed),
    /// The WM shares no major with this compositor. The refusal is
    /// written and the socket closed.
    Refused(HelloRefused),
    /// A failed WM start: the socket is closed and no answer was sent, or
    /// only part of one.
    Failed(HelloFailure),
}

/// A hello both sides agreed on.
#[derive(Debug)]
pub struct Agreed {
    /// The version both sides speak.
    pub ack: HelloAck,
    /// The WM's build, as its hello named it.
    pub build: Option<String>,
    /// The compositor's end of the WM's socket, non-blocking.
    pub socket: UnixStream,
    /// What the WM sent after its hello, for the session to read first.
    pub rest: Vec<u8>,
    /// The WM's spawn number, the one its session start sent it.
    pub spawn: u32,
}

/// Why a hello is a failed WM start.
#[derive(Debug, Error)]
pub enum HelloFailure {
    /// The hello deadline passed before the WM's hello came whole.
    #[error("the WM sent no hello before its deadline")]
    Late,
    /// The WM's hello came, but the WM did not read the answer before the
    /// hello deadline.
    #[error("the WM did not read the answer to its hello before its deadline")]
    Unread,
    /// The WM closed its end before its hello came whole.
    #[error("the WM closed its socket before its hello came whole")]
    Closed,
    /// What came is not a hello.
    #[error(transparent)]
    Hello(#[from] HelloError),
    /// The socket failed.
    #[error("the WM's socket failed during the hello: {0}")]
    Io(#[source] io::Error),
    /// The answer did not encode.
    #[error("the answer to the WM's hello did not encode: {0}")]
    Encode(#[source] EncodeError),
}

/// Why the hello could not start.
#[derive(Debug, Error)]
pub enum ExchangeError {
    /// The socket could not be made non-blocking.
    #[error("the WM's socket could not be made non-blocking: {0}")]
    NonBlocking(#[source] io::Error),
    /// The event loop did not take the socket or the deadline.
    #[error("the event loop refused the WM's hello: {0}")]
    EventLoop(#[source] smithay::reexports::calloop::Error),
}

/// The compositor's side of a WM's hello.
#[derive(Debug)]
pub struct HelloSide {
    /// The versions the compositor speaks.
    pub ours: Vec<HelloVersion>,
    /// What the WM is sent after an agreement.
    pub start: SessionStart,
    /// Hears every byte the hello moves.
    pub tap: Rc<dyn Tap>,
    /// This session's reserved chords, for a refusal's restart chord.
    pub chords: ReservedChords,
}

/// The most bytes one read takes from the socket.
const CHUNK: usize = 4096;

/// Run the hello on `socket` in the event loop, and call `done` once with
/// how it ended.
///
/// The compositor speaks `ours`, and sends `start` after an agreement. A
/// hello that has not come whole by `deadline` on `clock` is late, and an
/// answer not yet written by then is unread. A [`ClockTimer`] wakes the
/// loop at the deadline, and a check on each turn reads the clock.
///
/// # Errors
///
/// When the socket cannot be made non-blocking, or the event loop does not
/// take it or the deadline. `done` is then never called.
pub fn exchange<D: 'static>(
    handle: &LoopHandle<'static, D>,
    socket: UnixStream,
    side: HelloSide,
    clock: &Arc<dyn Clock>,
    deadline: Duration,
    done: impl FnOnce(HelloEnd, &mut D) + 'static,
) -> Result<(), ExchangeError> {
    socket
        .set_nonblocking(true)
        .map_err(ExchangeError::NonBlocking)?;
    let HelloSide {
        ours,
        start,
        tap,
        chords,
    } = side;
    let shared = Rc::new_cyclic(|weak: &std::rc::Weak<RefCell<Exchange<D>>>| {
        let weak = std::rc::Weak::clone(weak);
        let timer = ClockTimer::new(handle, Arc::clone(clock), move |data, now| {
            let shared = weak.upgrade()?;
            let mut shared = shared.borrow_mut();
            if shared.deadline > now {
                return Some(shared.deadline);
            }
            shared.late(data);
            None
        });
        RefCell::new(Exchange {
            stage: Stage::Reading { input: Vec::new() },
            ours,
            start,
            tap,
            chords,
            done: Some(Box::new(done)),
            handle: handle.clone(),
            timer,
            deadline,
            socket: None,
        })
    });
    let on_ready = Rc::clone(&shared);
    let socket_token = handle
        .insert_source(
            Generic::new(socket, Interest::BOTH, Mode::Edge),
            move |_, socket, data| Ok(on_ready.borrow_mut().ready(socket, data)),
        )
        .map_err(|err| ExchangeError::EventLoop(err.error))?;
    shared.borrow_mut().socket = Some(socket_token);
    let timer = shared.borrow().timer.clone();
    match timer.arm(deadline) {
        Ok(()) => Ok(()),
        Err(err) => {
            timer.cancel();
            handle.remove(socket_token);
            Err(ExchangeError::EventLoop(err))
        }
    }
}

/// Called once, with how the hello ended.
type Done<D> = Box<dyn FnOnce(HelloEnd, &mut D)>;

/// One hello in flight.
struct Exchange<D: 'static> {
    stage: Stage,
    ours: Vec<HelloVersion>,
    start: SessionStart,
    /// Hears every byte the hello moves.
    tap: Rc<dyn Tap>,
    /// This session's reserved chords, for a refusal's restart chord.
    chords: ReservedChords,
    /// Taken when the hello ends, so it runs once.
    done: Option<Done<D>>,
    handle: LoopHandle<'static, D>,
    /// The deadline, on the clock the hello runs on.
    timer: ClockTimer<D>,
    deadline: Duration,
    /// The socket's source, removed when the deadline ends the hello.
    socket: Option<RegistrationToken>,
}

/// Where a hello stands.
enum Stage {
    /// Reading the WM's hello: what has come of it.
    Reading { input: Vec<u8> },
    /// Writing the answer: what is still to write, and how it ends once
    /// written.
    Answering { output: Vec<u8>, then: Then },
    /// Ended: `done` has run.
    Ended,
}

/// How a hello ends once its answer is written.
enum Then {
    /// With the agreed version, the WM's build and what the WM sent after
    /// its hello.
    Agree {
        ack: HelloAck,
        build: Option<String>,
        rest: Vec<u8>,
    },
    /// With the refusal.
    Refuse(HelloRefused),
}

impl<D: 'static> Exchange<D> {
    /// Read and answer what the socket has, and say whether the event loop
    /// keeps the socket.
    fn ready(&mut self, socket: &UnixStream, data: &mut D) -> PostAction {
        let end = match std::mem::replace(&mut self.stage, Stage::Ended) {
            Stage::Reading { input } => self.read(socket, input),
            Stage::Answering { output, then } => {
                Self::answer(socket, self.tap.as_ref(), self.start.spawn, output, then)
            }
            Stage::Ended => return PostAction::Remove,
        };
        match end {
            Step::Wait(stage) => {
                self.stage = stage;
                PostAction::Continue
            }
            Step::End(end) => {
                self.end(end, data);
                PostAction::Remove
            }
        }
    }

    /// Read until the socket is empty or the hello is whole; then answer.
    fn read(&self, socket: &UnixStream, mut input: Vec<u8>) -> Step {
        let mut buf = [0; CHUNK];
        loop {
            match read_hello(&input) {
                Err(err) => return Step::End(HelloEnd::Failed(err.into())),
                Ok(Some((hello, rest))) => {
                    let rest = rest.to_vec();
                    let answer = agree(&hello, &self.ours, self.chords.restart_chord().as_deref());
                    let output = match answer_bytes(&answer, &self.start) {
                        Ok(output) => output,
                        Err(err) => return Step::End(HelloEnd::Failed(HelloFailure::Encode(err))),
                    };
                    let then = match answer {
                        Answer::Ack(ack) => Then::Agree {
                            ack,
                            build: hello.build,
                            rest,
                        },
                        Answer::Refused(refused) => Then::Refuse(refused),
                    };
                    return Self::answer(socket, self.tap.as_ref(), self.start.spawn, output, then);
                }
                Ok(None) => {}
            }
            match nonblocking::read(socket, &mut buf) {
                Ok(Got::End) => return Step::End(HelloEnd::Failed(HelloFailure::Closed)),
                Ok(Got::Bytes(read)) => {
                    self.tap
                        .bytes(self.start.spawn, Direction::FromWm, &buf[..read]);
                    input.extend_from_slice(&buf[..read]);
                }
                Ok(Got::Nothing) => return Step::Wait(Stage::Reading { input }),
                Err(err) => return Step::End(HelloEnd::Failed(HelloFailure::Io(err))),
            }
        }
    }

    /// Write what the socket takes of the answer; once all of it is out,
    /// the hello ends as `then` says.
    fn answer(
        socket: &UnixStream,
        tap: &dyn Tap,
        spawn: u32,
        mut output: Vec<u8>,
        then: Then,
    ) -> Step {
        while !output.is_empty() {
            match nonblocking::write(socket, &output) {
                Ok(Sent::Bytes(written)) => {
                    tap.bytes(spawn, Direction::ToWm, &output[..written]);
                    output.drain(..written);
                }
                Ok(Sent::Nothing) => return Step::Wait(Stage::Answering { output, then }),
                Err(err) => return Step::End(HelloEnd::Failed(HelloFailure::Io(err))),
            }
        }
        Step::End(match then {
            Then::Agree { ack, build, rest } => match socket.try_clone() {
                Ok(socket) => HelloEnd::Agreed(Agreed {
                    ack,
                    build,
                    socket,
                    rest,
                    spawn,
                }),
                Err(err) => HelloEnd::Failed(HelloFailure::Io(err)),
            },
            Then::Refuse(refused) => HelloEnd::Refused(refused),
        })
    }

    /// The deadline passed: a hello still in flight is late, and an
    /// answer still unwritten is unread.
    fn late(&mut self, data: &mut D) {
        let Some(failure) = overdue(&std::mem::replace(&mut self.stage, Stage::Ended)) else {
            return;
        };
        if let Some(socket) = self.socket.take() {
            self.handle.remove(socket);
        }
        self.end(HelloEnd::Failed(failure), data);
    }

    /// End the hello: drop the deadline, log, and report.
    fn end(&mut self, end: HelloEnd, data: &mut D) {
        self.timer.cancel();
        match &end {
            HelloEnd::Agreed(agreed) => info!(
                major = agreed.ack.major,
                minor = agreed.ack.minor,
                "the WM's hello agreed on a protocol version"
            ),
            HelloEnd::Refused(refused) => warn!(reason = %refused.reason, "refused the WM's hello"),
            HelloEnd::Failed(failure) => warn!(%failure, "the WM's hello failed"),
        }
        if let Some(done) = self.done.take() {
            done(end, data);
        }
    }
}

/// The failure of a hello still at `stage` when its deadline passes, or
/// `None` once it has ended.
const fn overdue(stage: &Stage) -> Option<HelloFailure> {
    match stage {
        Stage::Reading { .. } => Some(HelloFailure::Late),
        Stage::Answering { .. } => Some(HelloFailure::Unread),
        Stage::Ended => None,
    }
}

/// What one turn of the hello leaves.
enum Step {
    /// Wait for the socket, at this stage.
    Wait(Stage),
    /// The hello ended.
    End(HelloEnd),
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_matches, assert_none};

    use super::*;

    #[test]
    fn a_deadline_names_the_stage_it_caught() {
        let reading = Stage::Reading { input: Vec::new() };
        assert_matches!(
            "the failure of a deadline that caught the reading",
            overdue(&reading),
            Some(HelloFailure::Late)
        );
        let answering = Stage::Answering {
            output: vec![1],
            then: Then::Refuse(HelloRefused {
                reason: String::new(),
            }),
        };
        assert_matches!(
            "the failure of a deadline that caught the answering",
            overdue(&answering),
            Some(HelloFailure::Unread)
        );
        assert_none!(
            "the failure of a deadline after the end",
            overdue(&Stage::Ended)
        );
    }
}
