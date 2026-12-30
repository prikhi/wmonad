//! The flight recorder: a bounded ring of everything that passes between
//! the compositor and its WMs (`docs/architecture.md`, section 4.6).
//!
//! The recorder is a [`Tap`]. It reassembles each WM's byte runs, one
//! stream per direction, into the magic and the frames they carry, and
//! keeps them verbatim, in order, each with a time on the compositor's
//! clock. A WM's `LogBatch` frames keep under their own budget, so a log
//! flood cannot push the cycles out. Within each budget the oldest go
//! first. A frame bigger than its budget keeps no bytes: a note names its
//! type and length, since a cut frame cannot be replayed. Bytes that do
//! not frame, where the session refuses the WM, keep their start, and the
//! rest of that stream is not recorded.
//!
//! A tap records and returns: recording runs while the session's state is
//! borrowed, so it only touches its own ring. A snapshot shares the
//! ring's bytes, so a dump takes it on the event loop and writes it on a
//! thread while recording goes on.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use wmonad_proto::Framed;
use wmonad_proto::frame::{HELLO_CAP, MAGIC, take_frame, take_magic};
use wmonad_proto::generated::log::LogBatch;
use wmonad_proto::generated::session::FRAME_CAP;

use super::tap::{Direction, Marker, Tap};
use crate::log::Clock;

/// The most bytes of frames to and from the WM the ring keeps, the owner's
/// pilot value on #61.
pub const FRAME_BUDGET: usize = 16 * 1024 * 1024;

/// The most bytes of the WM's `LogBatch` frames the ring keeps, under
/// their own budget: the owner's pilot value on #61.
pub const LOG_BUDGET: usize = 4 * 1024 * 1024;

/// The most notes, markers and oversized frames, the ring keeps. Notes
/// hold no bytes, so the budgets do not bound them, and every queue is
/// bounded (`docs/architecture.md`, section 4.7).
pub const NOTE_CAP: usize = 1024;

/// The most bytes kept of a stream that stopped framing: enough to see
/// the head that broke it.
pub const UNFRAMED_KEEP: usize = 4096;

/// What one kept entry costs a budget beyond its bytes: its place in the
/// ring and its bytes' shared allocation. Many small frames so cannot
/// hold more memory than the budget says.
pub const ENTRY_COST: usize = size_of::<(u64, Entry)>() + 2 * size_of::<usize>();

/// The buffer a stream keeps after a big frame, for the frames that
/// follow.
const KEPT_BUFFER: usize = 64 * 1024;

/// The WMs whose streams are reassembled at once: the newest, and the one
/// before it, whose last bytes can still come after the next WM spawned.
const STREAMS: usize = 2;

/// The ring's two byte budgets. Tests use small budgets through the same
/// code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    /// The most bytes of frames that are not `LogBatch` frames from the WM,
    /// and of the magic and bytes that do not frame.
    pub frames: usize,
    /// The most bytes of `LogBatch` frames from the WM.
    pub logs: usize,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            frames: FRAME_BUDGET,
            logs: LOG_BUDGET,
        }
    }
}

/// One entry of the ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// When it was recorded, on the compositor's clock.
    pub at: Duration,
    /// What was recorded.
    pub kind: EntryKind,
}

/// What one entry of the ring holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    /// Bytes that moved, verbatim.
    Moved {
        /// The spawn number of the WM they moved for.
        spawn: u32,
        /// Which way they moved.
        direction: Direction,
        /// What they are.
        what: Moved,
        /// The bytes.
        bytes: Arc<[u8]>,
    },
    /// A frame bigger than its budget. Its bytes are not kept, since a cut
    /// frame cannot be replayed.
    Oversized {
        /// The spawn number of the WM it moved for.
        spawn: u32,
        /// Which way it moved.
        direction: Direction,
        /// The type number its body names.
        number: u32,
        /// Its length, the body in bytes.
        length: u32,
    },
    /// An event the compositor knows that is not bytes on the socket.
    Marker(Marker),
}

