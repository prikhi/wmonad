# 30. Borders are a policy, a layout switch and a fullscreen rule

## Status

Accepted

## Context

A border shows which window has the focus. A window that is alone needs
none, and a border around a fullscreen video is noise. The compositor
draws the border (issue #58), and the window manager decides which
windows get one (issue #45).

The setup that wmonad replaces removes borders in three ways that its
user sets apart: for a window that is alone, for one layout, and for a
fullscreen window. One rule for all three cannot tell a fullscreen
window from a window that is alone.

Not contentious: the owner ruled in session on 2026-12-22. On fullscreen:
"any fullscreen-hinted(ewmh or w/e) on mine gets no borders too,
regardless if other outputs exist". Shown the three parts below, the
owner answered "that seems more reasonable?" and then "do the borders
rework". Asked whether the policy should be a named choice that a config
can write itself (ADR 0015), the owner answered "yep".

## Decision

Three separate things decide a window's border.

**A policy in the config**, the named choice `Borders` in the field
`configBorders` (ADR 0015). It answers whether a window has a border, a
floating one too: as the owner ruled on #48, floating windows "are
subject to the config same border rules". It is given whether the window
is alone on its output, how many outputs are connected and whether the
window is fullscreen. A window is alone when it is the only window its
output shows, tiled or floating. In a layout that stacks, the top tiled
window counts as the only tiled one, because only it shows. So a tiled
window under a float keeps its border, as the owner ruled on #48:
"wouldn't a border here help so you could tell if the floating or sole
tiled window was focused?", then "sure". The library offers three
choices. `smartBorders` is the default: the window has no border when it
is alone and its output is the only one connected. `noBorderWhenAlone`
drops the border of a window that is alone on any number of outputs.
`alwaysBorders` gives every window a border. A config can write its own
choice, with its own name. The choice sees no window's identity: a
border for one window is a rule's property (issue #53).

**A switch on the layout**, `noBorders`. No window of a layout under it
has a border, whatever the policy. `noBorders full` is the usual case.

**A rule for fullscreen windows**: a fullscreen window has no border on
any number of outputs, under every library choice but `alwaysBorders`.
The rule lives in the choices, because the policy is also how a config
keeps borders on fullscreen windows.

The switch wins over the policy for the windows of its layout. The
layout step decides the borders of the windows it places as it places
them, and the step that shows the floating windows decides theirs.
`update` returns one border command, on or off, after each window's
geometry. All connected outputs count, with or
without windows. Focus decides a border's color (issue #58), never
whether a window has one.

## Evidence

- The owner's xmonad config applies `smartBorders` to its tiled layouts
  and `noBorders` to Full, as two modifiers.
  <https://github.com/prikhi/xmonad-config/blob/556f80025b5a83d16035ad7ba4ad28c37b93acab/src/Config.hs#L86-L92>,
  read 2026-12-22.
- xmonad-contrib's `smartBorders` is `lessBorders Never`. A tiled window
  that is alone loses its border only when one screen exists
  (`singleton screens`). A floating window that covers the screen loses
  it on any number of screens. `noBorders` is a separate modifier, and
  the `Screen` case drops the border of a window alone on any screen.
  <https://github.com/xmonad/xmonad-contrib/blob/56a97e0d98a27835dd635357573136dd7bdc3f71/XMonad/Layout/NoBorders.hs#L75-L99>
  and lines 240 to 301 of the same file, read 2026-12-22.
- The three parts are built in `WMonad.Core.Layout`, and `update` sends
  a border command for each placed window. The tests give each policy
  one and two outputs, a fullscreen window among others, and a layout
  under `noBorders`. A choice that a config writes from the public
  `WMonad.Layout` alone works too. Run with `just test-hs`, 2026-12-22.
- Thin: no window can be fullscreen yet, so the border pass takes the
  fullscreen flag as an input. Tripwire: issue #48 builds the state, and
  a rule there that this record cannot express reopens it.

## Alternatives

**Every window always has a border.** It is no code and no config value.
It loses because the owner's daily setup removes borders in three cases,
and wmonad replaces that setup.

**One fixed smart rule.** It is one function. It loses
because a behavior is a config value (ADR 0015), and because it joined
three decisions that users make apart.

**A border pass after the layout**, as `docs/architecture.md` first
planned. It keeps the layout step small. It loses because the pass must
know the layout's shape and its switch, and a caller could hand it
another rectangle than the layout got.

**A closed sum type for the policy**, as this record first decided. Its
values can be compared and listed. It loses because a config that wants
a rule the three do not offer, such as borders only on two or more
outputs, then needs a patch (ADR 0015).

**xmonad-contrib's whole `Ambiguity` type**, with its float cases and
its `Combine`. Its users know it. It loses because a config can write
any of its cases as a border policy of its own, since the policy is
config code (ADR 0015). The owner agreed on #48: "sure, thats make more
sense anyways".

## Consequences

- Issue #58 draws a border where the command says so.
- Issue #48 gives the border decision each window's fullscreen state.
- A border choice for one window, as xmonad's `hasBorder`, is a rule's
  property (issue #53).
- The shipped `full` has borders under `alwaysBorders`. A config that
  wants the owner's setup writes `noBorders full`.

## Amendments

- 2026-12-22: the policy is a named choice that a config can write
  itself, and the fullscreen rule is part of the library's choices
  (#360).
- 2027-01-01: the policy decides a floating window's border too, as the
  owner ruled on #48 (comment 8291003647). The switch covers only the
  windows its layout places, because it is a modifier of the layout
  (#797).
- 2027-01-01: a window is alone only when it is the only window its
  output shows, floats counted. The `Ambiguity` alternative loses
  because a config can write any of its cases itself. The owner ruled
  both on #48 (comment 8294229668) (#797).
