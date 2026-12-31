# 0039. Benchmarks are compared by their tools' own comparisons

## Status

Accepted

## Context

`docs/agents/benchmarks.md` wants each pull request to show
how it changes the hot-path benchmarks against `master`. One run of
each side does not show it. On the owner's machine, two runs of the
codec benchmark on master differed by 30% to 100%. Two runs of one
binary, back to back, differed by up to 50% on every benchmark at once
(Evidence). A comparison has to cancel what the machine does between
runs.

The owner first asked for runs in alternating rounds ("shouldn't the
benchmark be like A->B->A->B or something"). He then ruled that the
tools as they are come first: "just use the tooling available to us for
now, optimize it or extend or custom solutions when we don't have a
deluge of milestones that need work". He accepted this plan ("sgtm"),
and ruled on how the Rust benchmarks still run once ("sure", Decision).
This record decides which tools compare, and what a recipe adds around
them.

## Decision

**Rust: tango-bench.** The Rust benchmarks move from divan to
tango-bench. Its `compare` command runs the branch's benchmark binary
against the base's binary, and pairs each sample of one with a sample
of the other. A shift of the machine then hits both sides of a pair.

**Haskell: tasty-bench's baseline.** The Haskell benchmarks stay on
tasty-bench. The base's run writes `--csv FILE`, and the branch's run
reads it with `--baseline FILE` and marks each row faster, slower or
the same. The two sides run one after the other, so this comparison
is weaker than tango's (Consequences).

**`just bench-compare BASE`** checks `BASE` out in a scratch worktree
and builds its benchmarks there, with a build folder of its own that
stays between runs. Then it runs each tool's comparison: tango's
`compare` for each Rust bench target, and the Haskell benchmark with
`--csv` on the base and `--baseline` on the branch. Before those, it
runs the same comparisons of the base against itself, which show the
noise of the machine they run on. It adds no
statistics and no rounds of its own, and it prints the tools' tables
as they are. It fails only when a side cannot build or run, never on a
slower benchmark.

**A benchmark that cannot run fails the build.** The Haskell benchmark
runs once after the package's tests in its Nix build, with
`--stdev Infinity`, so each case runs once. tango benchmarks cannot run
under nextest (Evidence), so each Rust bench target sets `test =
false`, and the Rust flake check runs each bench binary once with
`solo -s 1` after the tests.

## Evidence

- Two runs of the codec benchmark on master, one A/B pair apart, on a
  loaded machine: medians 30% to 100% apart (`cargo bench -p
  wmonad-proto --bench codec`, twice, 2026-12-24).
- Six runs of one codec binary, back to back, `--sample-count 20`, took
  10 ms each. Runs 3 and 6 were 30% to 55% slower on all eight
  benchmarks at once, and the other four within 3% (2026-12-24).
- divan 0.1.21 writes only its table: no JSON, CSV or serde code in its
  sources, `--format` takes only `terse`, for `--list`
  (`divan-0.1.21/src/cli.rs:39`), and its results type is private to
  the crate (`src/stats/mod.rs:14`). Comparing divan runs means parsing
  a table meant for people.
- tango-bench 0.9.0: `compare BASE-BINARY` pairs the two binaries'
  samples. `--noise-threshold` sets the change it calls noise, and `-d
  DIR` dumps the raw samples as CSV
  (<https://github.com/bazhenov/tango>, README, "Runner arguments",
  read 2026-12-24).
- tango-bench spike, a scratch crate with two benchmarks (2026-12-24):
  - Under `cargo test`, the bench binary only lists its benchmarks: a
    benchmark whose setup panics still passes.
  - nextest refuses it: "error: unexpected argument '--list' found",
    exit 104.
  - `solo -s 1` runs each benchmark once, in 38 ms for both, and exits
    101 when a setup panics.
  - Five release-build compares of a binary against a copy of itself:
    the 223 ns benchmark within 1% four times, and once +24.9% not
    marked as a change. The 0.7 ns one was marked a change at 1.0% and
    1.6%.
- `just bench-compare` of the branch against its own previous commit,
  whose benchmark code is the same, while another build ran on the
  machine (2026-12-24): tango marked 8 of the 16 Rust rows as changed,
  from -13.9% to +4.8%, and tasty-bench marked all 8 Haskell rows the
  same. tango's own threshold is below this machine's noise: its
  `--noise-threshold` defaults to 1% (`src/cli.rs:81-83`), and each
  benchmark runs for 100 ms (`src/cli.rs:216`). Its README says 0.5%.
- A tango binary compared against itself (`codec compare codec`,
  2026-12-24) marked 3 of its 8 rows, from -4.3% to +3.9%, and exited 1
  with no `Error:` line, as a slower benchmark does.
- tango-bench 0.9.0 exits 1 when a benchmark is slower and marked
  (`src/cli.rs:570-571`), and a failed run of its `main` exits 1 too,
  with an `Error:` line on stderr. Two spikes (2026-12-24): a base that
  is no tango binary gave exit 1 and an `Error:` line, and a benchmark
  whose setup panics gave "Error: Failed to estimate iterations
  (candidate)".
- tasty-bench: `--csv FILE`, then `--baseline FILE` on a later run
  (<https://github.com/Bodigrim/tasty-bench>, "Comparison against
  baseline", read 2026-12-24). On `wmonad-bench`, the two runs took
  1.5 s and marked all eight rows "same as baseline" (2026-12-24).
  It depends only on tasty ("How lightweight is it?").
- `wmonad-bench --stdev Infinity` runs its nine cases in 0.8 s
  (2026-12-24).

## Alternatives

**No comparison: one run of each side, read side by side.** It needs
nothing new. It loses on the evidence: two runs of master alone differ
by 30% to 100% on this machine, more than most changes a pull request
makes.

**Rounds of our own** (the first plan): an xtask command runs both
sides' binaries in rounds of A B B A, takes each round's ratios, and
measures an A-against-A noise floor. It loses to the owner's ruling:
tango already pairs, more finely than rounds do. It may come back if
the tools' comparisons prove too noisy on CI.

**Stay on divan and parse its table.** Nothing to port, but the parser
breaks on any divan release that changes the table, and divan has no
comparison of its own.

**criterion** for Rust, with `--save-baseline` and critcmp, or for
Haskell. Both sides run one after the other, which the evidence shows
fails on this machine. Haskell's criterion has no comparison mode
(its README has no baseline), and tasty-bench is a drop-in for its API.

**Count instructions** (gungraun, valgrind) instead of timing. It needs
no pairing, but measures Rust only, needs each benchmark rewritten,
and valgrind in the Nix sandbox is not known to work.

**Hosted services** (bencher.dev, CodSpeed) compare against a history
kept elsewhere.

## Consequences

- The Rust benchmarks are written with tango's `benchmark_fn`,
  `tango_benchmarks!` and `tango_main!` macros.
- The Haskell comparison runs one side after the other. A machine shift
  between the two runs shows as a change on every row at once. tasty-bench
  marks a row slower only outside twice its spread, which hides small
  changes. If the Haskell rows prove too noisy to read, rounds of our
  own come back for Haskell first.
- Box 3 of #16 runs `just pr-report` on each pull request, in a CI job
  beside `check`. No branch rule requires the job, and it never fails
  the run. It posts its tables as one comment, which each push updates
  (the owner: "sure"). The owner's agents read that comment before they arm
  auto-merge, so the report is acted on, not only kept ("do you want it
  as something to act on? if so, do what you need to do to make that
  so").
- The noise threshold the report names is that of each run:
  `bench-compare` first compares BASE with itself, through the same two
  tools, on the same machine. A change no larger than that noise is no
  change.
- tango exits 1 for a slower benchmark and for a failure alike. The
  recipe tells them apart by the `Error:` line a failure prints, says
  when a benchmark is slower and goes on, and ends the run on a failure.
- tango runs both sides' processes at once. Each side of the flood
  benchmark starts its own flooding thread, so each of its rows runs
  beside two floods, not one.
- A new benchmark needs no edit to the recipe: tango and tasty-bench
  read every benchmark in their binaries.
- tango has no counters of bytes or items, and picks how many calls go
  in a sample itself. The two benchmarks of a record beside a stderr
  flood now time ordinary samples. ADR 0038's slowest single call names
  the commit it was measured at, with divan (the owner's ruling:
  "sure").
- A tango binary run with no command only lists its benchmarks, so `just
  bench` runs each one's `solo`.

## Amendments

- 2026-12-24: added the pull-request report: the noise pass of the base
  against itself, the never-required CI job, and the report read before
  auto-merge. Corrected tango's default threshold to 1%, from its code
  (#16).
- 2026-12-31: the Context cites `docs/agents/benchmarks.md`, where the
  "Measuring" section of `docs/agents/testing.md` moved (this pull
  request).
