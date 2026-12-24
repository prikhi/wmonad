//! A scripted source of bytes: a reader that hands out chunks a test
//! chose, as a pipe hands out what its writer wrote.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read};

/// A reader of the chunks a test gives it, in order. A read takes no more
/// than the rest of the current chunk, so a chunk boundary is a read
/// boundary. A hook may run before the first byte of each chunk.
pub struct Chunks {
    left: VecDeque<Vec<u8>>,
    /// The number of the chunk to be read next.
    next: usize,
    /// Whether the current chunk's hook has run.
    started: bool,
    hook: Box<dyn FnMut(usize)>,
}

impl Chunks {
    /// A reader of `chunks`, in order.
    #[must_use]
    pub fn new(chunks: Vec<Vec<u8>>) -> Self {
        Self {
            left: chunks.into(),
            next: 0,
            started: false,
            hook: Box::new(|_| {}),
        }
    }

    /// A reader of `bytes` in chunks of `step` bytes, the last one shorter.
    ///
    /// # Panics
    ///
    /// When `step` is 0.
    #[must_use]
    pub fn split(bytes: &[u8], step: usize) -> Self {
        Self::new(bytes.chunks(step).map(<[u8]>::to_vec).collect())
    }

    /// Run `hook` with each chunk's number, from 0, before the chunk's
    /// first byte is read.
    #[must_use]
    pub fn before_each(mut self, hook: impl FnMut(usize) + 'static) -> Self {
        self.hook = Box::new(hook);
        self
    }
}

impl Read for Chunks {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(chunk) = self.left.front_mut() else {
            return Ok(0);
        };
        if !self.started {
            self.started = true;
            (self.hook)(self.next);
        }
        let n = buf.len().min(chunk.len());
        let rest = chunk.split_off(n);
        buf[..n].copy_from_slice(chunk);
        *chunk = rest;
        if chunk.is_empty() {
            self.left.pop_front();
            self.next += 1;
            self.started = false;
        }
        Ok(n)
    }
}

impl fmt::Debug for Chunks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Chunks")
            .field("left", &self.left.len())
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}
