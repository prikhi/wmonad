# 0040. The manage-cycle deadlines rest on a measured cycle

## Status

Accepted

## Context

`docs/architecture.md` sets the manage cycle's deadlines. After a soft
100 ms, the compositor lays the cycle out itself. After a hard 2 s, or
three soft misses in 10 s, it ends the WM. It calls them "starting
points, to be measured". The 100 ms came from river, where it bounds a
client's configure acknowledgement, a different stage. river has no
deadline for its WM at all. ADR 0002 left the cost of a full cycle with
many windows unmeasured and named #149 as the spike.

A bound key holds input until the WM answers. So the soft deadline is
also the longest a slow WM can hold a key. #56 builds the deadlines in
code. This record gives it the numbers.

The owner accepted it in session on 2026-12-25, after the nested
measurement below: "yeah sure, can also analyze numbers you see and
determine if there is a problem instead of anchoring on 20ms number".

## Decision

The deadlines stay as `docs/architecture.md` sets them: a soft 100 ms, a
hard 2 s, and three soft misses in 10 s. With 100 windows and the stock
config, the slowest of 240000 measured cycles took 20 ms, on a crowded
machine with two capabilities. At the one capability the WM runs with,
the slowest took 11.4 ms. The soft deadline leaves a margin of five to
nine times that worst case.

Tripwires reopen this record. The first is a soft miss in a day of
nested use, which shows once #56 logs each miss. The second is a cycle
above 5 ms at the 99th percentile in `just cycle-times wire` on an idle
machine, the line of ADR 0002. The third is the nested measurement run
again before #56 closes, once #570 is fixed: its numbers are read for a
problem against these deadlines, with no fixed threshold.

## Evidence

Measured on an i9-13900K (32 threads), GHC 9.12.4, on master a4f7676
with the `CycleTimes` of this record's commit, by `just cycle-times core`
and `just cycle-times wire`, each with
`+RTS -s -RTS`. Each run times 10000 cycles, and each load ran three
times. The role is `haskell/wmonad/test/CycleTimes.hs`.

- `core` times the core's step and the encoding of its answer. The model
  holds 100 windows over the nine stock tags, and one output shows the
  first. Each cycle opens or closes one more window.
- `wire` times the runtime's `serve` over a socket, driven by the fake
  compositor of the test support in the same process. Over the wire every
  window lands on the shown tag, so all 100 are laid out each cycle: more
  work than `core`'s nine tags. The fake compositor's own decoding and
  checks count in the time.
- "busy 32" ran beside 64 busy loops on all 32 threads. "busy 4" pinned
  the program and 16 busy loops to 4 CPUs, a crowded small machine.
- The program is not a tasty-bench benchmark: tasty-bench gives no
  percentiles, and `wire` needs the fake compositor of the test support.

The range over the three runs of each load, one capability unless noted:

| Mode | Load | p50 | p99 | p99.9 | Max | Longest collection |
| ---- | ---- | --- | --- | ----- | --- | ------------------ |
| core | idle | 3.8–3.9 µs | 15 µs | 21 µs | 0.21 ms | 0.2 ms |
| core | busy 32 | 6.5–10.3 µs | 23–32 µs | 2.8–5.6 ms | 3.2–7.7 ms | 0.3–5.8 ms |
| core | busy 4 | 6.1 µs | 22 µs | 5.6 ms | 8.4–11.3 ms | 0.2–11.4 ms |
| wire | idle | 107–115 µs | 0.28–0.68 ms | 0.42–0.87 ms | 0.86–0.97 ms | 0.3 ms |
| wire | busy 32 | 215–217 µs | 2.9–3.0 ms | 3.1–4.1 ms | 3.1–5.9 ms | 0.4 ms |
| wire | busy 4 | 169–170 µs | 5.8–8.6 ms | 8.6–10.1 ms | 11.4 ms | 0.4 ms |
| wire, `-N2` | idle | 105–114 µs | 0.21–0.64 ms | 0.35–1.3 ms | 0.78–1.7 ms | 0.3 ms |
| wire, `-N2` | busy 4 | 176–181 µs | 5.9–11.4 ms | 8.7–16.8 ms | 11.5–20.1 ms | 8.4–11.3 ms |

