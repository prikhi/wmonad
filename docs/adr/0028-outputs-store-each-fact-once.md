# 28. Outputs store each fact once, and the model has no invariant check

## Status

Accepted

## Context

ADR 0027 left `validModel` three kinds of violation, all about outputs:
an output shows a tag twice, the focus names an output that is not
connected, and no output has the focus. The owner asked in session on
2026-12-22: "what are the output violations, why wouldn't we have
architected around those?" Nothing but the scope of ADR 0027's sketches
had kept them. ADR 0026, never accepted, built a check, a `step`
function and a config value around those violations.

The owner was shown the shape below, the pitfalls, and the removal of
the check, and answered: "i think that seems pretty reasonable for now".
Issues #91 and #112 bring shapes that could be invalid. Of those, the
owner said: "they should be responsible for arguing the
design/architecture change needed for store-once or for forcing the
invalid states to be representable".

This record uses one term in place of ADR 0027's "stamp", which the
owner found opaque. A sequence number is an `Integer` that says when
something last happened. It is not a time. Each new one is above every
other that it is compared with, so the highest is the most recent. This
record also ends ADR 0027's consequence that three kinds of violation
stay.

## Decision

**An output stores when it last got the focus**, as a sequence number.
The focused output is the connected output with the highest number, and
the output's id breaks a tie. The model stores no separate focus. A new
output takes a number below every other, so connecting one does not move
the focus. It takes a number above every other instead if the config's
connection says that it takes the focus (ADR 0015). So does the config's
primary output, the first that its output order lists. No operation
disconnects an output yet. Issue #91 decides
what a returning output shows and whether the focus returns with it.

**An output stores a rank for each tag it shows**, in a map from the
names of its own tags that is never empty. The tag with the lowest rank
is shown first, and the tag's name breaks a tie. Operations set the
ranks. The order is not the order in which tags were viewed. A new
output shows the tag that the config's connection picks, the config's
first tag by default. The issue that lets a tag's
spec leave an output out decides what an output with no tag shows.

**An output points at one of the tags it shows**, the pointed tag, which
holds its focus. The pointer is the one marked entry of the output's
views, behind a module whose exports cannot leave it on a tag the output
does not show. The model stores no window and no history for it. The
output's focused window is the pointed tag's own focus. When that tag
holds no window, it is the focus of the first shown tag in the view
order that has one. So an output that shows a window always has a focused window,
an invariant the owner ruled on 2026-12-31. These rules move the
pointer and the focus. Each names its source on #47.

- Viewing a tag alone points at that tag, the one the output shows. A
  tag that joins the view leaves the pointer where it is (8113567071).
  A window the user focused keeps the focus while it is shown. When the
  pointed tag holds no window, a tag that joins or leaves, or a window
  that arrives without the focus, can change the tag that gives the
  output's focus. If that tag holds the focused window, the pointer stays
  and the window takes that tag's focus. Else the output points at the
  first shown tag in the view order that holds it (8240381243).
- A window that takes the focus points its output at its tag
  (8113617810, 8206903576): the pointed tag if that holds the window,
  else the first shown tag in the config's view order that does
  (8206746956).
- One rule covers the focused window leaving the screen. While another
  shown tag holds the window, it keeps the focus. Else another shown
  window takes it, picked by the cause, as the owner ruled on #47. A
  window action removes one window, and the rest keep their order: a
  close, a close on one tag, a move to a hidden tag or a toggle of its
  shown tag. So the departure choice picks among the shown windows in
  the order the output shows them: by default the neighbor, where the
  user looks (8206903576, 8240214175). A tag action, a shown tag leaving
  the view, removes a group and reflows the layout, so position decides.
  The refocus choice picks: by default the window now under the middle of
  where the focused one was (8108918959, 8112983101, 8240270960,
  8240381243). When the pointed tag leaves and no window is shown, the
  output points at the first shown tag in the view order. A tag that is
  not pointed and leaves no window shown leaves the pointer where it is
  (8240381243).
