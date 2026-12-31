//! A joined WM's session on its socket: the compositor's side of the
//! manage cycle (`docs/architecture.md`, sections 4.1 and 4.7).
//!
//! [`WmSession::open`] takes the socket a hello agreed on. The compositor
//! pushes events with [`WmSession::push`]; on the loop's next idle turn
//! they go out in one `ManageStart`, unless a cycle is in flight, when
//! they wait for its answer. The WM's `ManageFinish` for the cycle in
//! flight is reported as the commands to apply together; one for another
//! cycle is late and dropped. [`WmSession::send_log_filter`] sends the WM
//! its log filter ahead of any cycle not yet sent, and each `LogBatch` the
//! WM sends is reported as it comes.
//!
//! The socket is read and written without blocking, through one calloop
//! source. What waits to be written is bounded at 32 MiB, two frames at
//! the cap: past it the WM is hung. That bound is the last guard, for a WM
//! that answers without reading; a WM that stops reading stops answering,
//! which the cycle's deadline catches (#56). A frame over the cap, one that
//! does not decode, or one the WM may not send ends the session, as does
//! the WM closing its end. The end shuts the socket down, so the WM exits
//! at its end of file, and the supervisor counts the failure.
//!
//! A cycle's wait for its answer runs on the session's clock against its
//! [`Deadlines`]: a soft miss is logged, and a WM that is hung by them
//! ends the session the same way. A [`ClockTimer`] wakes the loop at
//! the cycle in flight's next deadline, and a check on each turn of the
//! event loop looks at the deadlines, so a clock that a test moves
//! fires them too. The check also runs after each cycle starts and
//! each answer, so a deadline counts first over an answer that came
//! in the same turn.

use std::cell::RefCell;
use std::io;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use smithay::reexports::calloop::generic::{Generic, NoIoDrop};
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use thiserror::Error;
use tracing::{debug, info_span, warn};
use wmonad_proto::EncodeError;
use wmonad_proto::frame::{self, FrameError};
use wmonad_proto::generated::input::Point;
use wmonad_proto::generated::log::{LogBatch, LogFilterSet};
use wmonad_proto::generated::session::{Command, Event, FRAME_CAP, HelloAck, ManageFinish};
use wmonad_proto::wire::Framed;

use super::clock_timer::ClockTimer;
use super::cycle::{Answer, CycleCounter, Cycles};
use super::deadline::{Deadlines, Due, Hung, Watch};
use super::exchange::Agreed;
use super::saved::SavedState;
use super::tap::{Direction, Marker, Tap};
use crate::clock::Clock;
use crate::nonblocking::{self, Got, Sent};

/// How much may wait to be written to the WM: two frames at the cap.
pub const OUTPUT_CAP: usize = 2 * FRAME_CAP as usize;

/// What a session tells the compositor.
#[derive(Debug)]
pub enum SessionReport {
    /// The WM's answer to the cycle in flight: apply these together.
    Commands {
        /// The cycle's number.
        seq: u64,
        /// Its commands.
        commands: Vec<Command>,
    },
    /// A batch of the WM's log records, for the hub.
    Log(LogBatch),
    /// The session ended, and its socket is shut down.
    Ended(SessionEnd),
}

