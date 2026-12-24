# 22. One crate may hold unsafe code

## Status

Accepted

## Context

ADR 0011 split the crates by safety and named two that may hold `unsafe`
code: `wmonad-backend` for FFI, and `wmonad-spawn` for spawning children
with extra file descriptors through `pre_exec`. ADR 0019 then handed the
WM its socket on stdin through std's safe `Stdio` API, and the
compositor spawns the WM with `wmonad_comp::wm::Wm::spawn`, which holds
no `unsafe`. `wmonad-spawn` was left empty, yet still allowed `unsafe`.

Not contentious: the owner ruled in session to retire it ("retire
wmonad-spawn - thought we already said that"), and the follow-up item on
issue #21 named the retirement.

## Decision

`wmonad-backend` is the only crate that may hold `unsafe` code. Every
other crate root starts with `#![forbid(unsafe_code)]`, and the policy
crate `wmonad-comp` never depends on `wmonad-backend`. Only the
`wmonad-compositor` binary links it. Child processes start through std's
safe `Command` API.

This supersedes ADR 0011, whose split by safety and its reasons stand
with one unsafe crate instead of two.

## Evidence

- `wmonad-spawn` held no code: its `src/lib.rs` was a doc comment, and
  the binary used it only as `use wmonad_spawn as _;`.
- The WM's spawn needs no `unsafe`: `Wm::spawn` passes the socket with
  `Stdio::from(OwnedFd)`, and `wmonad-comp` keeps `#![forbid(unsafe_code)]`
  (`crates/wmonad-comp/src/wm.rs`, #230).
- `forbid` is the lint level that no module can relax: "unlike the 'deny'
  level, the 'forbid' level can not be overridden".
  <https://doc.rust-lang.org/rustc/lints/levels.html>, read 2026-12-20.

## Alternatives

**Keep `wmonad-spawn` empty for a later need.** A later spawn might need
`pre_exec`, for example to restore a raised file-descriptor limit in each
child. It loses because an empty crate that allows `unsafe` is a hole
nobody reviews, and adding a crate back takes one ADR when the need is
real.

## Consequences

- A review of `unsafe` reads one crate.
- `xtask check unsafe-placement` allows `unsafe` only in
  `wmonad-backend`.
- A spawn that needs code between `fork` and `exec` brings a new ADR and
  an unsafe crate of its own, or a safe third-party wrapper.
- The crate's removal, ADR 0011's status ("Superseded by 0022") and the
  rule files each follow in a pull request of their own.

## Amendments

- 2026-12-22: named the check `xtask unsafe-placement`, its real name
  (#340).
- 2026-12-24: the check is `xtask check unsafe-placement`, a mode of
  the check registry since ADR 0037 (#511).
