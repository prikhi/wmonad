# 24. Default libraries, with regular expressions and TOML for tools

## Status

Superseded by 0029

## Context

ADR 0023 lists the default library for each common need, and says that a
new need adds a row through an ADR that supersedes it. Porting the
repository checks into `xtask` (#220) meets two new needs. Nine of the
Python checks match text with regular expressions, and three read TOML:
`Cargo.toml` manifests and `checks/test-budgets.toml`. `xtask` is a tool:
it is unpublished and never ships.

Not contentious: the owner approved the port in #220, both libraries are
the Rust ecosystem's usual choice for their need, and the simplest
alternative is argued below. The rest of ADR 0023 carries over unchanged.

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
| Wall time and time zones | no need yet | jiff, with default features off and `std`, `tz-system`, `tzdb-zoneinfo` on |
| Tests | tasty, tasty-hunit, tasty-hedgehog | nextest, proptest, insta |
| Temporary files in tests | temporary | tempfile |
| Benchmarks | tasty-bench | criterion or divan |

## Evidence

- ADR 0023's Evidence holds for every row it had.
- The checks' patterns, read from `checks/` on 2026-12-21: 38 regular
  expressions across 9 scripts, not counting `mutate-checks`, which
  cargo-mutants replaces. Three use what `regex` lacks: `prose`
  splits sentences with a look-behind, `(?<=[.?!:])\s+(?=\S)`,
  `internal-fences` repeats a module name with a backreference, `\1`, and
  `core-reexports` ends its cabal stanza with a look-ahead, `(?=^\S)`.
- regex: "The regex syntax supported by this crate ... lacks several
  features that are not known how to implement efficiently. This
  includes, but is not limited to, look-around and backreferences", and
  "all regex searches in this crate have worst case `O(m * n)` time
  complexity". <https://docs.rs/regex/latest/regex/>, read 2026-12-21.
- fancy-regex supports "backreferences and lookaround". With them, "an
  engine with backtracking needs to be used". Then "the regex can be slow
  and take exponential time to run because of what is called
  'catastrophic backtracking'".
  <https://docs.rs/fancy-regex/latest/fancy_regex/>, read 2026-12-21.
- regex-lite: "`\d` is `[0-9]`, `\s` is `[\t\n\v\f\r ]` and `\w` is
  `[0-9A-Za-z_]`", and `\b` is "an ASCII word boundary".
  <https://docs.rs/regex-lite/latest/regex_lite/>, read 2026-12-21.
- A spike on 2026-12-21 (a scratch crate with regex 1.12.3 and
  regex-lite 0.1.9, run with `cargo run`, beside `python3 -c`): `\bcafé\b`
  finds "café" in "café ok" with Python's `re` and with `regex`, and not
  with regex-lite. `^\w+$` matches "é" with Python and `regex`, and not
  with regex-lite.
- toml parses a document into a `Table` with no serde derive: `"foo =
  'bar'".parse::<Table>()`. <https://docs.rs/toml/latest/toml/>, read
  2026-12-21.
- Health, from crates.io on 2026-12-21: regex 1.13.2, released
  2026-11-18 by the Rust project, MIT OR Apache-2.0. toml 1.2.3, released
  2026-11-25 by the toml-rs maintainers, MIT OR Apache-2.0. Last commits
  2026-11-18 and 2026-12-17. `cargo deny` leaves `xtask` out as
  unpublished.

## Alternatives

**No library: match by hand.** It is the least machinery, and Rust's
`str` methods cover a fixed word or prefix. It loses because 38 patterns
with word boundaries, alternations and repeats would each become a
hand-written matcher. The port must still refuse exactly what each script
refused. Each hand matcher would need its own tests to show it matches
the pattern it replaces.

**fancy-regex.** It would port the look-behind and the backreference as
they are. It loses because all three are easy to write without, and it brings
back the backtracking that can run in exponential time on a check's
input. With `regex`, `prose` splits after the punctuation itself,
`internal-fences` captures both names and compares them, and
`core-reexports` ends the stanza at the first unindented line in code.

**regex-lite.** It is smaller, and already in the lock through divan. It
loses because its `\w` and `\b` are ASCII only, where the scripts' are
Unicode. A word boundary next to a non-ASCII letter would then refuse
something the script did not.

**`cargo metadata` instead of a TOML parser.** It gives every manifest's
dependencies as JSON. It loses because the checks' test fixtures are
small trees with registry dependencies, which `cargo metadata` cannot
resolve offline, and `checks/test-budgets.toml` is not a manifest.

## Consequences

- The ported checks use `regex` and `toml`. `prose`, `internal-fences`
  and `core-reexports` match their look-around and backreference in code.
- ADR 0023's status becomes "Superseded by 0024" in a pull request of its
  own.
- A new need still adds a row through an ADR that supersedes this one.
