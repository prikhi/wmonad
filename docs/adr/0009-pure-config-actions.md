# 9. Pure config actions

## Status

Accepted

## Context

In xmonad, config actions run in `X`, which can do any IO. A slow or
blocking action stalls the whole window manager. A wmonad config must not
be able to stall the WM, and its decisions must replay exactly from a
recorded trace.

Not contentious: the owner ruled in session, on issue #151: "config stays pure",
with IO through declarative requests or extensions.

## Decision

Config actions are pure. `Act` has no IO. A config does IO only by
returning declarative requests, such as spawning a program, which the
compositor's supervisor runs. A result that a request produces comes back
later as an event. More IO reaches the WM through extensions, the way
xmonad-contrib extends xmonad, while the config itself stays pure
(`docs/agents/haskell.md`, "Design").

## Evidence

- A survey of the owner's xmonad config, 1,466 lines in four modules,
  found every IO use to be a fire-and-forget request or a job the
  compositor already owns: about 25 key-bound spawns, one autostart list,
  one shutdown hook, status bars fed through pipes, quit and restart. It
  found no reads of a command's output, no file access and no timers.
  <https://github.com/prikhi/wmonad/issues/151#issuecomment-7884787070>,
  read 2026-12-20.
- xmonad's `X` monad wraps IO, so any action can block the event loop:
  `newtype X a = X (ReaderT XConf (StateT XState IO) a)`.
  <https://raw.githubusercontent.com/xmonad/xmonad/master/src/XMonad/Core.hs>,
  read 2026-12-20.

## Alternatives

**An IO monad like xmonad's `X`, with rendering deferred.** Configs port
from xmonad with less change, and any IO works at once. It loses because
one blocking call stalls window management, and a trace could no longer
replay the WM's decisions.

**A raw IO escape that marks the action as not replayable.** It keeps an
exit for rare cases. It loses because every escape would be used, and the
WM's guarantees would hold only for configs that avoid them.

## Consequences

- An action that needs a command's output before it decides is written as
  a request plus an event handler. The config docs need an example of that
  pattern.
- The extension structure for IO is a design point for the Act EDSL work
  in M1.
- Replay and property tests can drive the whole config without IO.
