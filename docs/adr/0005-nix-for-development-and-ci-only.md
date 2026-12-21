# 5. Nix for development and CI only, native packages for users

## Status

Accepted

## Context

wmonad needs a Rust toolchain, GHC, the Haskell packages, formatters,
linters and the git hooks, all at versions that agree. Contributors and CI
must get the same tools. Users, though, install a window manager from
their distribution, and most do not run Nix.

Not contentious: `docs/architecture.md` sections 1 and 3 and issue #12 settle
it. Nothing contests it.

## Decision

A Nix flake pins every tool for development and CI. `nix develop` gives
the dev shell, and CI runs `nix flake check`. Users get native packages:
the AUR first, then deb and rpm (`docs/architecture.md`, section 1).
Nothing a user runs needs Nix.

## Evidence

- `flake.lock` pins nixpkgs, and `rust-toolchain.toml` names one exact
  Rust release. The dev shell and CI build from the same lock, so a
  check that passes locally passes in CI with the same tool versions.
- `nix flake check` builds and tests the Cargo workspace and the Haskell
  package in one run, with `--locked` for Cargo and `-Werror` for GHC
  (pull request #171, run 2026-12-20).
- Thin: release binaries may be built in a different way than CI builds
  them. Tripwire: the first bug in a released binary that the CI build
  does not show reopens this decision.

## Alternatives

**No Nix: rustup, stack and plain GitHub Actions.** Contributors without
Nix need nothing new, and the release toolchain would match the dev one.
It loses because the formatters, linters, hook runner and both compilers
would each need their own install and version pin. The checks would then
drift between machines and CI.

**Nix for users too.** One build for everyone. It loses because most users
of a window manager install from their distribution, and a Nix-only
install would shut them out.

## Consequences

- One command gives a working dev shell with every tool the checks need.
- Packages for users are separate work (M4a and later), and their build
  must be checked against the CI build.
- Contributors need Nix to run the full checks.
