# Haskell

Read this before you edit anything under `haskell/`. Module and package names
here are the design. Where the code differs, the code is the truth.

## Layout

- `haskell/wmonad/` holds the library users import, the `wmonad`
  executable and four private sublibraries. The executable's `Main` only
  calls `wmonad:cli`.
  - `wmonad:core`: the pure model.
  - `wmonad:runtime`: the IO side, which is the socket reader and writer,
    framing and the log queue.
  - `wmonad:cli`: the `wmonad` command line.
  - `wmonad:test-assert`: the tests' assertions, which depend on nothing
    of wmonad's.
- GHC comes from the Nix flake. `nix develop` and CI build with it.
- The `Latest` workflow builds and tests the package against the latest
  Stack LTS and Stack Nightly every Monday. These lanes only report, as
  `rust.md` describes under "Toolchain".
- Publishing to Hackage comes much later.

## Design

- The model is pure. `wmonad:core` depends on no `process`, `network`,
  `unix` or `stm`, and imports no `System.Process`, `Network.*` or
  `System.Posix.*`. IO lives in `wmonad:runtime`.
- Build in three layers: a pure core that makes every decision, effects
  in between, and IO interpreters at the edge. A function gathers facts
  through effects, decides in pure code that returns a typed plan, then
  carries the plan out.
- Write each runtime effect as an effectful effect with dynamic dispatch,
  with an IO interpreter and a pure test double
  (`docs/adr/0021-runtime-effects-with-effectful.md`). Static dispatch is
  for an effect that never needs a double. Keep effect types out of the
  public `WMonad.*` modules.
- Start a runtime thread only with `Effectful.Concurrent`. Never call
  `Control.Concurrent.forkIO`, and never unlift `Eff` to `IO`. A forked
  thread gets a copy of its parent's effects, so state that threads share
  lives in STM.
- Config actions are pure: they return typed requests built with the
  library's constructors and command language. Never add an `IO` escape
  to the config monad.
- Config code, such as a layout's placement or a named choice's pick,
  lives only in `ConfigCode`. Make it only with its layout's or choice's
  builder, which takes a name and a plain function and records where the
  config called it (`HasCallStack`). A combinator that builds one from
  another freezes the call stack, so the place is its caller's. A new kind
  of choice adds a `ChoiceKind` constructor.
- Run config code only with `call`, through a use whose result's head
  holds all the code computes, such as `forcedEach` for a structure.
- A public module exports a choice's name and parts as functions, never as
  record fields: a record update would change the name and leave the
  blame on the old one.
- Make invalid states unrepresentable. Values come from smart constructors in
  small type modules. Store each fact of the model once, so that no
  operation has an invariant to keep. A shape that could be invalid needs
  an ADR that argues for it. Expose no lenses into the model.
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

- Prefer a package the project already uses, and the defaults in
  `docs/agents/ref/libraries.md`. A new dependency's pull
  request reports its health (`commits-and-prs.md`).
- Log instead of printing or tracing. Only a `Console` module prints
  (`logging.md`, "Printing").
- `X.Internal.*` modules hold implementation details and only `X` and its
  own modules import them. A test module inside the tree, such as
  `X.InternalTest`, is one of its own.
- Reuse before you write. Search for a function of the same shape before
  you add one. A shape that appears a second time moves to one shared
  module, and both callers use it (`commits-and-prs.md`).
- Document every export, including types, records and their fields, as
  you write it: what a caller sees, not how it works.
- Build clean with the warnings that the `warnings` stanza in
  `wmonad.cabal` turns on. `-Werror` is on only in the flake's build, CI
  and `just check-fast`. So warnings never block you while you edit, and
  the published `.cabal` file has no `-Werror`.
- Common language extensions, such as `TypeFamilies`, need no ask. Ask
  before you add any extension that weakens type checking or changes how
  code compiles or runs. Some examples are `IncoherentInstances`,
  `UndecidableInstances`, `Strict`, `TemplateHaskell`, `CPP` and
  `CApiFFI`.
- Format with fourmolu and cabal-gild (`treefmt` runs both).
- Tests use tasty, tasty-hedgehog and tasty-hunit. A test module's name
  ends in `Test`: `.hlint.yaml` allows partial functions only there.

## Public API

- From the first Hackage release, `WMonad.*` is stable and follows the
  PVP: deprecate with a `DEPRECATED` pragma and a fix hint before removing
  anything. Before that release, change it freely.
- `WMonad.Unstable.*` carries a `WARNING` pragma and may change.
- Config code never imports an `Internal` module.
- A stable API change gets the `R-api` label.
