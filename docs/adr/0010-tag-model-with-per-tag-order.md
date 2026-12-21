# 10. The tag model, with per-tag order

## Status

Accepted

## Context

xmonad gives each window one workspace. wmonad uses tags instead: a window
may be on several tags, and an output shows a tag. A window on two tags
of one output needs an order on each of them, and the model must stay
pure and checkable (ADR 0009).

Not contentious: the owner ruled in session, on issue #150: "yes, this one was
very much me".

## Decision

wmonad uses the tag model of `docs/architecture.md` section 5.2. A
window has a non-empty set of tags, and all of a window's tags live on one
output. Each tag keeps its own window order and focus, so a window on
several tags of one output has its own place on each. A window can be
pulled to another output, which records where it came from. Library
actions and policy values in the config decide how tags behave.

## Evidence

- The owner's design asks for per-tag order. It is not a default picked
  up from research.
  <https://github.com/prikhi/wmonad/issues/150#issuecomment-7891324811>,
  read 2026-12-20.
- The owner's current xmonad config never puts one window on two
  workspaces, and the older awesome config's toggle-tag is the source of
  the multi-tag wish. So the model goes beyond what is in use today.
  <https://github.com/prikhi/wmonad/issues/150#issuecomment-7884791529>,
  read 2026-12-20.
- Thin: no shipping window manager surveyed keeps a per-tag order, so this
  is new design. Tripwire: if, by the M3 close, no workflow has used a
  window on two tags of one output, the simpler model below is proposed
  again.

## Alternatives

**One tag per window, a pull record and a sticky flag.** Every case seen
in the owner's configs works with it, the types are simpler, and xmonad
users know it. It loses because a window on two tags of the same output
could not keep a different place on each, which the owner's design wants.

**A single order per output, with tags as filters.** It keeps one list to
reason about. It loses for the same reason: moving a window on one tag
would move it on every other tag that shows it.

## Consequences

- The model's types and its persisted codec carry one order per tag.
- Properties must show that an operation on one tag's order leaves every
  other tag's order unchanged.
- The model's codec freezes in M2, so this decision is cheap to change
  only until then.
