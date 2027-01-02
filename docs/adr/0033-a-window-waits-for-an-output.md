# 33. A window waits for an output

## Status

Accepted

## Context

A window can open while no output is connected: at the start of a
session, and, once the unplug policy of issue #91 handles outputs going
away, after a KVM switch takes every output away. The core has no event
for an output going away yet. The core then has
no tag to put it on, and it dropped the window: the model never learned
of it, and nothing logged that (issue #331). ADR 0027 stores a window as
its home output and its spots, and that shape has no room for a window
with no output.

Not contentious: the owner ruled in session on 2026-12-22. On whether
such a window is held or dropped: "surely should wait for the first
output so nothing gets lost, esp when kvm switch causes all outputs to
disappear?"

Shown a stored window that is placed or waiting, beside other shapes,
the owner answered "b, make the illegal state irrepresentable".

## Decision

A stored window is placed or waiting, and never both. A placed window
holds what ADR 0027 decided: its home output and its spots there. A
waiting window holds a sequence number, as ADR 0028 defines one: the
waiting window with the lowest opened first. A window that floated
before a restart that found no output for it also holds where it floats,
so it floats again where it lands (`docs/architecture.md` section 4.4).

The stored shape is in `docs/architecture.md` section 5.2: a `Window`
holds its props and a `Placement`, which is `Placed` with a `Home` (the
output and the spots) or `Waiting` with its number and its float.

A window that opens while no output shows a tag waits. When an output
connects, each waiting window lands as a new window does, by the config's
landing and arrival (ADR 0015). The one that opened first lands first, on
the tags the focused output shows then.

A waiting window is on no tag. It is in no group of the model's index,
and `tagsOf` gives it none. A toggle of a tag refuses it, and a close on
one tag does not find it there. A move to a tag of a connected output gives it
a place, as a move does for a placed window. Closing it takes it out of
the model.

## Evidence

- The owner's rulings above, in session on 2026-12-22, recorded on #331.
- `CoreTest` opens two windows before any output, then connects one: the
  windows wait, and land on its first tag in the order they opened.
  Run against the code before this change, that test found no window
  (`expected: [WindowId 1,WindowId 2]`, `but got: []`). A second test
  lands them by a config's own landing and arrival, and a property holds
  that no window waits once an output is connected. `ModelTest`
  covers the move, the toggle, the close on one tag and the close of a
  waiting window. Run with `just test-hs`, 2026-12-22.
- The compositor promises that a closed window's name never goes to a
  new window, and nothing more about the order of names
  (`WMonad.Core.Model.Window`). So the order of the ids is not the order
  windows opened, and the waiting order needs its own number.

## Alternatives

**Drop the window, and log the drop.** No new stored shape. It loses
because the owner ruled that nothing gets lost, and after a KVM switch
every window that opens meanwhile would be gone.

**A second map in the model for the waiting windows.** The placed windows
keep ADR 0027's type unchanged. It loses because a window could then be in
both maps, a state the reads would have to choose from. The owner asked
that the illegal state be impossible to store.

**`Maybe Home` in place of `Placement`.** It is the same shape, with no
new type. It loses on the waiting order, which `Nothing` cannot carry,
and on the name: `Waiting` says what the window does.

**Order waiting windows by id.** No sequence number to store. It loses
because the compositor promises no order of ids (Evidence).

## Consequences

- The window codec of issue #71 stores the placement, with a placed or a
  waiting case.
- The unplug policy of issue #91 decides what happens to placed windows
  when their output goes away, and whether one waits when the last output
  goes.
- A log record of a window that cannot be placed, and of a duplicate
  window id, waits for the core's log records (issue #33).

## Amendments

- 2027-01-01: a waiting window keeps where it floats, so a float that a
  restart finds no output for floats again where it lands (#PR-NUMBER).