/// Why a session ended.
#[derive(Debug, Error)]
pub enum SessionEnd {
    /// The WM closed its end.
    #[error("the WM closed its socket")]
    Closed,
    /// A frame from the WM is over the cap or does not decode.
    #[error("the WM sent a bad frame: {0}")]
    Frame(#[source] FrameError),
    /// The WM sent a frame of a type it may not send.
    #[error("the WM sent a frame of type {0}, which it may not send")]
    Unexpected(u32),
    /// More than [`OUTPUT_CAP`] bytes waited for the WM to read.
    #[error("the WM read too slowly: over {OUTPUT_CAP} bytes waited for it")]
    Hung,
    /// The socket failed.
    #[error("the WM's socket failed: {0}")]
    Io(#[source] io::Error),
    /// A `ManageStart` is longer than a frame may be.
    #[error("a ManageStart of {length} bytes is over the frame cap of {FRAME_CAP}")]
    StartOverCap {
        /// The frame's length.
        length: usize,
    },
    /// A `ManageStart` did not encode.
    #[error("a ManageStart did not encode: {0}")]
    Encode(#[source] EncodeError),
    /// A `LogFilterSet` did not encode.
    #[error("a LogFilterSet did not encode: {0}")]
    EncodeFilter(#[source] EncodeError),
    /// The WM is hung by its cycles' deadlines.
    #[error("the WM is hung: {0}")]
    Deadline(#[source] Hung),
}

impl SessionEnd {
    /// What went wrong, in words for the user: what the WM did, or what
    /// the compositor could not do, with no cycle number, frame type or
    /// message name. The log record of the session's end keeps those.
    #[must_use]
    pub fn for_user(&self) -> String {
        match self {
            Self::Closed => "the WM closed its connection to the compositor".to_owned(),
            Self::Frame(_) => "the WM sent a message the compositor could not read".to_owned(),
            Self::Unexpected(_) => "the WM sent a message that a WM may not send".to_owned(),
            Self::Hung => "the WM stopped reading what the compositor sent it".to_owned(),
            Self::Io(_) => "the WM's connection to the compositor failed".to_owned(),
            Self::StartOverCap { .. } => {
                "the compositor had more to tell the WM than one message can carry".to_owned()
            }
            Self::Encode(_) | Self::EncodeFilter(_) => {
                "the compositor could not write a message to the WM".to_owned()
            }
            Self::Deadline(Hung::Unanswered { waited, .. }) => {
                format!("the WM did not answer for {:.1} s", waited.as_secs_f64())
            }
            Self::Deadline(Hung::Misses { count, within }) => format!(
                "the WM answered late {count} times within {} s",
                within.as_secs()
            ),
        }
    }
}

/// Why a session could not open.
#[derive(Debug, Error)]
pub enum SessionError {
    /// The socket could not be watched.
    #[error("the WM's socket could not be watched: {0}")]
    Watch(String),
    /// The socket could not be copied for its reader.
    #[error("the WM's socket could not be copied: {0}")]
    Socket(#[source] io::Error),
}

/// What a session takes from the compositor, which outlives it.
#[derive(Debug, Clone, Default)]
pub struct Carried {
    /// Numbers the cycles after those of the WMs before.
    pub cycles: CycleCounter,
    /// Holds the state the last WM saved, which the first cycle hands on,
    /// and keeps the state this one saves.
    pub saved: SavedState,
    /// Bound each cycle's wait for its answer.
    pub deadlines: Deadlines,
}

/// A joined WM's session, for the compositor to push events to. Its clones
/// share it.
pub struct WmSession<D: 'static> {
    shared: Rc<Shared<D>>,
}

impl<D: 'static> Clone for WmSession<D> {
    fn clone(&self) -> Self {
        Self {
            shared: Rc::clone(&self.shared),
        }
    }
}

impl<D: 'static> std::fmt::Debug for WmSession<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WmSession")
            .field("ended", &self.ended())
            .finish_non_exhaustive()
    }
}

/// Where a session reports.
type Report<D> = Box<dyn FnMut(SessionReport, &mut D)>;

/// The session's state and its report, apart, so a report never runs
/// while the state is borrowed.
struct Shared<D: 'static> {
    state: RefCell<State<D>>,
    report: RefCell<Report<D>>,
    /// The version the hello agreed on.
    ack: HelloAck,
    /// The WM's build, as its hello named it.
    build: Option<String>,
    /// Wakes the loop at the cycle in flight's next deadline, and
    /// looks at the deadlines on each turn.
    timer: ClockTimer<D>,
}

/// The session's state.
struct State<D: 'static> {
    handle: LoopHandle<'static, D>,
    socket: UnixStream,
    clock: Arc<dyn Clock>,
    /// Hears every byte the session moves.
    tap: Rc<dyn Tap>,
    /// The WM's spawn number, which the tap hears its bytes under.
    spawn: u32,
    cycles: Cycles,
    /// The deadlines of the cycles.
    deadlines: Deadlines,
    /// The soft misses so far.
    watch: Watch,
    /// Keeps the state the WM saves, for the next WM.
    saved: SavedState,
    /// What came from the WM that is not a whole frame yet.
    input: Vec<u8>,
    /// What waits to be written to the WM, from `written` on.
    output: Vec<u8>,
    /// How much of `output` is written already.
    written: usize,
    /// The socket's source, which reads it and writes what waits.
    reader: Option<RegistrationToken>,
    /// Whether an idle turn will start a cycle.
    flush_due: bool,
    ended: bool,
}