- A new window that no rule places lands on the pointed tag by default
  (8113617810). A window that comes to a tag with an arrival that takes
  the focus takes that tag's focus, so viewing the tag focuses it. It
  takes the output's focus too when the output shows the tag. An output's focused
  window that moves takes the focus where it lands, on another output
  too. The owner confirmed both on 2026-12-31.
- A focus step goes through the shown windows in the order the output
  shows them (8240214175).
- In a layout that stacks, the output's focused window is on top, as the
  architecture's stacking rule says. Any other window there would leave
  the focus on a window nobody sees.

The landing, the departure and refocus choices, whether an arrival takes
the focus, and the view order are config values (ADR 0015). The rest is
fixed, because it is what an output's focus means. The focus is the
pointed tag's focus, so a window that takes the focus must point the
output at its tag. A window the user focused keeps the focus while it is
on screen. A tag that joins moves no focus, as a view moves none, and a
binding that wants it focused adds a focus action. The saved state
carries the pointer across `mod+q`.

**The model stores when each tag was last viewed**, as a sequence number
one above every other tag's in the model. Reads use the numbers of tags
that exist, so a number left by a tag that is gone breaks nothing. The
first operation that views a tag builds this, in issue #44. A command may
need one tag to stand for a window that is on several. That tag is a
named choice of each command that asks, with a default of its own, as
the owner ruled on #295 (see Evidence). The output's pointed tag is
one more such asker. Its default is the first of the shown tags in the
view order.

**The model has no invariant check.** `validModel`, `Violation`, `step`,
`InvalidModel` and the config's `configModelChecks` go. `update` stays
pure and total. A later shape that could be invalid either stores its
facts once or argues for a check in its own ADR.