/// What bytes that moved are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// The magic that starts a stream.
    Magic,
    /// One whole frame, its four-byte length included.
    Frame,
    /// The start of bytes that do not frame, at most [`UNFRAMED_KEEP`]
    /// of them. The stream records nothing after them.
    Unframed,
    /// The start of a magic or frame that had not all come when the
    /// snapshot was taken, at most [`UNFRAMED_KEEP`] bytes of it: what a
    /// WM that hangs part-way through a frame sent. Only a snapshot has
    /// these, after every other entry.
    Partial,
}

/// One WM's two streams, to it and from it, each with when the first
/// byte of its part of a frame came.
type Ways = [(Stream, Option<Duration>); 2];

/// The bounded ring, and the tap that fills it.
pub struct Recorder {
    ring: RefCell<Ring>,
    clock: Box<dyn Clock>,
}

impl fmt::Debug for Recorder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ring = self.ring.borrow();
        f.debug_struct("Recorder")
            .field("frame_bytes", &ring.frames.bytes)
            .field("log_bytes", &ring.logs.bytes)
            .field("notes", &ring.notes.len())
            .finish_non_exhaustive()
    }
}

impl Recorder {
    /// A recorder that keeps `budgets` and times its entries on `clock`.
    #[must_use]
    pub fn new(budgets: Budgets, clock: impl Clock) -> Self {
        Self {
            ring: RefCell::new(Ring::new(budgets)),
            clock: Box::new(clock),
        }
    }

    /// The wall time now, on the recorder's clock: when a snapshot is taken.
    #[must_use]
    pub fn wall(&self) -> jiff::Timestamp {
        self.clock.wall()
    }

    /// The ring's entries, oldest first, then the start of each frame
    /// that has not all come. The snapshot shares the ring's bytes, so
    /// taking it copies none of them but those starts.
    #[must_use]
    pub fn snapshot(&self) -> Vec<Entry> {
        let ring = self.ring.borrow();
        let mut entries = ring.snapshot();
        entries.extend(ring.partials());
        entries
    }
}

impl Tap for Recorder {
    fn bytes(&self, spawn: u32, direction: Direction, bytes: &[u8]) {
        let at = self.clock.mono();
        let mut ring = self.ring.borrow_mut();
        let mut pieces = Vec::new();
        let (stream, since) = ring.stream(spawn, direction);
        stream.feed(bytes, &mut pieces);
        // A part of a frame left now began in this run when the run
        // finished a frame or the stream had no part before.
        *since = match stream.partial() {
            None => None,
            Some(_) if !pieces.is_empty() || since.is_none() => Some(at),
            Some(_) => *since,
        };
        for piece in pieces {
            ring.keep(at, spawn, direction, piece);
        }
    }

    fn marker(&self, marker: Marker) {
        let at = self.clock.mono();
        self.ring.borrow_mut().note(Entry {
            at,
            kind: EntryKind::Marker(marker),
        });
    }
}

/// What a stream found in the bytes it was fed.
#[derive(Debug, PartialEq, Eq)]
enum Piece {
    Magic,
    Frame { number: u32, bytes: Vec<u8> },
    Unframed(Vec<u8>),
}

/// One direction of one WM's bytes, as far as they framed.
#[derive(Debug)]
enum Stream {
    /// Waiting for the magic, with what came of it.
    Magic(Vec<u8>),
    /// Past the magic, with the start of a frame not all here yet, and
    /// whether the hello's frame came: until it has, a frame holds at most
    /// the hello's cap, as the hello's reader allows.
    Frames { pending: Vec<u8>, past_hello: bool },
    /// The bytes stopped framing: the rest is not recorded.
    Broken,
}

