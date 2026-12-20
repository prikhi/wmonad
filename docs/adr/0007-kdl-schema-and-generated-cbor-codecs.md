# 7. A KDL schema with generated CBOR codecs

## Status

Proposed

## Context

The compositor (Rust) and the WM (Haskell) exchange messages every manage
cycle (ADR 0002). Both sides must agree on every byte. The WM must decode
fast enough that its pauses fit inside the cycle's deadline. The format
must let a newer peer add fields that an older one skips.

## Decision

Messages are CBOR maps with integer keys. One schema file,
`protocol/wmonad.kdl`, is the single source of truth. A generator in
`crates/xtask` writes the Rust types, the Haskell codecs and the shared
test vectors from it. Generic derive encodings are not used, because the
two sides would disagree on the wire (`docs/architecture.md`, section
4.3).

## Evidence

- Spike #144 measured both formats on a synthetic manage batch, on an
  i9-13900K, 2026-12-20.
  <https://github.com/prikhi/wmonad/issues/144#issuecomment-7884827761>
  - Haskell, 1000 windows plus a 64 KiB blob: CBOR decoded in 419 µs with
    3,833 KiB allocated, JSON in 2,059 µs with 12,386 KiB.
  - Haskell encode: CBOR was about 6 times faster than JSON.
  - Rust: CBOR decoded about 2 times faster, with the same allocations.
  - JSON frames were about 1.6 times larger.
  - In both formats an older reader decoded a newer writer's message.
- CBOR is an IETF standard, RFC 8949, designed for "extremely small code
  size, fairly small message size, and extensibility without the need for
  version negotiation". <https://www.rfc-editor.org/rfc/rfc8949.txt>,
  read 2026-12-20.
- KDL is "a small, pleasant document language" meant both for data and
  for configuration. <https://kdl.dev/>, read 2026-12-20. Only the
  generator reads the schema, so its format matters little.
- Thin: the generator's size is not measured. The ADR stays Proposed until
  #15 builds the generator and reports its size.

## Alternatives

**JSON lines, with hand-written codecs.** Traces are readable without a
tool, and both languages have mature JSON libraries. It loses because the
Haskell side, where allocation drives the garbage collector and so the
WM's pauses, decodes 5 times slower and allocates 3 times more. A dump
command that prints a CBOR frame as JSON gives readable traces without
that cost on every cycle.

**No schema, codecs written by hand on each side.** Less tooling. It loses
because two hand-written codecs drift apart, and the shared test vectors
would have no single source.

## Consequences

- The generator is wmonad's own code to maintain.
- Each side's codec is generated and committed, so a Hackage build never
  needs Rust.
- Traces need a dump tool to be read.