impl<D: 'static> WmSession<D> {
    /// Run the session of `agreed` on the event loop, reading the bytes
    /// that came after the hello first. `clock` gives each cycle its
    /// `now`, on the clock the session start was sent from, `tap` hears
    /// every byte the session moves, `carried` gives it what outlives it,
    /// and `report` hears each answer and the end.
    ///
    /// # Errors
    ///
    /// When the socket cannot be watched. The socket is then closed, as it
    /// drops.
    pub fn open(
        handle: &LoopHandle<'static, D>,
        agreed: Agreed,
        clock: Arc<dyn Clock>,
        tap: Rc<dyn Tap>,
        carried: Carried,
        report: impl FnMut(SessionReport, &mut D) + 'static,
    ) -> Result<Self, SessionError> {
        let reading = agreed.socket.try_clone().map_err(SessionError::Socket)?;
        let Carried {
            cycles,
            saved,
            deadlines,
        } = carried;
        let Agreed {
            ack,
            build,
            socket: stream,
            rest,
            spawn,
        } = agreed;
        let shared = Rc::new_cyclic(|weak: &std::rc::Weak<Shared<D>>| {
            let weak = std::rc::Weak::clone(weak);
            let timer = ClockTimer::new(handle, Arc::clone(&clock), move |data, now| {
                let shared = weak.upgrade()?;
                watch_deadlines(&shared, data, now)
            });
            Shared {
                state: RefCell::new(State {
                    handle: handle.clone(),
                    socket: stream,
                    clock,
                    tap,
                    spawn,
                    cycles: Cycles::counting(cycles).handing(saved.current()),
                    deadlines,
                    watch: Watch::default(),
                    saved,
                    input: rest,
                    output: Vec::new(),
                    written: 0,
                    reader: None,
                    flush_due: false,
                    ended: false,
                }),
                report: RefCell::new(Box::new(report)),
                ack,
                build,
                timer,
            }
        });
        let ready = Rc::clone(&shared);
        let reader = handle
            .insert_source(
                Generic::new(reading, Interest::BOTH, Mode::Edge),
                move |_, socket, data| Ok(on_ready(&ready, socket, data)),
            )
            .map_err(|err| SessionError::Watch(err.error.to_string()))?;
        shared.state.borrow_mut().reader = Some(reader);
        let first = Rc::clone(&shared);
        // The bytes after the hello may hold whole frames already.
        handle.insert_idle(move |data| take_frames(&first, data));
        Ok(Self { shared })
    }

    /// The version the WM's hello agreed on.
    #[must_use]
    pub fn ack(&self) -> HelloAck {
        self.shared.ack
    }

    /// The WM's build, if its hello named one.
    #[must_use]
    pub fn build(&self) -> Option<&str> {
        self.shared.build.as_deref()
    }

    /// Keep an event for the next cycle, which starts on the loop's next
    /// idle turn unless one is in flight.
    pub fn push(&self, event: Event) {
        let mut state = self.shared.state.borrow_mut();
        if state.ended {
            return;
        }
        state.cycles.push(event);
        drop(state);
        schedule_flush(&self.shared);
    }

    /// Keep where the pointer is now, for the next cycle to carry. It starts
    /// no cycle.
    pub fn pointer_at(&self, point: Point) {
        self.shared.state.borrow_mut().cycles.pointer_at(point);
    }

    /// Send the WM its log filter: it is queued now, so it goes out ahead
    /// of any cycle not yet started, and written on the loop's next idle
    /// turn. After the end it goes nowhere.
    pub fn send_log_filter(&self, set: &LogFilterSet) {
        if self.ended() {
            return;
        }
        let queued = {
            frame::encode_frame(set)
                .map_err(SessionEnd::EncodeFilter)
                .and_then(|bytes| {
                    if queue(&self.shared, bytes) {
                        Ok(())
                    } else {
                        Err(SessionEnd::Hung)
                    }
                })
        };
        let handle = self.shared.state.borrow().handle.clone();
        let shared = Rc::clone(&self.shared);
        handle.insert_idle(move |data| match queued {
            Ok(()) => write_out(&shared, data),
            Err(why) => end(&shared, why, data),
        });
    }

    /// Look at the cycle in flight's deadlines now, as each turn of the
    /// event loop does, so a clock that moved without a timer, as a test's
    /// does, fires them.
    pub fn check_deadlines(&self, data: &mut D) {
        self.shared.timer.check(data);
    }

    /// Whether the WM answered every cycle and no event waits for the next,
    /// so nothing the WM decides is pending.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.shared.state.borrow().cycles.idle()
    }

    /// Whether the session ended.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.shared.state.borrow().ended
    }

    /// End the session from the compositor's side, as for a WM that is
    /// replaced: stop watching the socket and shut it down. Nothing is
    /// reported, and an answer still on its way is never applied.
    pub fn close(&self) {
        stop(&self.shared);
    }
}

