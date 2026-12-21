# 18. XWayland through Smithay's X11 window manager

## Status

Accepted

## Context

The owner runs X11 apps every day: Steam, games and urxvt. A Wayland
compositor runs them through XWayland, and it needs an X11 window manager
for them. Smithay has one built in. xwayland-satellite is a separate
program that does the same job outside the compositor.

Not contentious: the owner ruled in session, on issue #152: dialog parents and
X11 rule matching are "important".

## Decision

wmonad runs X11 apps through Smithay's X11 window manager, inside the
compositor. Window rules can match the X11 class and instance, and X11
dialogs know their parent window.

## Evidence

The comparison for #152, with sources read 2026-12-20:
<https://github.com/prikhi/wmonad/issues/152#issuecomment-7884776329>

- Smithay's X11 window manager exposes the class and the instance.
  xwayland-satellite drops the instance: its `get_wm_class` says "ignore
  instance".
- Smithay's exposes the dialog parent. Satellite uses it only if the
  parent is an active toplevel, and otherwise skips it (its issue #564,
  open).
- Satellite has no drag and drop from Wayland to X11 (its issue #133,
  open since 2025-03).
- niri chose satellite because "Integrating Xwayland is quite a bit of
  work" and "You tend to get an endless stream of X11 bugs" (niri FAQ).
- Tripwire: the count of X11 bugs met through M3. A steady stream of them
  reopens this choice.

## Alternatives

**xwayland-satellite.** A bug in it crashes only satellite, not the
compositor, and wmonad would write supervision code only, not an X11
window manager policy. It loses because rules could no longer match the
instance name, and dialogs whose parent is not an active toplevel would
lose their parent.

## Consequences

- wmonad writes the X11 window manager policy: the required
  `XwmHandler` methods, selections, stacking and scale.
- An X11 bug runs inside the compositor and can hang it, so the X11 code
  needs its own tests and the safety net.
- Window role matching still needs a query of wmonad's own, since neither
  option exposes the role.
