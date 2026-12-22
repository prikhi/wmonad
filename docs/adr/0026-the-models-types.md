# 26. The model's types

## Status

Rejected

## Context

Issue #43 fixes the types of the pure model before any operation is
written on them. ADR 0010 chose one window order per tag, but it decided
without the comparison that issue #150 asked for. ADR 0025 then made a
tag's identity its home output plus its name. `docs/agents/haskell.md`
asks for invalid states that cannot be built, smart constructors and no
lenses. The architecture asked for an invariant check, `validModel`, that
runs "in debug builds", and `docs/agents/testing.md` lists that check.
This record changes when the check runs, so the owner decides it.

The model's codec freezes in M2, so the shape of these types is cheap to
change only until then.

ADR 0027 replaced what this record stored for a window and a tag, before
this record was accepted. The owner then asked in session on 2026-12-22
what public stored records are for, and agreed ("sgtm") to keep them
private until an extension needs them.

ADR 0028 then removed the invariant check that this record built
`step` and the config value around, and it took over the parts of this
record that stood. So this record is rejected, and it stays as the
reason the check was dropped.

## Decision

**A window stores its home output once.** So a window's tags cannot be
on two outputs. ADR 0027 decides the rest of what a window and a tag
store. A connected output stores its rectangle and the names of its own
tags that it shows. An output's key is opaque and stays valid while the
output is unplugged.

**Only `WMonad.Core.Model` builds or changes a model.** The public
`WMonad.Model` reads a model. It exports no lens and no constructor of a
stored record. The stored records are private to `wmonad:core`, and no
public module shows them. What an extension package may read or change,
and how, is a decision of its own. It is owed before the first extension
lands (issue #179).

**`validModel` returns a list of typed violations.** `update` stays pure
and total. A second function, `step`, runs `update` and then the check,
when the config sets `configModelChecks` to `CheckEveryStep`. It returns
the violations as a typed error in place of the new model. The default is
`NoModelChecks`. A config is a build of the WM, so this value takes the
place of a debug build.

Two shapes are decided here and built by their own issues, each with a
new codec version. A missing output's tags get a host output (#91).
Scratchpads and sticky windows get places that are not tags (#112).

## Evidence

- Both tag models as sketches with the same properties, at commit a70dc9f
  of the branch `spike/43-tag-models`. One tag per window with a pull
  took 78 lines and 7 invariants, against 107 and 11 for a window on
  several tags. Only the second could show one window on two tags.
  <https://github.com/prikhi/wmonad/issues/43#issuecomment-7929376453>,
  run 2026-12-21.
- Two of the sketch's 11 invariants said that a window's tags, and a
  pulled window's old tags, share an output. Storing the output once
  makes both impossible to break.
- GHC's `assert` fires at `-O0` and not at `-O1`, unless
  `-fno-ignore-asserts` is set. Measured with GHC 9.12.4 on a program
  that prints `assert (length "ab" == 3) "no"`: `ghc -O0`, `ghc -O1` and
  `ghc -O1 -fno-ignore-asserts` gave exit 1, exit 0 and exit 1.
- cabal passes `-O1` to GHC by default
  (`cabal build lib:core -v2 | grep -- -O1` in the dev shell).
- hlint's ban on `head` also refuses the total `NonEmpty.head`. The code
  matches on `:|` instead (`hlint haskell/` on the sketches).

## Alternatives

**One tag per window, with a pull record.** It is the simplest model that
passes the pull test, and it is 29 lines and 4 invariants smaller. It
loses because it cannot show a window on two tags at once. The M1 demo
and the owner's ruling in ADR 0010 both ask for that.

**GHC's `assert` in `update`.** It needs no config value. It loses
because a default build uses `-O1`, where it never fires. So neither CI
nor a user could turn the check on without a rebuild with other flags.
It would also make `update` throw, and the architecture wants it total.

**Publish the stored records under `WMonad.Unstable.Model`.** An
extension author could then write an operation that the library lacks.
It loses for now because no extension exists to design for. The records
were also the one way config code could build a broken model. A hidden
record can be published later, and a published one is hard to take back.

**Build the group, pull and guest types now.** The codec would not need
new versions for them. It loses because every function would carry cases
that no code can reach or test yet.

## Consequences

- Issue #44 writes its operations inside `WMonad.Core.Model`, and each
  one keeps `validModel` empty. Its properties run the check after every
  step.
- The codec of issue #49 stores these records. Each shape that a later
  issue adds is a new codec version with a migration.
- `WMonad.Model` is stable API from its first release. A new field in a
  stored record changes no public module.
- Config code can show a `Violation` and cannot match on one.
- The runtime loop (issue #24) calls `step`. On a violation it keeps the
  old model and logs the violations. So a config that checks every step
  loses the event that broke the model, where another config would go on
  with a broken model.
- `docs/agents/testing.md` still says "in debug builds". Its fix is a
  pull request of its own, after the code for this record.
- ADR 0010's tripwire at the M3 close still stands.
- ADR 0027 leaves `validModel` three kinds of violation, all about
  outputs.
