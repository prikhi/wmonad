# 17. The compositor is written from scratch on Smithay

## Status

Accepted

## Context

Two Smithay compositors already exist that wmonad could start from:
niri, which has mature DRM, session and NVIDIA code, and Pinnacle, which
already runs a separate config process. Starting from either would save
work. Starting from scratch leaves wmonad's design free.

Not contentious: the owner ruled in session, on issue #147: "the point of this
is to build w/o existing design decisions limiting us".

## Decision

wmonad's compositor is written from scratch on Smithay (ADR 0003). It
does not fork another compositor, so no existing design limits its
architecture. Code from other projects may be adapted where it helps, for
example for HDR, with its copyright notice kept and an entry in
`THIRD_PARTY.md`. Adapting code for the first time is an "ask first"
step.

## Evidence

The reading for #147 compared the options, with clones of Pinnacle at
`12d0241` and niri at `d9656a7`, read 2026-12-20.
<https://github.com/prikhi/wmonad/issues/147#issuecomment-7884775794>

- niri runs X11 apps only through xwayland-satellite, which drops the X11
  instance name that wmonad's rules need (ADR 0018).
- Pinnacle inverts ownership: the compositor owns tags, focus and layout,
  and the config process is a remote control. Its layout request has no
  deadline and no fallback.
- Pinnacle carries GPL-3.0-only files, which wmonad cannot take in
  (ADR 0006).
- The estimated saving through the MVP: about 15 to 25 percent of the
  plumbing work from adapting named niri modules, against 50 to 60
  percent from a fork. A fork would mean removing niri's layout and
  input core and merging a fast upstream into rewritten files for good.

## Alternatives

**Fork niri.** It saves the most code, about half of the planned
compositor. It loses because wmonad would have to rip out niri's layout
and input core, switch its XWayland path, and then merge every upstream
change into files it rewrote. niri's design would still shape wmonad's.

**Fork Pinnacle.** It already has a config process. It loses because its
ownership model is the reverse of wmonad's, its upstream is quiet, and
its GPL-3.0-only parts would have to be removed first.

## Consequences

- Every DRM, session and NVIDIA edge case is met again, so M4a carries
  that risk.
- niri's transaction, frame clock, session and output code are the first
  candidates to adapt, each one asked about first.
- The architecture can differ from niri's and Pinnacle's wherever
  wmonad's goals need it.
