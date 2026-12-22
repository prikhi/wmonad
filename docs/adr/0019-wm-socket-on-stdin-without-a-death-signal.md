# 19. The WM gets its socket on stdin, without a death signal

## Status

Accepted

## Context

ADR 0002 has the compositor put the WM's end of the socket pair on fd 3,
and section 2.2 of the architecture has it set `PR_SET_PDEATHSIG` on the
WM. Both need our code between `fork` and `exec`, in `pre_exec`, which is
`unsafe` (ADR 0022 allows it only in `wmonad-backend`). Its bugs show
only on some runs. Std also keeps its own exec-error socket open there,
and moving the WM's socket onto fd 3 can close it. The owner chose the
stdin handoff in session, on issue #21.

Not contentious: the owner chose the stdin handoff in session, on issue #21:
"socket-as-stdin".

## Decision

The compositor hands the WM its end of the pair as stdin, with std's safe
`Stdio::from(OwnedFd)`. No code of ours runs between `fork` and `exec`.
The compositor's own end stays close-on-exec, so no other child can hold
it open.

At the start of `main`, before the config's own IO, the WM's runtime copies
the socket from fd 0 to a fresh close-on-exec fd, which it keeps for the
session. It then puts `/dev/null` on fd 0. The WM never uses a fixed fd
number, and nothing it starts inherits the socket.

There is no death signal. The WM's reader thread exits the process when
the socket reports end of file, which happens whenever the compositor exits.

## Evidence

- Std's notes on `pre_exec` say "normal operations like `malloc`, accessing
  environment variables through `std::env` or acquiring a mutex are not
  guaranteed to work" there.
  <https://doc.rust-lang.org/std/os/unix/process/trait.CommandExt.html#tymethod.pre_exec>,
  read 2026-12-20.
- Std's spawn opens a `SOCK_SEQPACKET` pair before `fork`, and the child
  writes `NOEX` and an errno to it when `exec` fails.
  <https://github.com/rust-lang/rust/blob/1.100.1/library/std/src/sys/process/unix/unix.rs>,
  read 2026-12-20.
- A spike with `#![forbid(unsafe_code)]` passed a socket to `/bin/sh` as
  stdin, and the child read and wrote on it.
  <https://github.com/prikhi/wmonad/issues/21#issuecomment-7900283216>
- The same comment shows that GHC 9.12's runtime takes fd 3 for its timer
  (`timerfd_create(...) = 3`) before `main`, threaded or not. So the WM must
  not move its socket to a fixed fd 3.
- command-fds also places fds in `pre_exec`.
  <https://github.com/prikhi/wmonad/issues/21#issuecomment-7899623632>
- systemd stops a service when its main process exits (`ExitType=main`,
  the default), and its `KillMode=` "Defaults to control-group", which kills
  "all remaining processes in the control group of this unit".
  <https://www.freedesktop.org/software/systemd/man/latest/systemd.kill.html>,
  read 2026-12-20.
- Thin: no test yet shows the WM exits when the compositor dies. Tripwire:
  a WM alive after its compositor exited, in a test or a nested run. Then
  the WM sets its own death signal, as the Alternatives describe.

## Alternatives

**One audited `pre_exec` hook for fd 3 and the death signal.** This is the
design as written. The kernel would kill even a WM stuck in a blocking IO
call. It loses because the hook's bugs are silent and show only on some
runs, and it needs a guard against std's socket. Its one gain is small,
since systemd stops a session's WM with the service.

**The WM sets its own death signal at startup**, checking `getppid` for
the race. This keeps the kernel kill without Rust `unsafe`, and it works:
a spike called the variadic `prctl` through `foreign import capi`, set
`SIGTERM` and read it back:
<https://github.com/prikhi/wmonad/issues/21#issuecomment-7900314718>.
It loses for now because it needs the
`CApiFFI` extension and a C import in the runtime, only to catch a WM
blocked in IO with no timeout. Section 5.1 already runs IO with timeouts.
It is the ready fix if the tripwire in Evidence fires.

**command-fds.** It is sound and maintained, but it is still a `pre_exec`
hook.

## Consequences

- `wmonad-spawn` has nothing left to do for the WM, and ADR 0022
  retires it.
- `wmonad:runtime` uses the `unix` package for the copy and for `/dev/null`.
  A test checks the copy and the exit on end of file.
- The architecture's sections 2.1, 2.2, 3 and 13 must say "stdin handoff"
  where they now say "fd 3" or the death signal.
- In a nested run, a WM blocked in IO with no timeout outlives a crashed
  compositor until someone kills it.

## Amendments

- 2026-12-22: cited ADR 0022, which superseded ADR 0011, for where
  `unsafe` may live and for the retirement of `wmonad-spawn` (#340).