impl Stream {
    /// Add `bytes`, and push each whole magic, frame or the start of
    /// bytes that do not frame to `out`.
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<Piece>) {
        match self {
            Self::Broken => return,
            Self::Magic(pending) | Self::Frames { pending, .. } => pending.extend_from_slice(bytes),
        }
        if let Self::Magic(pending) = self {
            match take_magic(pending) {
                Ok(None) => return,
                Ok(Some(rest)) => {
                    out.push(Piece::Magic);
                    *self = Self::Frames {
                        pending: rest.to_vec(),
                        past_hello: false,
                    };
                }
                Err(_) => return self.break_with(0, out),
            }
        }
        let Self::Frames {
            pending,
            past_hello,
        } = self
        else {
            return;
        };
        let mut start = 0;
        loop {
            let cap = if *past_hello { FRAME_CAP } else { HELLO_CAP };
            match take_frame(cap, &pending[start..]) {
                Ok(Some((frame, rest))) => {
                    *past_hello = true;
                    let end = pending.len() - rest.len();
                    out.push(Piece::Frame {
                        number: frame.number,
                        bytes: pending[start..end].to_vec(),
                    });
                    start = end;
                }
                Ok(None) => break,
                Err(_) => return self.break_with(start, out),
            }
        }
        pending.drain(..start);
        // A big frame that came whole leaves its buffer behind: give back
        // what the part left no longer needs.
        if pending.capacity() > KEPT_BUFFER && pending.len() < pending.capacity() / 4 {
            pending.shrink_to(pending.len().max(KEPT_BUFFER));
        }
    }

    /// The start of a magic or frame that has not all come, if any, at
    /// most [`UNFRAMED_KEEP`] bytes of it.
    fn partial(&self) -> Option<&[u8]> {
        match self {
            Self::Magic(pending) | Self::Frames { pending, .. } if !pending.is_empty() => {
                Some(&pending[..pending.len().min(UNFRAMED_KEEP)])
            }
            Self::Magic(_) | Self::Frames { .. } | Self::Broken => None,
        }
    }

    /// The bytes from `start` do not frame: keep their start and record
    /// nothing more.
    fn break_with(&mut self, start: usize, out: &mut Vec<Piece>) {
        if let Self::Magic(pending) | Self::Frames { pending, .. } = self {
            let bad = &pending[start..];
            out.push(Piece::Unframed(
                bad[..bad.len().min(UNFRAMED_KEEP)].to_vec(),
            ));
        }
        *self = Self::Broken;
    }
}

/// The entries of one byte budget, oldest first, each with its place in
/// the ring's order.
#[derive(Debug)]
struct Lane {
    held: VecDeque<(u64, Entry)>,
    bytes: usize,
    budget: usize,
}

impl Lane {
    const fn new(budget: usize) -> Self {
        Self {
            held: VecDeque::new(),
            bytes: 0,
            budget,
        }
    }

    /// Keep `entry` of `size` bytes, then drop the oldest until the lane
    /// is within its budget.
    fn push(&mut self, seq: u64, entry: Entry, size: usize) {
        self.held.push_back((seq, entry));
        self.bytes += size;
        while self.bytes > self.budget {
            let Some((_, oldest)) = self.held.pop_front() else {
                break;
            };
            self.bytes -= moved_len(&oldest);
        }
    }
}

/// The bytes a lane counts for an entry, its cost included.
fn moved_len(entry: &Entry) -> usize {
    match &entry.kind {
        EntryKind::Moved { bytes, .. } => bytes.len() + ENTRY_COST,
        EntryKind::Oversized { .. } | EntryKind::Marker(_) => 0,
    }
}

/// The ring: a lane per budget and the notes, and the streams being
/// reassembled.
struct Ring {
    /// The order of the next entry.
    seq: u64,
    frames: Lane,
    logs: Lane,
    notes: VecDeque<(u64, Entry)>,
    /// The newest WMs' streams, to the WM and from it, oldest WM first,
    /// each with when the first byte of its part of a frame came.
    streams: VecDeque<(u32, Ways)>,
}

impl Ring {
    const fn new(budgets: Budgets) -> Self {
        Self {
            seq: 0,
            frames: Lane::new(budgets.frames),
            logs: Lane::new(budgets.logs),
            notes: VecDeque::new(),
            streams: VecDeque::new(),
        }
    }

