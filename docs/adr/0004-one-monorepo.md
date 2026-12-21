# 4. One repository for both halves

## Status

Accepted

## Context

wmonad has a Rust compositor and a Haskell window manager. They share one
artifact, the protocol schema, and each side's codecs are generated from
it (ADR 0007). A change to the protocol changes the schema, both sides
and the docs.

Not contentious: `docs/architecture.md` section 3 and issue #12 settle it.
Nothing contests it.

## Decision

One public repository holds the Rust crates, the Haskell package, the
protocol schema, the docs and the packaging (`docs/architecture.md`,
section 3). Rust and Haskell never link each other.

## Evidence

- A protocol change touches the schema, the generated Rust, the
  generated Haskell and the shared test vectors. In one repository that is
  one commit, checked by one CI run that builds both sides.
- Pinnacle, a Smithay compositor configured from separate client
  libraries, keeps its compositor and its client APIs in one repository
  (the `api/` folder next to `src/`).
  <https://github.com/pinnacle-comp/pinnacle>, read 2026-12-20.
- `nix flake check` already builds and tests both halves in one run (the
  workspace and the package added for #11).

## Alternatives

**Two repositories, one per language.** Each side gets its own history
and tools. It loses because every protocol change would need two pull
requests merged in step, and nothing would test the pair together before
both land.

**Split the schema into a third repository.** It makes the shared part
explicit. It loses for the same reason, with three pull requests instead
of two.

## Consequences

- One CI run tests the compositor and the WM together.
- The repository needs both toolchains, which the Nix dev shell provides
  (ADR 0005).
- Hackage and crates.io releases come from subfolders, so the generated
  Haskell code is committed, and a Hackage build never needs Rust.
