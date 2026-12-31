# 2. A separate WM process over a socket pair, and one front door

## Status

Accepted

## Context

wmonad's config is a Haskell program, as in xmonad. Reloading it with
mod+q must be quick, and a broken config must never cost the session or
its windows. A Wayland compositor owns every client connection, so it
cannot restart itself the way xmonad does.

Not contentious: it waited only on spike #149, whose result ADR 0040
records, and the owner accepted ADR 0040 in session. The M0 build and ADRs 0003,
0007, 0008, 0019, 0035 and 0040 rest on this decision, and nothing
contests it.

## Decision

The Rust compositor runs for the whole session. The window manager, which
is the user's compiled config, runs as a child process. The two talk over
a socket pair, which the WM gets as its standard input (ADR 0019). The
compositor restarts the WM on mod+q, on a crash or on a hang, and keeps
the WM's saved state across the restart.

The user runs one command, `wmonad`, the front door. It picks a config
build and then `execve`s the compositor, so the compositor keeps the
process ID that the session started (`docs/architecture.md`, section 2).

## Evidence

- GHC cannot start its runtime again inside a process once it has shut it
  down with `hs_exit()`. The FFI spec requires this, and GHC's user guide
  lists it among GHC's known gaps, citing GHC ticket 13693.
  <https://raw.githubusercontent.com/ghc/ghc/master/docs/users_guide/bugs.rst>,
  read 2026-12-20. So a Haskell config cannot be unloaded and loaded again
  inside a long-lived compositor process.
- An in-process interpreter needs GHC itself at run time. The `hint`
  package is "a huge subset of the GHC API wrapped in a simpler API".
  <https://hackage.haskell.org/package/hint>, read 2026-12-20.
- river already separates the compositor from the window manager: "river
  does not combine the compositor and window manager into one program."
  <https://raw.githubusercontent.com/riverwm/river/master/README.md>,
  read 2026-12-20.
- The cost of the split is small. A 64-byte round trip over a Unix socket
  pair between two processes took 3.1 µs at the median. The 99th
  percentile was 4.0 to 7.5 µs over two runs of 20,000 round trips. The
  test ran in Python on an i9-13900K with Linux 7.2. A manage cycle has a
  budget of 100 ms.
- The cost of a full cycle with many windows, measured by spike #149 in
  ADR 0040: "With 100 windows and the stock config, the slowest of
  240000 measured cycles took 20 ms, on a crowded machine with two
  capabilities. At the one capability the WM runs with, the slowest took
  11.4 ms. The soft deadline leaves a margin of five to nine times that
  worst case." And: "Idle, the median cycle through the wire takes about
  0.11 ms, and the core's share of it is under 4 µs."
- Tripwires: a soft deadline miss in a day of nested use, or a WM state
  above half the state cap. ADR 0040 names one more, "a cycle above 5 ms
  at the 99th percentile in `just cycle-times wire` on an idle machine,
  the line of ADR 0002". ADR 0040 reopens its deadlines on that one and
  on the soft miss.

## Alternatives

**Run the config inside the compositor process.** It needs no protocol and
no second process. It loses because GHC cannot reload a runtime in the
same process, so a config change would need a restart of the whole
session. A crash in config code would also take every window with it.

**Load the config with an interpreter such as `hint`.** It avoids a
compile step. It loses because the session would then need GHC at run
time, and a bad config still runs inside the process that holds the
windows.

**A front door that stays as the parent process.** It could watch the
compositor. It loses because it adds a process that can fail and has
nothing left to do once the compositor runs. With `execve` the
compositor keeps the process ID that the display manager started.

## Consequences

- A config bug can crash only the WM. The compositor restarts it, and
  windows survive.
- Every exchange between the two halves crosses a versioned protocol
  (ADR 0007, ADR 0012).
- The compositor carries a safety net of its own: reserved keys,
  deadlines and a fallback layout for when the WM does not answer.

## Amendments

- 2026-12-26: the tripwire names the one state cap. The WM saves one
  state with no per-window states, as the owner ruled on #49 ("one
  opaque-to-the-compositor state blob makes sense").
- 2026-12-30: accepted. ADR 0040's measured cycle replaces the thin
  evidence that waited on spike #149 (#726).
