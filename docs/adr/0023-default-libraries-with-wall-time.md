# 23. Default libraries, with wall time

## Status

Superseded by 0024

## Context

ADR 0020 lists the default library for each common need, and says that a
new need adds a row through an ADR that supersedes it. The compositor's log
hub (#31) meets a new need: wall time. Records carry only monotonic time,
and each sink adds the wall time. Stderr shows the local time of day,
which needs the system's time zone. The session file shows UTC in
RFC 3339. Rust's standard library has no time zones. A time library is not
a logging library: `tracing` stays the logging library, and the time
library only turns a timestamp into text. So it takes the default path
below, not an ADR of its own.

Not contentious: the owner ruled in session that "jiffy is fine" for the
log sinks' wall time, and nothing else in the design contests it. The rest
of ADR 0020 carries over unchanged.

## Decision

Libraries come in two kinds, and each kind is chosen differently.

**Core, hot-path and architecture-shaping libraries** are chosen only by
an ADR that argues the choice with evidence: measurements, sources and
the simplest alternative at its strongest. The owner's preference is not
evidence for them. These are the libraries that shape every module or
sit on the manage cycle's path:

- the compositor base: Smithay (ADR 0003, ADR 0017)
- the protocol codecs (ADR 0007)
- effects in the WM (#219)
- shared state and concurrency in the WM, now `stm` (#224)
- logging, now `tracing` and `WMonad.Log` (#224)

**Every other library** takes the default below. A pull request that picks
another says why in its body. A Rust default is the closest match to the
Haskell one. Without a close match, it is the library that best keeps
invalid states out of the types and gives each operation its own error
type.

| Need | Haskell | Rust |
| --- | --- | --- |
| Command line | cmdargs | clap, with derive |
| Error helpers | an error type per operation, with `errors` | an error enum per operation, derived with thiserror |
| JSON for the control socket | aeson | serde_json |
| Child processes in tools | typed-process, `process` for a supervisor | std |
| Unix sockets and system calls | network, unix | std, rustix |
| Wall time and time zones | no need yet | jiff, with default features off and `std`, `tz-system`, `tzdb-zoneinfo` on |
| Tests | tasty, tasty-hunit, tasty-hedgehog | nextest, proptest, insta |
| Temporary files in tests | temporary | tempfile |
| Benchmarks | tasty-bench | criterion or divan |

## Evidence

- ADR 0020's Evidence holds for every row it had.
- jiff finds the zone the way the system does: "On Unix systems, this
  inspects `/etc/localtime`", and "the `TZ` environment variable overrides
  any other heuristic". When no zone is found, `TimeZone::try_system`
  "returns an error", so the caller can fall back to UTC and say so.
  <https://docs.rs/jiff/latest/jiff/tz/struct.TimeZone.html>, read
  2026-12-21.
- With default features off and `std`, `tz-system` and `tzdb-zoneinfo` on,
  jiff reads the system's zone files and brings no bundled database and no
  proc macro: `Cargo.toml` of jiff 1.1.1, `[features]`, read 2026-12-21.
- Health: jiff 1.1.1 was released 2026-12-09 by its one owner, under
  Unlicense OR MIT. Its repository's last commit is 2026-12-20, and
  `cargo deny check advisories` reports nothing.
  <https://crates.io/crates/jiff>, read 2026-12-21.
- jiff contains `unsafe`: `grep -rln 'unsafe ' src` over jiff 1.1.1 lists
  `tz/timezone.rs` and `fmt/buffer.rs`, among others.

## Alternatives

**UTC everywhere, with no dependency.** It is the least machinery: std
gives the seconds since the epoch, and a short function prints UTC. It
loses because a person reads stderr against their own clock, which shows
local time, and the owner's ruling took jiff for that local time.

**chrono.** It is a widely used Rust date library with a `Local` zone.
It loses to the owner's ruling. Its `Local` page also does not say how it
finds the zone or what it does when none is found, and jiff's page states
both (<https://docs.rs/chrono/latest/chrono/offset/struct.Local.html>,
read 2026-12-21).

**The `time` crate.** Its `UtcOffset::current_local_offset` sits behind
the `local-offset` feature, and "if the offset cannot be determined, an
error is returned"
(<https://docs.rs/time/latest/time/struct.UtcOffset.html>, read
2026-12-21). It would serve too. It loses to the owner's ruling.

## Consequences

- The log sinks use jiff for the local time on stderr and for UTC in the
  session file. The stderr sink reads the zone once, at startup, so a
  zone change during a session shows after a restart. A machine with no
  zone falls back to UTC with a warning.
- jiff gets its row in the `unsafe` table of `docs/agents/rust.md` in the
  pull request that adds it. That pull request also says in
  `docs/architecture.md` that the sinks add wall time.
- ADR 0020's status becomes "Superseded by 0023" in a pull request of its
  own.
- A new need still adds a row through an ADR that supersedes this one.