**These parts of ADR 0026 stand, and this record now holds them.** Only
`WMonad.Core.Model` builds or changes a model. The public `WMonad.Model`
reads it, and exports no lens and no constructor of a stored record. The
stored records are private to `wmonad:core`. What an extension package
may read or change is a decision owed before the first one lands (#179).

Fields are named for what they record: `spotFocusedAt` and
`outputFocusedAt`.

## Evidence

- The three violations each read a stored list or a stored focus:
  `validModel` in `haskell/wmonad/core/WMonad/Core/Model.hs` at commit
  0b10b2e reads `outputViews` and `modelFocus` and nothing else.
- Nothing calls `step` or reads `configModelChecks` outside the tests:
  `grep -rn "step\|configModelChecks" haskell/wmonad/runtime
  haskell/wmonad/src` at commit 0b10b2e prints nothing.
- The shape was built before this record, on the branch
  `agent/43-outputs-once`. `cabal test all --test-options="--hedgehog-tests
  1000"` passed 74 tests on 2026-12-22. Two properties replace the check
  for outputs: a connected output has the focus exactly while one is
  connected, and connecting an output never moves the focus.
- 16 of 16 hand mutants of that code were killed on 2026-12-22, each by
  `cabal test all` with one line changed. They cover a new output's
  number, a known output connecting again, the focus read, the view order
  and the never-empty map. The code's pull request lists them.
- The owner's ruling that the tag that stands for a window is a named
  choice per asker, each with its own default:
  <https://github.com/prikhi/wmonad/issues/295#issuecomment-7970097475>,
  written 2026-12-22.
- The owner's rules for an output's pointed tag, on #47, written
  2026-12-26 to 2026-12-29: <https://github.com/prikhi/wmonad/issues/47#issuecomment-8108918959>,
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8112983101>,
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8113567071>,
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8113617810>,
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8206746956> and
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8206903576>, read
  2026-12-30.
- The owner's rules for a focus step, the refocus default and a pointed
  tag that leaves, on #47, written 2026-12-30:
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8240214175>,
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8240270960> and
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8240381243>, read
  2026-12-31.
- The owner's example for the tag that stands for a window:
  <https://github.com/prikhi/wmonad/issues/295#issuecomment-7938510496>,
  written 2026-12-22.
- The owner's rulings of 2026-12-31 on #47. The invariant and the two
  confirmations:
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8248531093>.
  The pick by the cause:
  <https://github.com/prikhi/wmonad/issues/47#issuecomment-8248844551>.
  Both read 2026-12-31.
- `nonempty-containers` 0.3.6.0 in the flake's package set depends on
  `aeson`, `comonad`, `indexed-traversable`, `invariant`,
  `nonempty-vector`, `semigroupoids`, `these` and `vector`
  (`getCabalDeps.libraryHaskellDepends` of the package, read 2026-12-22).
  Version 0.4.0.0 builds with the flake's GHC 9.12.4 through an override,
  and its 849 tests pass (`nix build .#wmonad -L`, 2026-12-22). Stackage
  LTS has 0.3.6.0 (<https://www.stackage.org/lts/package/nonempty-containers>,
  read 2026-12-22).
- Thin evidence: no read of outputs or tags is measured. A machine has a
  few outputs and about ten tags on each. The benchmark of issue #16
  reopens this if a read shows up there.

## Alternatives

**Keep the three checks.** It is the least work, and a check catches a
bug in an operation that a type cannot. It loses because the types can
rule these three states out. The check would keep a config value, an
error path and a rule alive for states that cannot be stored.

**Keep an empty `validModel` for later shapes.** It loses because it is
dead code until such a shape exists, and that shape's issue must argue
for it anyway.

**Put the tags in an `IndexedMap`, grouped by output and sorted by last
view.** It would give "the tag viewed before this one" with no pass over
the output's tags. It loses for now because an output has about ten
tags. Reads go through functions of `WMonad.Core.Model`, so the swap
later changes that module alone.

**Take the never-empty map from the `nonempty-containers` package.** It
is a published, tested type with the full `containers` API. Its weight
is no argument: the runtime and the CLI already depend on `aeson`. It
loses for now because its strict map came in 0.4, and the nixpkgs pin
and Stackage LTS both have 0.3.6.0, whose map is lazy in its values. A
bound of 0.4 would stop Stack LTS users from building.
`nix/haskell.nix` fails the build once the pin has 0.4, with a message
to swap the module for the library.

**Order an output's views by when each was viewed.** It loses because
the first view is where a new window opens, and an operation must be
able to set that order.

**Store one counter for the whole model.** It loses because "the counter
is above every number" would be a new invariant. The next number is read
from the numbers in use.

## Consequences

- Issue #44 writes the view and focus operations on this shape. No
  operation has an invariant to keep.
- Issue #47 adds the pointed tag, version 2 of the saved state and
  directional focus from the output's focused window. A reader of
  version 1 points each output at the first tag it shows.
- The model keeps no focus history across an output's shown tags. So a
  close that passes the output's focus lists first the windows of the
  tag whose focus is the output's, by their history there, and then the
  other shown windows.
- Each guarantee about outputs is a property of its own in the tests.
- On an unplug, the focus falls to the output that got it last. Issue
  #91 makes that a config value, and its policy gives the chosen output
  a new number. Issue #91 also widens the key of an output's views for
  guests.
- A never-empty map, `WMonad.Core.NonEmptyMap`, holds a window's spots,
  and a never-empty map with one pointed key, `WMonad.Core.PointedMap`,
  holds an output's views.
- `docs/architecture.md` sections 5.1, 5.2 and 11 change with the code,
  in the code's pull request.
- `docs/agents/haskell.md` and `docs/agents/testing.md` name no
  invariant check, and ADR 0026's status is Rejected.

## Amendments

- 2026-12-22: corrected why the `nonempty-containers` package was not
  taken, and added the build failure that says when to take it (#313).
- 2026-12-22: whether a new output takes the focus, and which tag it
  shows first, are the config's choice, as ADR 0015 decided (#354).
- 2026-12-22: the config's primary output takes the focus when it
  connects (#359).
- 2026-12-24: the build failure lives in `nix/haskell.nix`, since #492
  split the flake's Nix code into `nix/` (#511).
- 2026-12-31: an output points at one of the tags it shows, which holds
  its focus, by the rules the owner gave on #47. The tag that stands for
  a window is each asker's choice, as #295 ruled (#742).
- 2026-12-31: the Consequences say the rule files' fix and ADR 0026's
  rejection are done, each in a pull request of its own (this pull
  request).
