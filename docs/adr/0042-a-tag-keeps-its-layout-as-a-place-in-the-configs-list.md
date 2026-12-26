# 42. A tag keeps its layout as a place in the config's list

## Status

Accepted

## Context

Until the layout commands (#46), every tag tiled with the first layout of
the config's list and with the config's tiling (`configTiling`: the
master ratio and the master count). The commands change both on one tag:
step to the next layout or back to the first, step the master ratio, and
add to the master count. So the model now stores a layout and a tiling
for each tag, which the model's records did not have (ADR 0026, ADR
0027).

The owner ruled on the parts of it in session on 2026-12-25:

- How a tag keeps its layout: "yes" to its place in the config's list
  for cycling and its name for a reload, with duplicate names allowed.
  Then "we can just lookup tag names via positions on reload requests,
  right?". So a tag stores only the place, and the saved state across
  mod+q (#49) carries the old list's names once.
- Which tag an output that shows several tags tiles with: "first viewed
  tag", since a multi-tag view pulls the other tags' windows into the
  first one, "so effectful tag-specific operations occur on the first
  tag".
- The master ratio at the edge of its range: "yes" to a named choice.
  Its default stays put when a step would reach or pass 0 or 1. The
  owner's reason: "if i had 0.6 default and step size of like 0.17 & went
  all the way to end, i could never get back to 0.6 again?".

The owner accepted the rest in session on 2026-12-26, part by part:

- The master count's edge is a named choice too, staying put by default:
  "i pick default instead of fixed".
- A tag that no command changed follows the config on a reload: "yes".
- An action reads the config, as a Reader does: "sgtm", and "def dont
  want 2nd copy".
- The model's writes drop a gone tag's entry: "i think your proposal is
  essentially my proposal, no? cost is probably worth the safety
  guarantee we get but should be measured".
- Per-tag layout lists cover per-output layouts, so `choose` is not
  built: "seems simpler than the 3-cascade option", then "want to finish
  the PR".

## Decision

**A tag stores what a layout command changed, and nothing else.** The
model keeps a map from a tag to its place in the config's layout list,
its own master ratio and its own master count. A tag that is not in the
map has the first layout and the config's tiling. A ratio or a count
that no command set is read from the config, so a changed config reaches
every tag that no command changed. An entry that would say only that is
removed, so the map never holds a tag's state twice. A tag that stops
existing loses its entry, so a tag made again starts over. The model's
three writes of windows and outputs drop such entries, so no operation
has to remember it. The place is a
number and not a layout, because a layout is a function and the config
holds it. A place past the end of the list reads as the first layout. A
list can change only across mod+q, where #49 moves each place by the old
list's names.

**The list is the cycle.** The layout commands step through the config's
list with a `Stepping`, as the tag and window steps do, so
`stepWrapping` is xmonad's `NextLayout`. `choose` is not built: a
list of `ifWider` entries gives each width its own order, as
`ifWider 1050 tall (mirror tall) :| [ifWider 1050 (mirror tall) tall,
noBorders full]` gives the owner's xmonad order at both widths.

**An output tiles with its first viewed tag** in the config's
`ViewOrder`: that tag's layout and tiling, for every window the output
shows. The commands act on the focused output's first viewed tag.

**A step of the master ratio takes an edge choice,** a named choice
(ADR 0015). The command takes it beside the step's size, as a step
between tags takes its `Stepping`. It sees the ratio, the step and a
ratio the tag's last step kept, and returns the new ratio and what to
keep. The library gives three. `stayPut` is the one the stock bindings
are to take once keys can be bound (#51). `clampWithin` is xmonad's
`Tall`. `clampAndReturn` keeps the ratio from before a clamp for the step
back. **A step of the master
count takes an edge choice too,** for a step below 0. `countStaysPut`,
the one the stock bindings are to take (#51), does not move the count,
for the same reason: every count reached is the start plus whole steps.
`countClampsAtZero` lands on 0, as xmonad's `IncMasterN` does.

**An action reads the config.** `Act` gives `getConfig`, so a
command takes the layout list, the tiling and the view order from the
config the WM runs, and a binding names no copy of them.

## Evidence

- xmonad's `Choose` cycles its branches in order and wraps:
  `handleMessage` on `NextLayout` tries the left branch, then the
  right from its first, and `FirstLayout` goes back to the left.
  <https://github.com/xmonad/xmonad/blob/cfbf1ad51d308161c7adf3e2cb41fde3376ac0de/src/XMonad/Layout.hs#L220-L235>,
  read 2026-12-25. The owner's xmonad config binds `NextLayout` and
  `FirstLayout`, and nests `tiled ||| Mirror tiled` inside
  `ifWider`, read 2026-12-25.
- xmonad clamps: `Shrink` gives `max 0 (frac-delta)`, `Expand`
  `min 1 (frac+delta)`, `IncMasterN d` `max 0 (nmaster+d)`.
  <https://github.com/xmonad/xmonad/blob/cfbf1ad51d308161c7adf3e2cb41fde3376ac0de/src/XMonad/Layout.hs#L77-L79>,
  read 2026-12-25. The owner's bindings step the ratio by 3/100 and the
  count by 1.
- xmonad's `X` reads its config from a reader, `XConf`, beside its
  state (`src/XMonad/Core.hs`,
  <https://raw.githubusercontent.com/xmonad/xmonad/master/src/XMonad/Core.hs>,
  read 2026-12-20, as cited in ADR 0009).
- The cost of those writes, from `cabal bench wmonad:bench:wmonad-bench
  --benchmark-options='-p "/manage cycle/" --stdev 2'`, twice each,
  2026-12-26, on a machine running other builds. A manage cycle on 100
  windows took 3.22 and 3.24 us on master and 3.46 and 3.54 us on this
  change. With all nine tags holding a ratio of their own it took 3.81
  and 3.86 us. That is about 0.6 us more per cycle on the measured path, a
  window opening at the master place, against a soft deadline of 100 ms
  (ADR 0040).
- The properties in `haskell/wmonad/test/LayoutCommandsTest.hs` show
  three things. Each command keeps its bounds and changes no other tag.
  Staying put, every ratio reached is the start plus whole steps. After a
  clamp, the step back returns. Run: `just test-hs Layout.Commands`.

## Alternatives

**Store a whole layout and tiling on every tag, copied when the tag is
made.** The reads would need no config. It loses because a tag would hold
a copy of a config fact, and a changed config would reach no existing
tag. A layout is also a function, which no saved state across mod+q can
carry.

**`choose` as a layout combinator, as xmonad's `|||`.** It nests a
cycle inside `ifWider`, so each width keeps its own place. It loses
because a list of `ifWider` entries gives the same orders with no new
combinator, and a place in one list is one number to save across mod+q.

**Pass the layout list and the tiling to each command as arguments.** It
keeps `Act` a state monad over the model alone. It loses because a
binding would hold a second copy of the config's list, which drifts when
the list changes.

**One fixed rule for the master count.** Steps above 1 are rare: every
literal `IncMasterN` step in xmonad at cfbf1ad5 and xmonad-contrib at
8e4880a3 is 1 or -1 (<https://github.com/xmonad/xmonad-contrib/tree/8e4880a36037449c6937799e6dca72430f351d76>,
read 2026-12-26). It loses because a
behavior a user may want otherwise is a config value (ADR 0015), and the
owner picked a default over a fixed rule.

## Consequences

- #49's saved state carries the old config's list of layout names once,
  and moves each tag's place by them on a reload.
- #328's per-tag layout lists make the place index the tag's own list.
  The stored place does not change.
- A layout that keeps state of its own, or answers commands of its own,
  needs a decision of its own. No shipped layout has either.
- #52 makes the commands public as actions, with the rest of `Act`.
