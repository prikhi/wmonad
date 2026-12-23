# 12. Versions, and one protocol version

## Status

Accepted

## Context

wmonad has three kinds of version: the Haskell package, the Rust crates
and the protocol between the compositor and the WM. Haskell packages on
Hackage follow the Package Versioning Policy (PVP). Until the first
Hackage upload, the only user runs a matched compositor and WM from one
build.

Not contentious: the owner ruled in session, on issue #148: "that seems fine",
and on versions: "0.0 is pre-hackage, annotated git tags in repo only, 0.1 and
strict version adherence is for hackage upload".

## Decision

**Package versions.** Until the first Hackage upload the major version is
`0.0`, which marks a build as not ready for others. Each milestone close
is an annotated git tag in the repository and nothing else is published:
`0.0.0.1` for M0 to `0.0.0.6` for the MVP. Rust crates use the semver
equivalent, `0.0.N`. The first Hackage upload is `0.1.0.0`, and the PVP
applies strictly from then on.

**Protocol version.** The protocol has one version, `major.minor`, of
its own. Messages are grouped into families by subject, and a family has
no version of its own. Every field and message records the minor it
arrived in. The version follows every schema change, before the first
release too: an addition takes the next minor, a break the next major,
and a release snapshots the version it ships. Nobody writes the version
down: the major is the `N` that ends every family's package
(`wmonad.<family>.vN`), and the minor is the highest `since` of any
element. `just gen` writes `protocol/versions.lock`, which holds each
version with a fingerprint of its schema, and nobody edits it. A schema
that changes while its version does not fails, and two branches that
take the same next version conflict in the lock. Readers skip keys they
do not know. On a major mismatch the
compositor refuses the WM, and the fallback chain takes the newest good
generation it would not refuse, else the stock WM (ADR 0034). Adapters
for an older WM wait for the first public release
(`docs/architecture.md`, section 4.2).

## Evidence

- The PVP: "A.B is known as the major version number, and C the minor
  version number", and a breaking change must bump the major.
  <https://pvp.haskell.org/>, read 2026-12-20. Pre-release milestones
  would break the API often, so a strict PVP before the first upload
  would only count breaks no outside user sees.
- The protocol comparison for #148 found that one version and per-family
  versions meet the same cases. A WM speaks exactly the versions of its
  own library release, so per-family negotiation never meets a
  combination that one version cannot name. Per-family versions add a
  version tag on every frame, six numbers to bump and a test matrix per
  family.
  <https://github.com/prikhi/wmonad/issues/148#issuecomment-7884780099>,
  read 2026-12-20.
- Tripwire: the first package update in daily use that leaves a
  mismatched compositor and WM reopens the deferred adapters.

## Alternatives

**Per-family protocol versions with generated adapters.** A change to the
log messages would never bump the version of the windows messages. It
loses because that is a label, not a difference on the wire, and it costs
more on every frame and in every test.

**Strict PVP from the first tag.** It is honest from day one. It loses
because nothing is published before the first Hackage upload, so the
numbers would mean nothing to anyone.

## Consequences

- A milestone close is a tag, with no release on Hackage or crates.io.
- The protocol version never follows the package version.
- The first Hackage upload starts strict PVP, and from then on a change
  to the stable API needs a deprecation first.

## Amendments

- 2026-12-22: a major mismatch now refuses the WM and walks the fallback
  chain, as ADR 0034 decides, which the owner accepted in session (#369).
- 2026-12-23: the version follows every schema change and is derived from
  the schema, and a versions lock checks it, as the owner ruled in session
  (#373).
