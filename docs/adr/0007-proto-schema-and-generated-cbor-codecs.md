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
Rust types, the Haskell codecs and the shared test vectors. For the tests
it also writes a generator and a round trip of every message and enum, in
each language. It accepts
messages, scalars, `string`, `bytes`, `optional`, `repeated`, `map`,
`oneof`, enums, nested messages, `reserved` and wmonad's own options. It
refuses anything else, naming the construct and its line.

- A field without `optional` must be present, except that an empty
  `repeated` or `map` field may be left out. proto3 cannot mark those
  `optional`, and a list added in a minor version must be absent to an
  older reader.
- A `oneof` stands alone in its message, and the message is a map holding
  exactly one of its keys. An enum is an unsigned integer.
- A reader skips a key it does not know, but refuses a `oneof` variant or
  an enum value the schema does not name, as a decode error. The hello
  agrees on one version, and a peer never sends what that version lacks:
  the generated encoders take no version, so the code that builds a
  message checks the agreed one first. The hello itself holds no enum and
  no `oneof`, so any build still reads any peer's hello.
- Options record the minor version an element arrived in (ADR 0012):
  `[(wmonad.since) = N]` on a field, `option (wmonad.message_since) = N;`
  in a message, `option (wmonad.enum_since) = N;` in an enum and
  `[(wmonad.value_since) = N]` on an enum value. protobuf gives each option
  its own name, so each kind of element has one. The generator refuses a
  field newer than its message that is not `optional`.
- Every message, field, enum and enum value has a comment above it, which
  becomes the generated code's documentation.
- The Rust codecs are written on cbor4ii and the Haskell codecs on cborg.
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
- cbor4ii against minicbor, a ManageStart of 1000 windows and a 64 KiB
  blob, 100 runs each: decode 74 µs against 83 µs, encode 23 µs against
  57 µs, the same bytes. minicbor is BlueOak-1.0.0 only, which the FSF's
  license list does not name as GPL-compatible. cbor4ii is MIT.
  <https://github.com/prikhi/wmonad/issues/15#issuecomment-7944256231>,
  run 2026-12-22.
- The generator, without its tests, is 2,448 lines in
  `crates/xtask/src/codegen/` at eb4f3ca. The fixture schema's 11 types
  generate 1,055 formatted lines on the two sides, about 96 a type, and
  hand-written codecs would cost about as much, with every field written
  twice. So the generator breaks even near 25 types, and M0 and M1 bring
  more: `docs/architecture.md` names 14 protocol types for them, beside
  the event and command unions with a type for each variant. Counted with
  `wc -l` on 2026-12-22. It writes every construct this record allows,
  and the roadmap asks for none it lacks. Tripwire: a schema that needs a
  construct this record does not list reopens the choice between growing
  the generator and writing that part by hand.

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
  unused, as protobuf reserves them. Every key of the hello is frozen,
  and a new one takes a number up to 23 (ADR 0034).
- `docs/architecture.md` sections 3 and 4.3 and `docs/agents/protocol.md`
  name the files under `protocol/`.

## Amendments

- 2026-12-22: an unknown variant or enum value is a decode error, not an
  unknown case. Also: one option name per kind of element, a oneof alone
  in its message, a comment on every element, and empty lists may be left
  out. The codec libraries are named (#15).
- 2026-12-22: measured the generator against the codecs it replaces, and
  replaced the 2,000-line tripwire with one on a construct the generator
  lacks (#366).
- 2026-12-22: every hello key is frozen, not keys 1 to 15, as ADR 0034
  decides, which the owner accepted in session (#369).
- 2026-12-23: the generator also writes the tests' generators and round
  trips of every message, as the owner ruled in session (#15).
- 2026-12-23: the vectors' form, as the owner ruled in session ("sure,
  sgtm", #19). `just gen` writes a missing vector once, from one fixed
  sample of its message, and never rewrites one. Each message that
  travels in a frame has
  `protocol/vectors/<major>.<minor>/<family>/<Message>.cbor`, the bytes a
  reader is given, and `<Message>.expected.cbor`, the canonical bytes of
  the value it must decode them to. They differ only by unknown keys.
  Every message carries keys no schema can name, from 2^29, past
  protobuf's field numbers. Their values are of every CBOR type and every
  indefinite length, some nested, in each of the message's maps but a
  oneof's (ADR 0034's conformance).
  Both languages decode both files, compare the values, and re-encode the
  expected bytes exactly. `protocol/vectors/invalid/` holds frames for a
  frame reader: one cut short, one of an unknown type and one over the
  cap. A vector is frozen once it is on `master`, under its version. Only
  the current major's vectors are decoded: a new major is a new wire, and
  an older major's vectors stay as files.
