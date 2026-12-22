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
  `haskell/wmonad/`).
- Work happens in batches: the compositor sends one
  `ManageStart{seq, events}`, the WM answers with one
  `ManageFinish{seq, commands}`. Frames are CBOR.
- The hello is the first message each side sends: it says which protocol
  version the side speaks. Its own shape never changes.
- The protocol has one version, `major.minor`. Messages are grouped into
  families by subject (windows, outputs, input, status, session, log). A
  family has no version of its own.
- On a major mismatch the compositor starts the stock WM (the default
  config that ships with wmonad), which always matches.
- On a version mismatch the compositor shows a notice (never a prompt)
  that suggests restarting the session. `wmonad doctor` reports the fix.

## Rules

- Never edit generated code: change the schema and run `just gen`.
- Within a major version, only add. A new field, enum value or oneof
  variant takes the next unused number. Each new element records the
  minor it arrived in: `wmonad.since` on a field, `wmonad.message_since`,
  `wmonad.enum_since` or `wmonad.value_since` on the others. A new field
  is optional.
- Readers skip keys they do not know, but refuse an enum value or oneof
  variant the schema lacks as a decode error. So before sending one, check
  that the protocol version from the hello has it.
- Field numbers start at 1. Never use 19000 to 19999, which protobuf
  reserves.
- Never reuse or renumber a key, remove a required field or change a
  field's type. Needing to means a new major version: ask first and write
  a decision record in `docs/adr/`.
- Never change the hello's shape. It holds no enum and no oneof, so any
  build reads any peer's hello.
- Every message has valid and invalid examples in `protocol/vectors/`,
  which both sides decode in their tests. Released vectors are never
  edited or removed.
- Change both sides in the same pull request: the schema, the Rust handler, the
  Haskell handler and both test fakes.
- WM logic never reads the wall clock or a random source. Use the batch's
  `now`, the hello's clock record and the generator seeded from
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
