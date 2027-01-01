# Protocol

Read this before you change `protocol/`, a codec, or the hello. The
protocol joins the Rust compositor and the Haskell WM over a socket pair.
File names here are the design. Where the code differs, the code is the truth.

## Shape

- The schema, the `.proto` files under `protocol/`, is the source of
  truth (`docs/adr/0007-proto-schema-and-generated-cbor-codecs.md`). It
  uses only the Protocol Buffers IDL: the wire is CBOR, and a field's
  number is its CBOR key. `just gen` runs the generator, which writes the
  Rust codecs (`wmonad-proto`) and the Haskell codecs (committed inside
  `haskell/wmonad/`). For the tests, it also writes a generator and a
  round trip of every message and enum in each language.
- Work happens in batches: the compositor sends one
  `ManageStart{seq, events}`, the WM answers with one
  `ManageFinish{seq, commands}`. Frames are CBOR.
- Each side starts its stream with the magic `wmnd`, then its hello
  frame. The WM's `Hello` lists the versions it speaks, and the
  compositor's `HelloAck` names the one both use, with `SessionStart` after
  it (`docs/adr/0034-the-transport-and-a-frozen-hello.md`).
- The protocol has one version, `major.minor`. Messages are grouped into
  families by subject (windows, outputs, input, status, session, log,
  diagnostics). A
  family has no version of its own.
- Never write the version by hand: `just gen` derives it from the schema
  (`docs/architecture.md`, section 4.2).
- On a major mismatch the compositor refuses the WM, and the fallback
  chain follows (`docs/architecture.md`, section 2.4).
- On a version mismatch the compositor shows a notice (never a prompt)
  that suggests restarting the session. `wmonad doctor` reports the fix.

## Rules

- Never edit generated code: change the schema and run `just gen`.
- Within a major version, only add. A new field, enum value or oneof
  variant takes the next unused number. Each new element records the
  minor it arrived in: `wmonad.since` on a field, `wmonad.message_since`,
  `wmonad.enum_since` or `wmonad.value_since` on the others. A new field
  is optional.
- Every change on the wire raises the version, before the first release
  too. A new element's `since` is the minor after the newest one in
  `protocol/versions.lock`, and `just gen` adds that version's line. If
  another branch took that minor first, move your `since` to the next one
  and run `just gen` again. Never edit or remove a line that `master`
  holds.
- Readers skip keys they do not know, but refuse an enum value or oneof
  variant the schema lacks as a decode error. So before sending one, check
  that the protocol version from the hello has it.
- Field numbers start at 1. Never use 19000 to 19999, which protobuf
  reserves.
- Never reuse or renumber a key, remove a required field or change a
  field's type. Needing to means a new major version: ask first and write
  a decision record in `docs/adr/`.
- A large union variant that is rare, such as a diagnostic among a
  cycle's commands, carries `wmonad.boxed`: the Rust codec holds it in a
  `Box`, so it grows no other value of its union. The wire is unchanged.
- A message sent as a frame takes the next unused `wmonad.frame_type`.
  Never renumber a frame type, as with a key. The `wmonad.frame_cap` and
  the `wmonad.state_cap` change only with a new major version.
- Never change the magic, the hello's type numbers 1 to 3, or the
  framing or cap of a hello frame.
  Never change the meaning of a hello key, or remove one. The hello keys
  are those of `Hello`, `HelloAck`, `HelloRefused` and a version entry.
  A new hello key is optional, takes a number up to 23 and carries no
  bulk data. The hello holds no enum and no oneof, so any build reads any
  peer's hello.
- Every message that travels in a frame has a vector in
  `protocol/vectors/`, which both sides decode in their tests.
  `protocol/vectors/invalid/` holds frames a frame reader must not take
  whole. `just gen` writes a missing vector. A vector on `master` is never
  edited or removed, as with `protocol/versions.lock`.
- Change both sides in the same pull request: the schema, the Rust handler, the
  Haskell handler and both test fakes.
- WM logic never reads the wall clock or a random source. Use the batch's
  `now`, the clock record in `SessionStart` and the generator seeded from
  `rng_seed`, so any trace replays exactly.
- Leave the fields reserved for accessibility, input-method preedit and
  commit, and HDR and color hints alone.
- A protocol change gets the `R-protocol` label. Once the generator writes
  the protocol reference page, the change updates it too.

## Deadlines and fallback

The compositor waits 100 ms for `ManageFinish`, then lays the windows out with
its built-in fallback. After 2 s it restarts the WM. Never add a message that
makes the compositor wait longer, or one the WM must answer outside a batch. Ask
first if you think you need one.
