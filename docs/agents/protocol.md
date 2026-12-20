# Protocol

Read this before you change `protocol/`, a codec, or the hello. The
protocol joins the Rust compositor and the Haskell WM over a socket pair.
File names here are the design. Where the code differs, the code is the truth.

## Shape

- One schema, `protocol/wmonad.kdl`, is the source of truth. `just gen`
  runs the generator, which writes the Rust codecs (`wmonad-proto`), the
  Haskell codecs (committed inside `haskell/wmonad/`), a CDDL file and the
  reference page.
- Work happens in batches: the compositor sends one
  `ManageStart{seq, events}`, the WM answers with one
  `ManageFinish{seq, commands}`. Frames are CBOR.
- The hello is the first message each side sends: it says which version
  of each message family the side speaks. Its own shape never changes.
- Messages are grouped into families (windows, outputs, input, status,
  session, log), each with its own version. Both sides use the highest
  version they share, and every frame names its family and version.
- The compositor keeps the previous version of each family for one
  release, through a generated adapter. The stock WM (the default config
  that ships with wmonad) always matches, so it is the fallback.
- On a version mismatch the compositor shows a notice (never a prompt)
  that suggests restarting the session. `wmonad doctor` reports the fix.

## Rules

- Never edit generated code: change the schema and run `just gen`.
- Within a family version, only add. A new field is optional, takes the next
  unused key and records the version it arrived in. Readers skip keys they do
  not know.
- Never reuse or renumber a key, remove a required field or change a
  field's type. Needing to means a new family version: ask first, write
  a decision record in `docs/adr/` and add the adapter.
- Never change the hello's shape.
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
- A protocol change gets the `R-protocol` label and updates the generated
  reference.

## Deadlines and fallback

The compositor waits 100 ms for `ManageFinish`, then lays the windows out with
its built-in fallback. After 2 s it restarts the WM. Never add a message that
makes the compositor wait longer, or one the WM must answer outside a batch. Ask
first if you think you need one.
