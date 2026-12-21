# 7. A `.proto` schema with generated CBOR codecs

## Status

Accepted

## Context

The compositor (Rust) and the WM (Haskell) exchange messages every manage
cycle (ADR 0002). Both sides must agree on every byte, the WM must decode
inside the cycle's deadline, and a newer peer must be able to add fields
that an older one skips.

An earlier draft chose a KDL schema file for no reason tied to the
problem. The owner asked for a standard schema format, then accepted this
decision in session: "i accept the ADR of CBOR generated via protobuf
spec files".

## Decision

Messages are CBOR maps with integer keys. The schema under `protocol/`,
written in the Protocol Buffers IDL (proto3), is the single source of
truth: one file per message family, in the package `wmonad.<family>.v1`,
and one file for wmonad's options. Only the IDL is used: the wire is
CBOR, and each field's number is its CBOR key. Each schema file says so
in its header.

A generator in `crates/xtask` reads the schema with protox and writes the
Rust types, the Haskell codecs and the shared test vectors. It accepts
messages, scalars, `string`, `bytes`, `optional`, `repeated`, `map`,
`oneof`, enums, nested messages, `reserved` and wmonad's own options. It
refuses anything else, naming the construct and its line.

- A field without `optional` must be present. A `oneof` is a map holding
  exactly one of its keys. An enum is an unsigned integer. A reader
  decodes an unknown `oneof` variant or enum value to an explicit unknown
  case, so a minor version may add one.
- The option `[(wmonad.since) = N]` on a field, and the statement
  `option (wmonad.since) = N;` in a message, record the minor version it
  arrived in (ADR 0012). The generator refuses a field newer than its message
  that is not `optional`.
- `buf lint` and `buf breaking` with its `PACKAGE` rules check the schema,
  against `master` until the first release and against the last release
  after it. `buf breaking` needs git history, so it runs as a step in CI
  and in the pre-push hook, like the changelog check.

## Evidence

- CBOR against JSON lines, Haskell, 1000 windows plus a 64 KiB blob: CBOR
  decoded in 419 µs with 3,833 KiB allocated, JSON in 2,059 µs with
  12,386 KiB. In both formats an older reader decoded a newer writer's
  message.
  <https://github.com/prikhi/wmonad/issues/144#issuecomment-7884827761>,
  run 2026-12-20.
- protox 0.10.0 compiled a sample schema in pure Rust, with no `protoc`,
  into descriptors with names, numbers, types, `optional`, `oneof` and
  reserved ranges, and refused a reused number. `buf breaking` refused a
  field deleted without reserving its number.
  <https://github.com/prikhi/wmonad/issues/144#issuecomment-7904645446>,
  run 2026-12-21.
- `buf breaking`'s `WIRE` rules accepted `int32` to `int64` and `string`
  to `bytes`, which keep protobuf's encoding but change CBOR's. `PACKAGE`
  refused both. protox's descriptor pool returned the `wmonad.since`
  option's value. protox has one owner and is MIT OR Apache-2.0. buf
  is Apache-2.0, 1.76.0 of 2026-12-03.
  <https://github.com/prikhi/wmonad/issues/144#issuecomment-7904712738>,
  run 2026-12-21.
- CDDL, RFC 8610, is the schema language for CBOR, but "In no case is it
  intended that a CDDL tool would be 'writing code' for an
  implementation" (section 4.2).
  <https://www.rfc-editor.org/rfc/rfc8610.txt>, read 2026-12-21.
- Thin: the generator's size is not measured. Tripwire: past 2,000 lines,
  weigh hand-written codecs checked against the shared vectors.

## Alternatives

**No schema: hand-written codecs on each side, checked by shared test
vectors.** No generator to maintain, and each side's codec stays
idiomatic. It loses because every field is then written twice, and the
vectors catch drift only in the messages someone wrote vectors for.

**Rust types as the schema, with the Haskell codecs generated from
them.** No IDL to learn, and the compiler checks the schema. It loses
because the contract between two languages would live in one of them,
and nothing like `buf breaking` checks Rust types for wire compatibility.

**JSON lines.** Traces read without a tool, and both languages have
mature JSON libraries. It loses because the Haskell side, whose
allocation drives the WM's pauses, decodes 5 times slower and allocates
3 times more. A dump command can print CBOR frames as JSON.

**CDDL as the schema.** It is CBOR's own standard. It loses because its
integer-keyed maps carry no field names, so the one generator
(cddl-codegen) names fields through its own comment syntax. A CDDL file
can still be generated from the schema to validate frames.

**Protocol Buffers on the wire.** One format end to end. It loses
because cborg decodes fast in Haskell without a `protoc` plugin, and CBOR
frames dump without a schema.

## Consequences

- The `.proto` files look like Protocol Buffers but are not on the wire,
  so their headers and the protocol docs say so.
- `buf` joins the dev shell and the checks, and replaces a hand-written
  schema lock.
- Field numbers, and so CBOR keys, start at 1, and 19000 to 19999 stay
  unused, as protobuf reserves them. The hello's frozen keys become 1 to
  15.
- `docs/architecture.md` sections 3 and 4.3 and `docs/agents/protocol.md`
  change to name `protocol/wmonad.proto`, each in its own pull request.