/// Start a cycle on the loop's next idle turn, once.
fn schedule_flush<D: 'static>(shared: &Rc<Shared<D>>) {
    let handle = {
        let mut state = shared.state.borrow_mut();
        if state.flush_due || state.ended {
            return;
        }
        state.flush_due = true;
        state.handle.clone()
    };
    let due = Rc::clone(shared);
    handle.insert_idle(move |data| flush(&due, data));
}

/// Start a cycle if one can start, and write what waits.
fn flush<D: 'static>(shared: &Rc<Shared<D>>, data: &mut D) {
    let started = {
        let mut state = shared.state.borrow_mut();
        state.flush_due = false;
        if state.ended {
            return;
        }
        let now = state.clock.mono();
        state.cycles.start(now)
    };
    let Some(start) = started else {
        return;
    };
    let bytes = match frame::encode_frame(&start) {
        Ok(bytes) => bytes,
        Err(err) => return end(shared, SessionEnd::Encode(err), data),
    };
    // The frame's body, after its four bytes of length, is what the cap
    // bounds.
    let length = bytes.len().saturating_sub(4);
    if length > FRAME_CAP as usize {
        return end(shared, SessionEnd::StartOverCap { length }, data);
    }
    if !queue(shared, bytes) {
        return end(shared, SessionEnd::Hung, data);
    }
    write_out(shared, data);
    shared.timer.check(data);
}

