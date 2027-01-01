# 27. The model stores each fact once

## Status

Accepted

## Context

The model of ADR 0026 says twice which window is on which tag: a window
lists its tags, and each tag's order lists its windows. Every operation
must keep the two copies equal, and `validModel` finds a difference only
when it runs. Five of its eight kinds of violation come from those copies
and from names of tags that may not exist. `docs/agents/haskell.md` asks
for invalid states that cannot be built.

ADR 0026 is Proposed. The owner asked in session whether these states can
be removed in place of checked, and two more sketches answered. The
model's codec freezes in M2, so the stored shape is cheap to change only
until then.

The owner accepted this record in session. Asked whether to go ahead with
the indexed shape, the owner said "sure". The owner also asked for the
index in a module of its own, behind an API that keeps its invariant.

## Decision

**Only the window says where it is.** A placed window stores its home
output once and, for each of its tags, a spot: a rank, and when the
window last got the tag's focus. "When" is a sequence number, as ADR
0028 defines it: each new one is above every other on the tag, so the
highest is the most recent. A window's spots cannot be empty and cannot
name a tag twice. No tag of a window is primary. A window that opened
with no output waits for one, and stores neither (ADR 0033).

**A tag's order and focus are read from its windows.** The order is by
rank, and the focus is the window with the highest sequence number. The
window id breaks a tie in both. Each tag still has its own order and
focus, as ADR 0010 decided, but the model stores ranks and no order. A
new window takes a rank below and a sequence number above every other
on its tag. A reorder trades the ranks among the tag's windows. When the
focused window leaves a tag, the window that the config's choice picks
(ADR 0015) gets a new sequence number.

**The windows live in an `IndexedMap WindowId Window`.** `IndexedMap k v`
is a map that keeps an index of its values. A value says which groups it
is in and where it sorts in each, and the map gives a group's keys in
order with no pass over every value. The type knows nothing about windows.
Its module, `WMonad.Core.IndexedMap` in `wmonad:core`, exports no
constructor. So no other code can make the index disagree with the
values. The codec stores the values, and a decoder rebuilds the index
with `fromMap`.

**A tag exists** when the model's set of tags names it, when an output
shows it, or when a window is on it. So no name of a tag can point at
nothing.

This replaces what ADR 0026 stored for a window and a tag. A pulled
window (#83) keeps its home output and spots beside the output and spots
it is pulled to, in a new codec version. So its return restores its old
place, and its home tags still exist while it is away.

## Evidence

- Sketches on the branch `spike/43-tag-models` at commit 5467600, with
  the same properties at 2000 cases each. ADR 0026's shape took 107 code
  lines and 11 invariants. Store-once with a scan took 151 lines and 1: a
  pulled window is not on its home output. Store-once on `IndexedMap`
  took 158 lines, 44 more for the map, and 2: that one, and the index's
  own. Run 2026-12-21.
  <https://github.com/prikhi/wmonad/issues/43#issuecomment-7932742918>
- One property shows that the indexed sketch gives the orders, tags,
  picture and pulled windows that the scan gives. Another shows that the
  scan gives what ADR 0026's shape gives when no window is pulled. A
  returning window takes its old index there and its old rank here.
- Microseconds at 100 windows for open and close, focus next and swap,
  add a tag, and pull, from `TASTY_PATTERN=timing` on that branch.
  ADR 0026's shape: 0.4, 0.4, 0.5, 0.5. The scan: 5.8, 12.3, 2.5, 5.6.
  The index: 1.1, 5.5, 1.5, 1.6.
- `INLINEABLE` on the map's functions took "add a tag" from 1.6 to 1.2
  microseconds and the pull from 1.6 to 1.3. Strict folds changed
  nothing. Same harness, two runs each, 2026-12-21.
- `ixset-typed` 0.6 is the one maintained library of this kind. Its
  `insert` lets two values share a primary key, and a set lists its
  values by their own `Ord`, not by a place in each group. It depends on
  `safecopy` and `template-haskell`.
  <https://hackage.haskell.org/package/ixset-typed-0.6/docs/Data-IxSet-Typed.html>,
  read 2026-12-21.
- LiquidHaskell lists one release for GHC 9.12, built for 9.12.2, and
  needs an SMT solver on the `PATH`. wmonad builds with 9.12.4.
  <https://ucsd-progsys.github.io/liquidhaskell/install/>, read
  2026-12-21.

## Alternatives

**Keep ADR 0026's shape.** It is the fastest, and it needs no new type.
It loses because every operation, with all of issue #44's, must then keep
the copies equal by hand, and a slip shows only when the check runs. All
three shapes cost microseconds per event.

**Store once and scan.** It needs no index and 44 fewer lines. It loses
because each read of a tag passes over every window, which made it 1.7
to 5 times slower than the index. Only one small module can break the
index.

**Keep only the orders, and read a window's tags from them**, as xmonad
does. It stores each fact once too, and it is as fast as ADR 0026's
shape. It loses because a floating window has tags and is in no order,
and because a window's tags could again be on two outputs.

**`ixset-typed`, or types that prove the references.** The library does
not keep a primary key unique, has no order of its own per group, and
brings Template Haskell into the pure core. LiquidHaskell could state
these facts, but it pins the build to one GHC release and adds a solver.

## Consequences

- The five kinds of violation that came from the two copies cannot be
  stored. ADR 0028 removed the three that were left, all about outputs,
  and the invariant check with them.
- The `Order` and `Slot` types go with the code for this record. A
  tabbed group becomes a question for its own issue, with no constructor
  kept for it.
- A floating window gives no rank to the index's group of a tag's tiled
  windows, the ones its layout places. It keeps its tags and its rank in
  each tag's order, so it sinks back to its place there.
- `tagsOf` lists a window's tags in the order of their names.
- Issue #44's reorder operations trade ranks, and its focus operations
  give a new sequence number.
- The codec of issue #49 stores the windows without the index.
- A tag with no window, that no output shows and the tag set does not
  name, is gone. Volatile tags need no code to remove them.
- Tripwire: if the manage-cycle benchmark of issue #16 shows the index in
  its top costs, the scan and ADR 0026's shape are measured again there.

## Amendments

- 2026-12-22: named the focus number a sequence number, and replaced the
  consequence that three kinds of violation stay, both as ADR 0028
  decided (#336).
- 2026-12-22: the window that gets the focus when the focused window
  leaves a tag is the config's choice, as ADR 0015 decided (#348).
- 2026-12-22: a stored window is placed or waiting, and only a placed one
  stores a home output and spots (ADR 0033, #365).
- 2027-01-01: a floating window keeps its place in each tag's order, as the
  owner ruled on #48 (comment 8291003647): "we need to track this
  anyways for the status bars windowlist". It gives no rank to a third
  group of the index, a tag's tiled windows, so its layout leaves it
  out (#48).
