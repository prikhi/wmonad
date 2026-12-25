# 38. No log source gets a share of the ring

## Status

Accepted

## Context

`docs/architecture.md` section 4.7 bounds every log queue: the WM's batches
and its 4096-record queue, the hub's ring of 10,000 records or 4 MiB, and
each sink's queue of 8192 records or 4 MiB. Each drops its oldest records
on overflow. It never says what the log owes when one source floods. So
each new source raised the question again: the WM's records (#34), then
its stderr (#229), and log followers (#36) are next. Each time, the
answer proposed was a share of the ring for one source.

The owner pointed back at the design each time. On #34: "we wanted that to
drop away on its own because WMonad.Log is the actual debug log pathway",
and the owner asked to follow the research behind the architecture.

In session on 2026-12-24, on one rule for all sources, the owner said:
"new short adr sounds fine".

The research behind section 9 gave each record a size cap, "msg <= 4 KiB,
truncated with a marker" (research topic 31, section 6), with no source
or reason. The architecture and the code never took it up, so a record of
any source can be any size today. The owner: "we could bump the 4kb cap if
it was chosen arbitrarily now that we have more data". On a cap of 16 KiB,
the cap of a WM batch: "ok sgtm".

A review then found that a flood also pushes the older session files out,
and that the hub filters nothing. The owner, on keeping no protection
against a flood with that cost stated: "sgtm". On the stderr reader
applying the live filter itself: "ok".

## Decision

**No source gets a share.** Every record shares the ring and the sink
queues, which drop their oldest records. Nothing reserves room for one
process or one target.

**A source that obeys a filter is bounded where it listens.** The WM
filters before it encodes, so the flood guard lowers the filter the WM is
sent (architecture section 9, #501). The hub filters nothing, so the reader of
the WM's output applies the live filter itself, as the tracing layer does
for the compositor's own records: `wmonad msg log-level wm.stderr=off`
mutes the WM's stdout and stderr, which share one pipe.

**A source that obeys no filter is read whole.** The WM's stdout and
stderr go in one record per line, with no rate and no budget of their
own. Drop-oldest keeps the newest lines, so a crash's last words land
even after a flood.

**One size cap for every record's message**, in the hub: 16 KiB, the cap
that the WM's runtime holds each log batch to. A longer message is cut at
a character boundary, and the record says how many bytes it had.

## Evidence

All measured on 2026-12-24 on the owner's desktop, in `nix develop` (GHC
9.12.4, Rust release builds, 32 hardware threads).

- What GHC prints at a WM's death: small programs built with `ghc -O0
  -rtsopts`, run with stderr to a file, counted with `wc -l` and `wc -c`
  (stack overflow under `+RTS -K1m`, heap exhaustion under `+RTS -M64m`,
  `-xc` from a `-prof -fprof-auto` build). Uncaught `throwIO`: 7 lines.
  Stack overflow: 2 lines. Heap exhaustion: 3 lines. `+RTS -xc`: 24
  lines, 1,012 bytes. The `error` with the `show` of a 1,000-entry map: 7
  lines, one of 31,807 bytes. A line from `show` grows with the value, so
  no cap keeps every such line whole. 16 KiB keeps the exception's type
  and the start of the value.
- A flood: a GHC program built `-O1 -threaded` wrote 2,000,000 lines of
  66 bytes with `traceIO`. A Rust reader split them with
  `BufRead::read_until` and a 64 KiB buffer, at 648,318 lines a second
  over the whole run. That fills the 10,000-record ring in about 16 ms.
- The compositor's own records at `info`: none per window or per cycle,
  3 per WM start, 4 per output plugged and unplugged. They were counted
  by level and message in a headless compositor's ring, in one run
  through three WM starts and one through 2,500 output plugs and unplugs.
- The slowest sink, the session file on disk, wrote 510,239 records a
  second at 80 bytes a line, 40.8 MB a second. A scratch program recorded
  lines through the hub into a `JsonlSink` in chunks its queue holds
  whole, flushed after each chunk, and timed the whole run. The
  session files keep 5 of 20 MiB (`ROTATE_BYTES` and `KEEP_FILES` in
  `crates/wmonad-comp/src/log/jsonl.rs`), so a flood rotates every older
  file out in about 3 s. With the ring's 16 ms, this is the cost the
  decision takes: a flood pushes out the older records and the older
  session files.
- The event loop's cost: a reader with no rate takes the hub's lock for
  each line. `cargo bench -p wmonad-comp --bench log_path -- hub_record`
  at 8a9fa78, with divan, times 100,000 single records each way, in two
  runs. Beside a thread
  recording about 650,000 lines a second, the median was 0.85 µs and the
  slowest 145 to 168 µs. Alone, they were 0.41 to 0.45 µs and 14 µs. A frame
  at 144 Hz is 6.9 ms. A scratch program timing 200,000 calls at the same
  rate gave a 99th percentile of 1.2 µs and at most 4 calls over 100 µs
  per run, in three runs.
- journald cuts a stream's line at 48K (`LineMax`, journald.conf(5),
  <https://www.freedesktop.org/software/systemd/man/latest/journald.conf.html>,
  read 2026-12-20 in the research).

## Alternatives

**A share per source at the reader** (#229's first plan): a token bucket
for stderr, a reserve of the ring for the compositor, and a tail to put
back what the bucket dropped. It keeps the compositor's records through a
stderr flood. It loses on three counts. It adds three mechanisms for the
one channel nobody vets. Its reserve is a number the measurements could
not set, since the compositor makes almost no records at `info`. Its
tail exists only to undo the bucket.

**A ring per source.** No source can push another out, with no rates to
set. It loses because `wmonad log` must then merge rings, each ring needs
a size of its own, and the design has one hub.

**A hard count with no tail.** Simpler than the bucket, but it drops a
crash's last lines, the reason to read stderr at all.

**The research's 4 KiB cap.** It came with no reason, and it cuts the
measured crash line at an eighth. **journald's 48K** keeps that line
whole, but a record of 48K is more than a hundred average records of the
ring's bytes. 16 KiB adds no new number.

## Consequences

The reader of #229 takes the WM's stdout and stderr into the hub with no
budget. The follower queues of #36 take the same rule. A flood of either
can empty the ring of older records and rotate the older session files
out, and the docs say so: `WMonad.Log` is the durable path, and stdout
and stderr are best effort. A new
source that floods gets a filter at its source, or nothing. The cap covers
a record's message only. A WM record's fields are bounded by the WM's
batch cap, which the compositor does not enforce (#34), and the ring
counts their bytes against its own cap.

## Amendments

- 2026-12-24: the lock-wait measurement names the commit it ran at, since
  the benchmarks moved to tango-bench, which cannot time one call per
  sample (ADR 0039, #530).
- 2026-12-24: Consequences says the cap covers the message only, and what
  bounds a WM record's fields (#538).
- 2026-12-25: the WM's stdout shares its stderr's pipe and records, as
  #523 built it from the #229 plan the owner approved.
