# 8. Config generations with automatic rollback and no prompts

## Status

Accepted

## Context

mod+q rebuilds the config and restarts the WM (ADR 0002). A config that
builds can still crash, hang or misbehave once it runs. In xmonad a bad
build can cost the session. wmonad must make reload as quick as in
xmonad, and safe enough to use without thinking.

Not contentious: `docs/architecture.md` section 6 and issue #12 settle it. The
owner accepted keeping the last 10 generations in session ("last 10 seems
fine").

## Decision

Each successful build becomes an immutable, numbered generation. mod+q
switches to the new generation at once, with no prompt. A probation
period follows, 10 seconds by default and set in the config. A crash, a
failed hello or a hard deadline miss during probation rolls back to the
last good generation and restores the WM's saved state. A banner names
both generations. The last 10 generations are kept, and the last good one
is never deleted (`docs/architecture.md`, section 6).

At login the front door counts down a generation's tries before it
starts it, so a failure that kills the session still counts.

## Evidence

- systemd-boot counts boot attempts the same way: "The first number is the
  'tries left' counter encoding how many attempts to boot this entry shall
  still be made." <https://systemd.io/AUTOMATIC_BOOT_ASSESSMENT/>, read
  2026-12-20.
- NixOS keeps numbered system generations, with a rollback to the
  previous one: `nixos-rebuild switch --rollback`.
  <https://nixos.org/manual/nixos/stable/>, read 2026-12-20.
- Thin: no measurement backs the 10-second probation. Tripwire: a rollback
  that should have fired after 10 seconds, or a false rollback, while the
  owner uses the build.

## Alternatives

**Keep one previous binary, as xmonad does.** It is the least machinery,
and it already gives one step back. It loses because a crash at login, or
two bad builds in a row, leave nothing known to work. It also cannot show
which build is running.

**Ask the user before switching.** It gives the user the choice. It loses
because a prompt on every mod+q slows the edit, build and try loop that
reload exists for. A broken config may also be unable to draw the prompt.

## Consequences

- Reload is safe to use often, which suits the edit, mod+q, check loop.
- The front door owns a generation store with its own garbage collection.
- The WM's saved state needs a versioned codec, so a rollback can restore
  it.
