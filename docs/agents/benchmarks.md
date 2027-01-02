# Benchmarks, coverage and the pull request report

Read this before you write or change a benchmark, or read CI's report on
a pull request.

Coverage and benchmarks are measured, and neither is a target: a number
is a signal for the reviewer, and nobody reshapes code to move it. A
target, if one is ever set, comes after the numbers have been watched
for a while.

- Every hot path has a benchmark: a manage cycle, layouts over many
  windows, codec encode and decode, and the log path.
- A benchmark that cannot run fails the run.
- Bench code follows `testing.md`, "Rules", as test code does: its shared
  test support, its hints and its caller-tracking helpers.

- Coverage: hpc for Haskell and `cargo llvm-cov` for Rust, with the
  change against `master` reported on each pull request. `just coverage`
  measures it, and `just coverage-compare BASE` shows the totals of
  `BASE` and of the branch. For each language it then lists the lines
  whose coverage differs: those the diff adds or changes that no test
  reaches, and those outside the diff covered on one side only. A total
  can still move with no line listed, since each language's section
  counts a line in its own way and says how.
- Benchmarks: a manage cycle is the compositor sending a batch of events
  and the WM answering with commands. Use `tasty-bench` in Haskell and `tango-bench` in Rust, with
  the change against `master` reported on each pull request. `just bench`
  runs every benchmark, and `just bench-compare BASE` compares them with
  those of `BASE`.
- The report: on each pull request that changes code or its build, CI's
  `report` job writes `just pr-report` against the base. It posts it as
  one comment, which each push updates, and on a fork's pull request it
  shows it only in the job summary. Nothing in it fails CI. When to read
  it: `commits-and-prs.md`, "The owner's agents".
- Noise: each benchmark comparison first compares the base with itself,
  on the same machine. A change no larger than that noise is no change.
- So that a benchmark that cannot run fails the run: in Haskell, a `testCase`
  before the benchmarks in the same `defaultMain` checks what they measure.
  In Rust, check the setup and each measured call that can fail through the
  assertion library (`testing.md`, "Rules"). Make the hint of a measured call before the
  measuring starts, so the call allocates nothing for it. A tango bench
  binary cannot run under the test runner: a Rust bench target sets `test =
  false` in its `Cargo.toml`, and the Rust flake check runs each benchmark
  once.
- tango may build a benchmark more than once. Make its state inside the
  function that `benchmark_fn` takes, and stop any thread it starts when
  that state is dropped.
