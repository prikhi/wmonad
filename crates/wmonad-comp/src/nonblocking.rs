//! One read or one write on a socket that never waits. Each retries a
//! call that a signal interrupted, so its caller sees only what the
//! socket did.

use std::io::{self, ErrorKind, Read, Write};

/// What one read did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Got {
    /// This many bytes, at least one, are at the start of the buffer.
    Bytes(usize),
    /// The peer closed its end.
    End,
    /// Nothing is waiting: a read now would block.
    Nothing,
}

/// What one write did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    /// The socket took this many bytes, at least one.
    Bytes(usize),
    /// The socket is full: a write now would block.
    Nothing,
}

/// Read what is waiting into `buf`.
///
/// # Errors
///
/// Fails when the read fails for any reason but an interrupt or an empty
/// socket.
pub(crate) fn read(mut socket: impl Read, buf: &mut [u8]) -> io::Result<Got> {
    loop {
        match socket.read(buf) {
            Ok(0) => return Ok(Got::End),
            Ok(count) => return Ok(Got::Bytes(count)),
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(Got::Nothing),
            Err(err) => return Err(err),
        }
    }
}

/// Write as much of `bytes`, which is not empty, as the socket takes.
///
/// # Errors
///
/// Fails when the write fails for any reason but an interrupt or a full
/// socket, and with [`ErrorKind::WriteZero`] when the socket takes
/// nothing without saying why.
pub(crate) fn write(mut socket: impl Write, bytes: &[u8]) -> io::Result<Sent> {
    loop {
        match socket.write(bytes) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(count) => return Ok(Sent::Bytes(count)),
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(Sent::Nothing),
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use test_assert::assert_matches;

    use super::*;

    /// A socket that answers each call with the next of its results, for
    /// reads and writes alike.
    struct Scripted(VecDeque<io::Result<usize>>);

    impl Scripted {
        fn of(results: impl IntoIterator<Item = Result<usize, ErrorKind>>) -> Self {
            Self(
                results
                    .into_iter()
                    .map(|result| result.map_err(io::Error::from))
                    .collect(),
            )
        }

        fn next(&mut self) -> io::Result<usize> {
            self.0
                .pop_front()
                .unwrap_or_else(|| Err(ErrorKind::Other.into()))
        }
    }

    impl Read for Scripted {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            self.next()
        }
    }

    impl Write for Scripted {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            self.next()
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_read_says_what_the_socket_did() {
        let mut buf = [0; 8];
        for (result, got) in [
            (Ok(3), Got::Bytes(3)),
            (Ok(0), Got::End),
            (Err(ErrorKind::WouldBlock), Got::Nothing),
        ] {
            let read = read(Scripted::of([result]), &mut buf);
            assert_eq!(read.ok(), Some(got));
        }
    }

    #[test]
    fn a_write_says_what_the_socket_did() {
        for (result, sent) in [
            (Ok(3), Sent::Bytes(3)),
            (Err(ErrorKind::WouldBlock), Sent::Nothing),
        ] {
            let wrote = write(Scripted::of([result]), b"abcdef");
            assert_eq!(wrote.ok(), Some(sent));
        }
    }

    #[test]
    fn an_interrupted_call_is_made_again() {
        let interrupted = || Scripted::of([Err(ErrorKind::Interrupted), Ok(2)]);
        assert_eq!(read(interrupted(), &mut [0; 8]).ok(), Some(Got::Bytes(2)));
        assert_eq!(write(interrupted(), b"ab").ok(), Some(Sent::Bytes(2)));
    }

    #[test]
    fn any_other_failure_is_the_callers() {
        let reset = || Scripted::of([Err(ErrorKind::ConnectionReset)]);
        assert_matches!(
            "the read from a socket that was reset",
            read(reset(), &mut [0; 8]),
            Err(err) if err.kind() == ErrorKind::ConnectionReset
        );
        assert_matches!(
            "the write to a socket that was reset",
            write(reset(), b"ab"),
            Err(err) if err.kind() == ErrorKind::ConnectionReset
        );
    }

    #[test]
    fn a_write_that_takes_nothing_fails() {
        assert_matches!(
            "the write to a socket that took no byte",
            write(Scripted::of([Ok(0)]), b"ab"),
            Err(err) if err.kind() == ErrorKind::WriteZero
        );
    }
}
