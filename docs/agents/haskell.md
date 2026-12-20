# Haskell

Read this before you edit anything under `haskell/`. Module and package names
here are the design. Where the code differs, the code is the truth.

## Layout

- `haskell/wmonad/` holds the library users import, two private
  sublibraries, `wmonad:core` (the pure model) and `wmonad:runtime` (the
  IO side: the socket reader and writer, framing, the log queue), and the
  `wmonad` command.
- GHC comes from the Nix flake. `nix develop` and CI build with it. Report-only
  CI builds against the latest Stack LTS and Stack Nightly are planned.
  Publishing to Hackage comes much later.

## Design

- The model is pure. `wmonad:core` depends on no `process`, `network`,
  `unix` or `stm`, and imports no `System.Process`, `Network.*` or
  `System.Posix.*`. IO lives in `wmonad:runtime`.
- Build in three layers: a pure core that makes every decision, effects
  as small capability classes, and IO interpreters at the edge. A
  function gathers facts through effects, decides in pure code that
  returns a typed plan, then carries the plan out.
- Config actions are pure: they return typed requests built with the
  library's constructors and command language. Never add an `IO` escape
  to the config monad.
- Make invalid states unrepresentable. Values come from smart constructors in
  small type modules. Keep the model's invariant check true after every
  operation. Expose no lenses into the model.
- Each operation that can fail has its own error type, so a caller
  handles only what that call can raise.
- Shared state uses STM, never `IORef` or `MVar`. Status goes out
  through a latest-value `TVar` and a bounded queue, so nothing a status
  bar does can block or kill the WM.
- Use records instead of tuples with more than three fields or repeated field
  types. Put no records inside sum types: use a separate record.
- Persisted state (layout state, extension state, model blobs) uses a
  versioned codec. Never change an existing version's encoding. Add a new
  version and a migration.

## Code

- Prefer a package the project already uses. A new dependency's pull
  request reports its health (`commits-and-prs.md`).
- No partial functions: `head`, `tail`, `init`, `last`, `!!`,
  `fromJust`, `read`, `error`, `undefined`. Use `NonEmpty`, pattern
  matching or `readMaybe`.
- No `unsafePerformIO` or `unsafeCoerce`. Log instead of printing or
  tracing (`logging.md`).
- Explicit import and export lists outside tests. `X.Internal.*` modules
  hold implementation details and only `X` and its own modules import
  them.
- Document every export, including types, records and their fields, as
  you write it: what a caller sees, not how it works.
- Build clean with `-Wall -Wcompat -Wpartial-fields
  -Wmissing-export-lists -Wmissing-deriving-strategies -Wunused-packages`.
  `-Werror` is on only in the flake's build and CI, so warnings never
  block you while you edit, and never in the published `.cabal` file.
- Ask before adding a language extension.
- Format with fourmolu and cabal-gild (`treefmt` runs both).
- Tests use tasty, tasty-hedgehog and tasty-hunit.

## Public API

- `WMonad.*` is stable and follows the PVP: deprecate with a
  `DEPRECATED` pragma and a fix hint before removing anything.
- `WMonad.Unstable.*` carries a `WARNING` pragma and may change.
- Config code never imports an `Internal` module.
- A stable API change gets the `R-api` label.
