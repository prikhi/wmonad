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
rework".

## Decision

Three separate things decide a window's border.

**A policy in the config**, the sum type `Borders` in the field
`configBorders`, for a window that is alone on its output.
`SmartBorders` is the default: the window has no border when its output
is the only one connected. `NoBorderWhenAlone` drops the border on any
number of outputs. `AlwaysBorders` gives every window a border. A window
is alone when its layout placed no other window, or when the layout
stacks its windows, because only the top one shows.

**A switch on the layout**, `noBorders`. No window of a layout under it
has a border, whatever the policy. `noBorders full` is the usual case.

**A rule for fullscreen windows**: a fullscreen window has no border on
any number of outputs, under every policy but `AlwaysBorders`. So the
policy is also how a config keeps borders on fullscreen windows.

The switch wins over the policy, and the policy over the fullscreen
rule. The layout step decides the borders as it places the windows, and
`update` returns one border command, on or off, after each window's
geometry. All connected outputs count, with or without windows. Focus
decides a border's color (issue #58), never whether a window has one.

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
  under `noBorders`. Run with `just test-hs`, 2026-12-22.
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

**xmonad-contrib's whole `Ambiguity` type**, with its float cases and
its `Combine`. Its users know it. It loses for now because floats do not
exist yet (issue #48), and a case can join the sum type when one is
needed.

## Consequences

- Issue #58 draws a border where the command says so.
- Issue #48 gives the border decision each window's fullscreen state.
- A border choice for one window, as xmonad's `hasBorder`, is a rule's
  property (issue #53).
- The shipped `full` has borders under `AlwaysBorders`. A config that
  wants the owner's setup writes `noBorders full`.
