# 20. Default libraries for each common need

## Status

Superseded by 0023

## Context

wmonad's rules say to prefer a package the project already uses, but
nothing said which package to pick for a need the project has not met yet.
So the `wmonad msg` client took optparse-applicative out of habit, while
the owner's own projects use cmdargs. A library chosen that way quietly
diverges from the owner's stack, and nobody can tell later why it was
picked. The owner asked that every library choice be justified in a
written artifact.

Not contentious: the owner ruled in session that "any library choice
should be justified somewhere as an artifact". The owner named cmdargs,
the `errors` package, effectful and tasty with hedgehog as the stack, and
said that diverging is fine with a reason. For Rust the owner ruled that "libraries
similar to a haskell lib i like would be an obvious pick, or libraries
leaning towards my design principles". The owner also ruled that "core
libraries, hotpath libraries, central architecture-influencing libraries
... should not derive from my preferences", and that they need argument
and evidence instead.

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
| Tests | tasty, tasty-hunit, tasty-hedgehog | nextest, proptest, insta |
| Temporary files in tests | temporary | tempfile |
| Benchmarks | tasty-bench | criterion or divan |

## Evidence

- The owner's recent public Haskell project lists cmdargs, aeson,
  typed-process, tasty, tasty-hedgehog, tasty-hunit, hedgehog and
  temporary. Its supervisor uses `process`, because typed-process reaps a
  child in its own thread.
  <https://github.com/prikhi/agent-session-tools/blob/master/package.yaml>,
  read 2026-12-20. `errors` is the owner's ruling. `unix` comes from ADR
  0019, and tasty-bench from `docs/agents/testing.md`.
- Each Rust default matches a Haskell one. clap's derive builds a typed
  command line from a type, as cmdargs does from a record. proptest
  shrinks values, as hedgehog does. insta keeps reviewed golden files, as
  tasty-golden does. thiserror derives the impls that
  `crates/wmonad-comp/src/error.rs` now writes by hand.
- A cold `cargo build --release` of one subcommand took 1,938 ms with clap
  and derive (20 crates), and 419 ms with lexopt (2 crates), on Rust
  1.100.1. <https://github.com/prikhi/wmonad/issues/218#issuecomment-7901151151>

## Alternatives

**No list, and each pull request picks.** It needs no document. It loses
because that is how optparse-applicative got in, by a habit nobody
explained.

**lexopt for Rust's command line.** It builds in a fifth of the time. It
loses because each `xtask` check would parse its arguments and write its
help by hand. The 1.5 s falls once per clean build.

**optparse-applicative for Haskell.** It is the most used parser on
Hackage. It loses only to consistency with the owner's other projects.

## Consequences

- `wmonad msg` moves to cmdargs (#218), and `xtask` uses clap (#220).
- New Rust error enums derive with thiserror. Old ones move over when
  their code changes anyway.
- A default still needs the health report in its pull request.
- A new need adds a row through an ADR that supersedes this one.