- On busy 4, the slow cycles sit mostly near 5.6, 8.4 and 11.3 ms, whole
  multiples of the scheduler's time slice, with a few between them (7.6
  and 10.1 ms). A crowded machine's tail is time slices the program waits
  for, not work. The long collections
  are the same waits, taken during a collection.
- Idle, the median cycle through the wire takes about 0.11 ms, and the
  core's share of it is under 4 µs.
- `core` allocates 47 KB a cycle, with a peak heap of 110 KB. `wire`
  allocates 950 KB a cycle, both ends together, with a peak heap of
  250 KB. Collection took 2% to 5% of each run.
- With two capabilities, the idle median and p99 were no slower, but the
  idle p99.9 reached 1.3 ms and the slowest idle cycle 1.7 ms. On busy 4
  the parallel collector's pauses reached 11.3 ms and the slowest cycle
  20 ms. The WM's executable and the config build link the threaded
  runtime with no `-N`, so the WM runs with one capability.

The render phase of `docs/architecture.md`, a second round trip that
places windows after clients acknowledge their sizes, exists in no code
today. So it could not be measured or replaced. A placement flag in its
place would be a field of `SetGeometry`, such as "center in this
rectangle once the client acknowledges its size". It takes a schema
field in a minor version, the compositor's centering after the
acknowledgement, and the layout setting the flag. The cycle would keep
one round trip. The flag fixes the placement rule in the compositor,
though: a WM that wants another alignment, a gap or a rule per window
needs the round trip. The round trip's cost was not measured. A whole
idle cycle through the wire, about 0.11 ms, bounds it from above, plus
the wait for the clients' acknowledgements, which the flag does not
remove. Both phases of a cycle count against one soft deadline.

In a nested session the cycle took far longer than in the harness, and
the WM was not the slow side. Measured on the same machine on 2026-12-25,
master 4049374: the release compositor nested on X11, the stock WM, 40
foot terminals opened one every 0.3 s and closed, then 40 at once, the
compositor's `comp.wm.cycle` record at `debug`.

- With the NVIDIA driver, 79 of 83 round trips took 66.3 to 66.8 ms,
  four frames of the 60 Hz monitor. The other four took 33.2 to 65.3 ms.
- With Mesa's software renderer (#571), a round trip took 5 ms with no
  window and grew with the window count: median 50 ms, 99th percentile
  215 ms, slowest 296 ms (82 cycles).
- The WM ran under `strace` on the software renderer with 20
  terminals. It read each `ManageStart` within 0.2 ms of the cycle's
  start and wrote its answer 0.2 to 2.5 ms later. The compositor read
  that answer 11 to 87 ms after it was written: its own frames held the
  loop (#570).

## Alternatives

**Lower the soft deadline now, to 20 ms.** A stuck WM would then hold a
bound key for 20 ms instead of 100 ms. The slowest cycle at one
capability, 11.4 ms, still fits. It loses for now: the numbers come from
the stock config, not from a user's config, whose own code runs in each
cycle, and a crowded machine's tail grows in whole time slices. A
deadline that a heavy config misses swaps its layout for the fallback,
which is worse than a late answer. The first tripwire would reopen it
with a real config's numbers.

**No deadline, as river.** It is the simplest. It loses: a stuck WM
would then hold bound keys and every new window until its hard limit,
and the fallback layout exists for that case.

**Measure through the Rust compositor and a real WM process.** It times
the cycle as a user sees it, and the nested measurement above did it by
hand. `wire` already bounds the WM's cost from above, with both ends in
one process.

## Consequences

- #56 builds the deadlines with these values and logs each soft miss,
  which the first tripwire reads. It builds on #570's fix, so that the
  soft deadline times the WM and not the compositor's own frames.
- A user's config is the open question. One that sets `-N`, or does
  heavy work for each event, can be slower than these numbers.
- The render phase stays a design without code. Whoever builds it weighs
  it against the placement flag above.
- `just cycle-times` measures the cycle again when the core or the
  runtime changes.
