# 14. Toolchains

## Status

Accepted

## Context

wmonad builds with GHC and with Rust. Rust releases a new stable every six
weeks. Users who build a config bring their own GHC, often from Stack.
CI must stay reproducible, yet it must notice when newer toolchains
break the build.

Not contentious: the owner ruled in session: "newest rust stable is good, but we
need some mechanism for allowing it to be regularly bumped", and later moved
that bump job to M5 (#205).

## Decision

- GHC comes from the Nix flake's pinned nixpkgs. CI's blocking lane
  builds only with it.
- Rust is the newest stable, named as one exact release in
  `rust-toolchain.toml`. A weekly CI job opens a pull request when a
  newer stable exists, and it merges when CI passes.
- Report-only lanes build the Haskell package against the latest Stack
  LTS and Stack Nightly. When those lanes start to block is decided at the
  MVP close.

The design is in `docs/architecture.md`, section 3, "Toolchains". The
lanes are #14.

## Evidence

- Rust ships a stable release every six weeks: "Six weeks after the
  first beta was created, it's time for a stable release!"
  <https://doc.rust-lang.org/book/appendix-07-nightly-rust.html>, read
  2026-12-20. A weekly check finds each one within a week.
- Stackage publishes LTS and Nightly package sets, "a distribution of
  compatible Haskell packages from Hackage that build together".
  <https://www.stackage.org/>, read 2026-12-20. These are the GHCs that
  config authors are most likely to use.
- Thin: no lane has run yet. Tripwire: a bug in a released binary that
  the CI build does not show, since packages may build with another GHC
  than CI does.

## Alternatives

**Pin everything and bump by hand.** It is the least machinery. It loses
because a hand bump is forgotten, and the gap to the newest toolchain
grows until the bump becomes a project of its own.

**Build only with the latest Stack LTS.** It matches what users build
with. It loses because it brings a second package source into CI's
blocking lane, so a passing local check could fail in CI.

## Consequences

- The Rust toolchain never changes inside a feature pull request.
- A break with a newer GHC shows up in a report before users meet it.
- The bump job needs a token that can start CI, which is the owner's
  choice to make.
