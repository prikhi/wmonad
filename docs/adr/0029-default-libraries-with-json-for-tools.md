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

| Need | Haskell | Rust |
| --- | --- | --- |
| Command line | cmdargs | clap, with derive |
| Error helpers | an error type per operation, with `errors` | an error enum per operation, derived with thiserror |
| JSON for the control socket | aeson | serde_json |
| Child processes in tools | typed-process, `process` for a supervisor | std |
| Unix sockets and system calls | network, unix | std, rustix |
| Regular expressions in tools | no need yet | regex |
| TOML in tools | no need yet | toml |
| JSON in tools | no need yet | serde_json, reading into types derived with serde |
| Wall time and time zones | no need yet | jiff, with default features off and `std`, `tz-system`, `tzdb-zoneinfo` on |
| Tests | tasty, tasty-hunit, tasty-hedgehog | nextest, proptest, insta |
| Temporary files in tests | temporary | tempfile |
| Benchmarks | tasty-bench | tango-bench (ADR 0039) |

## Evidence

- ADR 0024's Evidence holds for every row it had.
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
- `docs/agents/rust.md` and `docs/agents/haskell.md` point at ADR 0024
  for the defaults. They move to this ADR in a rule-file pull request of
  their own.
- ADR 0024's status becomes "Superseded by 0029" in a pull request of its
  own.
- A new need still adds a row through an ADR that supersedes this one.

## Amendments

- 2026-12-24: the check is `xtask check unsafe-crates`, a mode of the
  check registry since ADR 0037 (#511).
- 2026-12-24: the Rust benchmarks use tango-bench, whose comparison ADR
  0039 chose, not criterion or divan (#530).