    /// The order for a new entry.
    const fn next(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// The stream of `spawn` in `direction`. A WM heard for the first
    /// time starts at the magic and forgets the oldest WM past [`STREAMS`].
    fn stream(&mut self, spawn: u32, direction: Direction) -> &mut (Stream, Option<Duration>) {
        let held = self.streams.iter().position(|(held, _)| *held == spawn);
        let index = held.unwrap_or_else(|| {
            if self.streams.len() == STREAMS {
                self.streams.pop_front();
            }
            self.streams.push_back((
                spawn,
                [
                    (Stream::Magic(Vec::new()), None),
                    (Stream::Magic(Vec::new()), None),
                ],
            ));
            self.streams.len() - 1
        });
        let way = match direction {
            Direction::ToWm => 0,
            Direction::FromWm => 1,
        };
        &mut self.streams[index].1[way]
    }

    /// Keep what a stream found, in its lane.
    fn keep(&mut self, at: Duration, spawn: u32, direction: Direction, piece: Piece) {
        let (what, bytes, logs) = match piece {
            Piece::Magic => (Moved::Magic, MAGIC.to_vec(), false),
            Piece::Unframed(bytes) => (Moved::Unframed, bytes, false),
            Piece::Frame { number, bytes } => {
                let logs = direction == Direction::FromWm && number == LogBatch::FRAME_TYPE;
                let budget = if logs {
                    self.logs.budget
                } else {
                    self.frames.budget
                };
                if bytes.len() + ENTRY_COST > budget {
                    let length = u32::try_from(bytes.len() - 4).unwrap_or(u32::MAX);
                    return self.note(Entry {
                        at,
                        kind: EntryKind::Oversized {
                            spawn,
                            direction,
                            number,
                            length,
                        },
                    });
                }
                (Moved::Frame, bytes, logs)
            }
        };
        let size = bytes.len() + ENTRY_COST;
        let entry = Entry {
            at,
            kind: EntryKind::Moved {
                spawn,
                direction,
                what,
                bytes: bytes.into(),
            },
        };
        let seq = self.next();
        let lane = if logs {
            &mut self.logs
        } else {
            &mut self.frames
        };
        lane.push(seq, entry, size);
    }

    /// Keep a note, dropping the oldest past [`NOTE_CAP`].
    fn note(&mut self, entry: Entry) {
        let seq = self.next();
        if self.notes.len() == NOTE_CAP {
            self.notes.pop_front();
        }
        self.notes.push_back((seq, entry));
    }

    /// The start of each stream's magic or frame that has not all come,
    /// as entries at the time its first byte came.
    fn partials(&self) -> Vec<Entry> {
        let mut found = Vec::new();
        for (spawn, ways) in &self.streams {
            for (direction, (stream, since)) in
                [(Direction::ToWm, &ways[0]), (Direction::FromWm, &ways[1])]
            {
                if let (Some(bytes), Some(at)) = (stream.partial(), *since) {
                    found.push(Entry {
                        at,
                        kind: EntryKind::Moved {
                            spawn: *spawn,
                            direction,
                            what: Moved::Partial,
                            bytes: bytes.into(),
                        },
                    });
                }
            }
        }
        found
    }

    /// Every entry, in the order it was recorded.
    fn snapshot(&self) -> Vec<Entry> {
        let mut lanes = [
            self.frames.held.iter().peekable(),
            self.logs.held.iter().peekable(),
            self.notes.iter().peekable(),
        ];
        let mut out =
            Vec::with_capacity(self.frames.held.len() + self.logs.held.len() + self.notes.len());
        loop {
            let oldest = lanes
                .iter_mut()
                .filter_map(|lane| lane.peek().map(|(seq, _)| *seq))
                .min();
            let Some(oldest) = oldest else {
                return out;
            };
            for lane in &mut lanes {
                if let Some((_, entry)) = lane.next_if(|(seq, _)| *seq == oldest) {
                    out.push(entry.clone());
                }
            }
        }
    }
}
