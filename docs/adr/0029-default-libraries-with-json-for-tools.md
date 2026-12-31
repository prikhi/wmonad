# 29. Default libraries, with JSON for tools

## Status

Accepted

## Context

ADR 0024 lists the default library for each common need, and says that a
new need adds a row through an ADR that supersedes it. The check that a
shipped crate's direct dependencies bring no unlisted `unsafe` (#226)
meets one: `xtask check unsafe-crates` reads cargo-geiger's report,
which is JSON. The owner ruled on that check in session on 2026-12-21: use
cargo-geiger, and "parse JSON, not the exit code". `xtask` is a tool: it
is unpublished and never ships.

Not contentious: serde_json is already the Rust default for JSON (the
control socket's row), it is in the lock file through `wmonad-comp`, and
the simplest alternatives are argued below. The rest of ADR 0024 carries
over unchanged.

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

JSON in tools is read with serde_json into types derived with serde. The
live list of defaults is `docs/agents/ref/libraries.md`.

## Evidence

- Each row ADR 0024 had keeps its evidence in the ADR that added it:
  - Command line: ADR 0020
  - Error helpers: ADR 0020
  - JSON for the control socket: ADR 0020
  - Child processes in tools: ADR 0020
  - Unix sockets and system calls: ADR 0020
  - Regular expressions in tools: ADR 0024
  - TOML in tools: ADR 0024
  - Wall time and time zones: ADR 0023
  - Tests: ADR 0020
  - Temporary files in tests: ADR 0020
  - Benchmarks: ADR 0020 for tasty-bench, ADR 0039 for tango-bench
- serde_json: "Serde provides a powerful way of mapping JSON data into
  Rust data structures largely automatically", for "any structs or enums
  annotated with `#[derive(Deserialize)]`". Of the untyped `Value`: "The
  compiler is powerless to help you when you make a mistake", such as a
  misspelt key.
  <https://docs.rs/serde_json/latest/serde_json/>, read 2026-12-22.
- cargo-geiger 0.14.0, from the nixpkgs that `flake.lock` pins, writes
  its report with `--output-format Json`. Measured on 2026-12-22: the
  report for `wmonad-comp` was 132 KB. It holds every crate the crate
  builds with, its direct dependencies by name, version and source, and
  the `unsafe` counts of each.
- Health, from <https://crates.io/crates/serde> and
  <https://crates.io/crates/serde_json> on 2026-12-22: serde 1.0.230,
  released 2026-12-08, and serde_json 1.0.157, released 2026-12-07, both
  by the serde-rs maintainers, MIT OR Apache-2.0. Both are already in
  `Cargo.lock`, so the lock gains no package.
- Advisories: GitHub's advisory database lists none for either crate
  (`gh api "/advisories?ecosystem=rust&affects=serde_json"`, and the same
  for `serde`, 2026-12-22). The same query finds 19 for `openssl` and 6
  for `smallvec`. `cargo deny` leaves `xtask` out as unpublished.

## Alternatives

**serde_json's untyped `Value`.** It needs no derive. It loses because
the check reads nested fields by string key, and a misspelt key compiles
and reads as missing. The derived types fail on a report of the wrong
shape, with the parser's message.

**jq in the Nix build, plain text into xtask.** It keeps JSON out of
`xtask`. It loses because `just check-fast` runs cargo-geiger from
`xtask` too, so the dev shell would need jq and the check would be split
across a shell pipeline and Rust.

**cargo-geiger's text report.** Its default output is a table for people
to read, with symbols and colors. It loses because its layout is no
interface, and a change of version could silently change what the check
reads.

## Consequences

- `xtask check unsafe-crates` reads cargo-geiger's JSON with serde_json
  into types derived with serde.
- The report's shape is no more promised than the text table's. A
  nixpkgs bump that changes it fails the check with the parser's message,
  not a silent pass. The check runs again whenever `flake.lock` changes.
- `docs/agents/rust.md` and `docs/agents/haskell.md` point at
  `docs/agents/ref/libraries.md` for the defaults.
- ADR 0024's status is "Superseded by 0029".
- A new need adds its row to `docs/agents/ref/libraries.md` in a
  rule-file pull request. A core, hot-path or architecture-shaping library
  still needs an ADR of its own.

## Amendments

- 2026-12-24: the check is `xtask check unsafe-crates`, a mode of the
  check registry since ADR 0037 (#511).
- 2026-12-24: the Rust benchmarks use tango-bench, whose comparison ADR
  0039 chose, not criterion or divan (#530).
- 2026-12-26: the table of defaults left the ADRs on the owner's ruling
  in the M0 retro. It is now the live list in `docs/agents/ref/libraries.md`,
  where a new need adds its row in a rule-file pull request (#679).
- 2026-12-30: the Evidence names the ADR that holds each of ADR 0024's
  rows, in place of saying that ADR 0024's Evidence holds (#651).
