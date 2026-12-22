# 26. The model's types

## Status

Proposed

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

## Decision

**ADR 0010 stands.** Each tag stores its own order of slots. An order
that is not empty has one focused slot, and its type cannot hold a slot
twice. `Slot` is a type of its own with one constructor today, so a group
of windows can become a slot later.

**A window stores its home output once**, plus a non-empty list of tag
names with the primary tag first. So a window's tags cannot be on two
outputs. A connected output stores its rectangle and the names of its own
tags that it shows. An output's key is opaque and stays valid while the
output is unplugged.

**Only `WMonad.Core.Model` builds or changes a model.** The public
`WMonad.Model` reads a model. It exports no lens and no constructor of a
stored record. The stored records are public only in
`WMonad.Unstable.Model`, behind the warning category `x-wmonad-unstable`.
Code that builds a record there by hand must keep `validModel` empty
itself.

**`validModel` returns a list of typed violations.** `update` stays pure
and total. A second function, `step`, runs `update` and then the check,
when the config sets `configModelChecks` to `CheckEveryStep`. It returns
the violations as a typed error in place of the new model. The default is
`NoModelChecks`. A config is a build of the WM, so this value takes the
place of a debug build.

Three shapes are decided here and built by their own issues, each with a
new codec version. A pulled window records the tags and places it left
(#83). A missing output's tags get a host output (#91). Scratchpads and
sticky windows get places that are not tags (#112).

## Evidence

- Both tag models as sketches with the same properties, at commit a70dc9f
  of the branch `spike/43-tag-models`. Per-tag order took 107 code lines
  and 11 invariants. One tag per window with a pull took 78 lines and 7.
  Both passed the 7 shared properties at 2000 cases each. Only per-tag
  order could show one window on two tags.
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

**Keep membership only in the orders**, as xmonad's `StackSet` does. A
window's tags would be the orders that hold it, and one invariant would
go. It loses because a floating window sits outside every order and still
has tags, and because no order can say which tag is primary.

**GHC's `assert` in `update`.** It needs no config value. It loses
because a default build uses `-O1`, where it never fires. So neither CI
nor a user could turn the check on without a rebuild with other flags.
It would also make `update` throw, and the architecture wants it total.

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
  stored record changes only `WMonad.Unstable.Model`.
- The runtime loop (issue #24) calls `step`. On a violation it keeps the
  old model and logs the violations. So a config that checks every step
  loses the event that broke the model, where another config would go on
  with a broken model.
- `docs/agents/testing.md` still says "in debug builds". Its fix is a
  pull request of its own, after the code for this record.
- ADR 0010's tripwire at the M3 close still stands.