/// Look at the deadlines of the cycle in flight at `now`: log a soft
/// miss, end the session of a WM they find hung, and say when the next
/// deadline comes, or none when no cycle waits. The timer arms itself
/// from what this says.
fn watch_deadlines<D: 'static>(
    shared: &Rc<Shared<D>>,
    data: &mut D,
    now: Duration,
) -> Option<Duration> {
    loop {
        let (due, tap, spawn, waiting) = {
            let mut state = shared.state.borrow_mut();
            if state.ended {
                return None;
            }
            let (deadlines, waiting) = (state.deadlines, state.cycles.waiting());
            (
                state.watch.check(deadlines, waiting, now),
                Rc::clone(&state.tap),
                state.spawn,
                waiting,
            )
        };
        match due {
            Due::SoftMiss { seq, waited } => {
                tap.marker(Marker::DeadlineMiss {
                    spawn,
                    seq,
                    hard: false,
                });
                let _cycle = info_span!("manage", event = seq).entered();
                warn!(
                    waited_ms = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                    "the WM missed the cycle's soft deadline"
                );
            }
            Due::Hung(hung) => {
                // A hang is a miss too: the soft miss that made the count,
                // or the hard deadline's, so it marks the tap like the others.
                if let Some(cycle) = waiting {
                    tap.marker(Marker::DeadlineMiss {
                        spawn,
                        seq: cycle.seq,
                        hard: !matches!(hung, Hung::Misses { .. }),
                    });
                }
                end(shared, SessionEnd::Deadline(hung), data);
                return None;
            }
            Due::Wait(next) => return next.map(|remaining| now.saturating_add(remaining)),
        }
    }
}

/// Add `bytes` to what waits to be written, unless that would take it past
/// [`OUTPUT_CAP`]; whether they were added.
fn queue<D: 'static>(shared: &Rc<Shared<D>>, bytes: Vec<u8>) -> bool {
    let mut state = shared.state.borrow_mut();
    let over = state.output.len() - state.written + bytes.len() > OUTPUT_CAP;
    if !over {
        state.output.extend(bytes);
    }
    !over
}

/// Write what waits until the socket would block. The socket's source
/// writes the rest once it is writable again.
fn write_out<D: 'static>(shared: &Rc<Shared<D>>, data: &mut D) {
    let failed = {
        let mut state = shared.state.borrow_mut();
        let mut failed = None;
        while state.written < state.output.len() {
            let written = nonblocking::write(&state.socket, &state.output[state.written..]);
            match written {
                Ok(Sent::Bytes(count)) => {
                    let from = state.written;
                    state.tap.bytes(
                        state.spawn,
                        Direction::ToWm,
                        &state.output[from..from + count],
                    );
                    state.written += count;
                }
                Ok(Sent::Nothing) => break,
                Err(err) => {
                    failed = Some(err);
                    break;
                }
            }
        }
        if state.written == state.output.len() {
            state.output.clear();
            state.written = 0;
        }
        failed
    };
    if let Some(err) = failed {
        end(shared, SessionEnd::Io(err), data);
    }
}

/// The socket is readable or writable: read all that came and act on its
/// frames, then write what waits. Edge-triggered, so both run until the
/// socket would block.
fn on_ready<D: 'static>(
    shared: &Rc<Shared<D>>,
    socket: &NoIoDrop<UnixStream>,
    data: &mut D,
) -> PostAction {
    // While the source runs, `end` must not remove it: it removes itself
    // by its answer.
    let token = shared.state.borrow_mut().reader.take();
    // `Read` is for a shared reference to a socket, so the source's copy
    // reads through one.
    let stream: &UnixStream = socket;
    let mut buf = [0_u8; 16_384];
    loop {
        match nonblocking::read(stream, &mut buf) {
            Ok(Got::End) => {
                take_frames(shared, data);
                return closing(shared, SessionEnd::Closed, data);
            }
            Ok(Got::Bytes(count)) => {
                {
                    let mut state = shared.state.borrow_mut();
                    state
                        .tap
                        .bytes(state.spawn, Direction::FromWm, &buf[..count]);
                    state.input.extend_from_slice(&buf[..count]);
                }
                // Act on each frame as it comes, so a frame over the cap
                // ends the session before more of it is read.
                take_frames(shared, data);
                if shared.state.borrow().ended {
                    return PostAction::Remove;
                }
            }
            Ok(Got::Nothing) => break,
            Err(err) => return closing(shared, SessionEnd::Io(err), data),
        }
    }
    take_frames(shared, data);
    write_out(shared, data);
    let mut state = shared.state.borrow_mut();
    if state.ended {
        PostAction::Remove
    } else {
        state.reader = token;
        PostAction::Continue
    }
}

