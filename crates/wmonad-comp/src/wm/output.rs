//! The WM's stdout and stderr (`docs/architecture.md`, section 2.2; ADR
//! 0038).
//!
//! Both are one pipe. A thread of its own per WM reads it, so the pipe
//! drains whatever the event loop does, and each line becomes a record of
//! the WM in the hub with the target `wm.stderr` at `info`. The hub
//! filters nothing, so the thread asks the live filter for each line. A
//! line past the hub's message cap is cut as it is read: the thread keeps
//! the first [`MESSAGE_MAX`] bytes and counts the rest, so the record says
//! how long the line was and no line is held whole. The thread ends at end
//! of file, once the WM and every process that shares its output have
//! closed it.

use std::fmt;
use std::io::{self, BufRead, BufReader, PipeReader, Read};
use std::sync::Arc;
use std::thread;

use tracing::warn;

use super::log::STDERR_TARGET;
use crate::log::{Draft, Hub, Level, LiveFilter, MESSAGE_MAX, Process, Target};

/// How much of the pipe one read takes.
const READ_BYTES: usize = 64 * 1024;

/// Where a WM's stdout and stderr go.
#[derive(Clone)]
pub enum WmOutput {
    /// The compositor's own stdout and stderr, when no hub logs: a test's
    /// compositor that set none.
    Inherited,
    /// Records in `hub`, under `filter`, one per line.
    Logged {
        /// The process's log hub.
        hub: Arc<Hub>,
        /// The process's live log filter.
        filter: LiveFilter,
    },
}

impl WmOutput {
    /// Records in `hub` under `filter` when the compositor has both, else
    /// its own stdout and stderr.
    #[must_use]
    pub fn of(hub: Option<&Arc<Hub>>, filter: Option<&LiveFilter>) -> Self {
        match (hub, filter) {
            (Some(hub), Some(filter)) => Self::Logged {
                hub: Arc::clone(hub),
                filter: filter.clone(),
            },
            _ => Self::Inherited,
        }
    }
}

impl fmt::Debug for WmOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Inherited => "Inherited",
            Self::Logged { .. } => "Logged",
        })
    }
}

/// Read `pipe` on a thread of its own, as [`read_lines`] does.
///
/// # Errors
///
/// When the thread cannot start.
pub(super) fn read_in_thread(
    pipe: PipeReader,
    hub: Arc<Hub>,
    filter: LiveFilter,
) -> io::Result<()> {
    thread::Builder::new()
        .name("wm-output".to_owned())
        .spawn(move || read_lines(pipe, &hub, &filter))
        .map(drop)
}

/// Each line of `pipe` as a `wm.stderr` record of the WM in `hub`, while
/// `filter` lets `info` through for it, until end of file. A last line
/// with no newline counts as a line.
pub fn read_lines(pipe: impl Read, hub: &Hub, filter: &LiveFilter) {
    let target = stderr_target();
    let mut pipe = BufReader::with_capacity(READ_BYTES, pipe);
    let mut line = Line::default();
    loop {
        let chunk = match pipe.fill_buf() {
            Ok(chunk) => chunk,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                warn!(%err, "the WM's output could not be read");
                break;
            }
        };
        if chunk.is_empty() {
            break;
        }
        let (part, used, ends) = chunk
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or((chunk, chunk.len(), false), |at| {
                (&chunk[..at], at + 1, true)
            });
        line.push(part);
        pipe.consume(used);
        if ends {
            line.record(hub, filter, &target);
        }
    }
    if line.bytes > 0 {
        line.record(hub, filter, &target);
    }
}

/// The target of the WM's output.
fn stderr_target() -> Target {
    Target::new(STDERR_TARGET).unwrap_or_else(|_| Target::from_module_path("wmonad_comp::wm"))
}

/// The line being read: the bytes kept of it, and how many it has so far.
#[derive(Default)]
struct Line {
    kept: Vec<u8>,
    bytes: usize,
}

impl Line {
    /// Add `part`, keeping no more than the cap.
    fn push(&mut self, part: &[u8]) {
        let room = MESSAGE_MAX.saturating_sub(self.kept.len());
        self.kept
            .extend_from_slice(part.get(..room).unwrap_or(part));
        self.bytes += part.len();
    }

    /// Give the line to the hub, if the filter lets it through, and start
    /// the next.
    fn record(&mut self, hub: &Hub, filter: &LiveFilter, target: &Target) {
        let kept = std::mem::take(&mut self.kept);
        let bytes = std::mem::take(&mut self.bytes);
        if filter.lets(tracing::Level::INFO, STDERR_TARGET) {
            hub.record(Process::Wm, draft(kept, bytes, target));
        }
    }
}

/// The record of a line of `bytes` bytes, of which `kept` are kept. A
/// byte that is not UTF-8 shows as U+FFFD. A cut line ends before a
/// character it would split, holds no memory past the cap, and says how
/// long it was.
fn draft(mut kept: Vec<u8>, bytes: usize, target: &Target) -> Draft {
    let cut = bytes > kept.len();
    if cut
        && let Err(err) = std::str::from_utf8(&kept)
        && err.error_len().is_none()
    {
        kept.truncate(err.valid_up_to());
    }
    let mut message = String::from_utf8(kept)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned());
    let over = message.len() > MESSAGE_MAX;
    if over {
        message.truncate(message.floor_char_boundary(MESSAGE_MAX));
    }
    let mut draft = Draft::new(Level::Info, target.clone(), message);
    if cut || over {
        // A cut line grew in steps, or as it was shown: give back the rest.
        draft.message.shrink_to_fit();
        draft.mark_cut(bytes);
    }
    draft
}

#[cfg(test)]
mod tests {
    use super::Line;
    use crate::log::MESSAGE_MAX;

    #[test]
    fn a_line_keeps_no_more_than_the_cap_as_it_is_read() {
        let mut line = Line::default();
        for _ in 0..20 {
            line.push(&[b'x'; 1000]);
        }
        assert_eq!(line.kept.len(), MESSAGE_MAX);
        assert_eq!(line.bytes, 20_000);
    }
}