/// End the session from inside its socket's source, which removes itself.
fn closing<D: 'static>(shared: &Rc<Shared<D>>, why: SessionEnd, data: &mut D) -> PostAction {
    end(shared, why, data);
    PostAction::Remove
}

/// Act on each whole frame that came from the WM.
fn take_frames<D: 'static>(shared: &Rc<Shared<D>>, data: &mut D) {
    loop {
        let taken = {
            let mut state = shared.state.borrow_mut();
            if state.ended {
                return;
            }
            let (frame, rest_len) = match frame::take_frame(FRAME_CAP, &state.input) {
                Ok(Some((frame, rest))) => (decode(frame), rest.len()),
                Ok(None) => return,
                Err(err) => (Err(SessionEnd::Frame(err)), 0),
            };
            let used = state.input.len() - rest_len;
            state.input.drain(..used);
            frame
        };
        match taken {
            Ok(Taken::Finish(mut finish)) => {
                // A loop that stalled may read an answer and a deadline in
                // one turn: the deadline counts first.
                shared.timer.check(data);
                if shared.state.borrow().ended {
                    return;
                }
                let seq = finish.seq;
                let answer = {
                    let mut state = shared.state.borrow_mut();
                    // A late answer's state is still the WM's newest.
                    if let Some(saved) = finish.saved_state.take() {
                        state.saved.keep(saved);
                    }
                    let now = state.clock.mono();
                    state.cycles.finish(finish, now)
                };
                match answer {
                    Answer::Apply(commands) => {
                        {
                            let mut report = shared.report.borrow_mut();
                            report(SessionReport::Commands { seq, commands }, data);
                        }
                        shared.timer.check(data);
                        schedule_flush(shared);
                    }
                    Answer::Late { seq: late } => {
                        let _cycle = info_span!("manage", event = late).entered();
                        warn!("dropped a late answer from the WM");
                    }
                }
            }
            Ok(Taken::Batch(batch)) => {
                let mut report = shared.report.borrow_mut();
                report(SessionReport::Log(batch), data);
            }
            Err(why) => return end(shared, why, data),
        }
    }
}

/// A frame the WM may send, read.
enum Taken {
    /// An answer to a cycle.
    Finish(ManageFinish),
    /// A batch of log records.
    Batch(LogBatch),
}

/// Read a frame as one the WM may send.
fn decode(frame: frame::Frame<'_>) -> Result<Taken, SessionEnd> {
    if frame.number == ManageFinish::FRAME_TYPE {
        frame
            .message()
            .map(Taken::Finish)
            .map_err(SessionEnd::Frame)
    } else if frame.number == LogBatch::FRAME_TYPE {
        frame
            .message::<LogBatch>()
            .map(Taken::Batch)
            .map_err(SessionEnd::Frame)
    } else {
        Err(SessionEnd::Unexpected(frame.number))
    }
}

/// End the session once: stop watching the socket, shut it down, and
/// report why.
fn end<D: 'static>(shared: &Rc<Shared<D>>, why: SessionEnd, data: &mut D) {
    if !stop(shared) {
        return;
    }
    if matches!(why, SessionEnd::Closed) {
        debug!(%why, "the WM's session ended");
    } else {
        warn!(%why, "the WM's session ended");
    }
    let mut report = shared.report.borrow_mut();
    report(SessionReport::Ended(why), data);
}

/// Stop watching the socket and shut it down, once; whether this call did.
fn stop<D: 'static>(shared: &Rc<Shared<D>>) -> bool {
    {
        let mut state = shared.state.borrow_mut();
        if state.ended {
            return false;
        }
        state.ended = true;
        let handle = state.handle.clone();
        if let Some(reader) = state.reader.take() {
            handle.remove(reader);
        }
        shared.timer.cancel();
        state.output.clear();
        state.written = 0;
        if let Err(err) = state.socket.shutdown(std::net::Shutdown::Both) {
            debug!(%err, "the WM's socket was closed already");
        }
    }
    true
}
