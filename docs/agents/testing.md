# Testing

Read this before you write, fix or speed up a test or a benchmark. Paths and
tools here are the design. Where the code differs, the code and `just` are the
truth.

## Kinds of test

| Kind                                                         | Runs           |
| ------------------------------------------------------------ | -------------- |
| types and lints                                              | every commit   |
| properties and goldens of typed values for the pure model and layouts | pre-push, CI |
| law tests over every layout, extension and codec             | CI             |
| the model's update loop against a small reference model, and recorded event traces | CI, long runs nightly |
| protocol round trips and the shared vector files, from both sides | pre-push, CI   |
| compositor policy unit tests and proptest                    | pre-push, CI   |
| the examples in Rust doc comments, `compile_fail` ones included | pre-push, CI |
| the real compositor with a fake WM and test clients in one process | CI             |
| the compositor binary nested on Xvfb and on its own headless compositor, with Mesa's software renderer, a fake WM and a test client | CI |
| the M0 demo with the real front door, the example config and foot, in its own Nix check (`wmonad-demo-m0`) | CI |
| pixel goldens from the CPU renderer at scale 1 and 2         | CI             |
| fakes of logind, libseat, journald and the display manager, with wmonad's calls asserted | CI |

There are no VM tests. GPU, NVIDIA, login, lock, suspend and VR checks are
the owner's manual checklist on their machine (`milestones.md`, "Dogfooding").

## Rules

- A bug fix ships a test that fails without the fix. Run it against the code
  before your fix, and see it fail for the right reason. Paste that failure into
  your report and the pull request. Red before green is how a reviewer knows a
  fix or a test is real, not just reported.
- Every test asserts something about behavior. Before you call a new
  test done, break the code it covers and watch the test fail. A test that
  cannot fail proves nothing. Mutation testing exists to find such tests.
- `xtask mutate-configs` turns off each lint setting in turn and runs
  `checks/test-checks`, and cargo-mutants mutates `xtask`, `check-engine`,
  `check-engine-test-support` and `test-assert`. Check-fast and CI on a
  pull request mutate the lines of those crates that a branch changes
  against `master`. Check-fast runs `checks/test-checks` and `mutate-configs`
  only when the branch changes a lint setting, `checks/`, the toolchain or
  the code that makes the mutants.
  CI on a pull request runs `mutate-configs` on the same condition, which
  `xtask lint-settings-changed` decides. CI on `master` runs every mutant
  of both.
  Each mutant reported as missed needs a test that kills it.
- `mutate-configs` drops a whole setting, never one alternative of a
  regex inside it. Give each alternative of a regex in a lint setting its
  own case in `checks/test-checks`. Losing any one of them then turns a
  case red.
- Each negative test has a positive control beside it: the same setup
  where the check must pass.
- Flaky is failing: a test that passes only on retry counts as failing.
  Do not add retries, sleeps or skips. File a `friction` issue with the seed.
- To catch a flake, rerun the one test in a loop until it fails. Before
  the loop, run it once and see that exactly one test ran. libtest's
  `--exact` takes the whole path of a test, its modules included
  (`hub::waits_x`): a name that matches no test runs nothing and exits 0.
- No sleeps and no wall clock in tests: use the fake clock and the seeded
  generator.
- A test with Wayland clients of its own waits for the compositor in two
  steps. First a Wayland round trip, so the compositor has read the
  client's requests. Then the control socket's `settled`, so the WM has
  answered the events they caused. A client in another process, such as a
  real terminal, gets no round trip from the test: turn the compositor's
  loop until it holds that client's window, then ask `settled`. A test
  that cannot wait either way goes to the owner, since a Wayland global of
  its own would be its fix.
- Some tests wait on something that can hang: a child process, a socket, the
  compositor fixture. Such a test has a timeout. The CI job's
  own limit covers the rest. Never raise a timeout to make a test pass.
  - Rust: start the test's name with `waits_`. One override in
    `.config/nextest.toml` ends every such test after 30 seconds.
  - Haskell: set a tasty timeout on that test alone. Never set a global
    `--timeout`.
- Generators build values through the smart constructors, never the raw
  constructors.
- Goldens and assertions compare typed values, not rendered text: the model, the
  commands, the wire frames. Compare text in two cases only. One is text
  that is what the test checks, such as a formatter's or a generator's
  output. The other is a snapshot format that the tests own to show a whole
  state in one diff, such as the compositor's state snapshot. To check an
  error, assert the fragment that matters, not the whole message.
- Take a value apart, or check a property of it, through the assertion
  library: `Test.Assert` in Haskell (`haskell/wmonad/test-assert/`) and
  the `test-assert` crate in Rust. Each README lists its assertions. Do
  not write by hand what one of them covers: a `case` that ends in
  `assertFailure`, `assertBool` over `isJust`, `assert!(matches!(..))`,
  or `unwrap` on the result of the function the test is about. `unwrap`
  on a value the test only sets up is fine.
- A hint names the value, such as "the parsed reply". The failure then
  reads `<hint>: Got <value>, Expected <what>` at the line of the test.
  A hint is a string literal, and the compiler refuses a bad one. A text
  that only the running test knows goes through `withDetail` (Rust:
  `Hint::with`).
- Every function that can fail an assertion carries `HasCallStack`
  (Rust: `#[track_caller]`), a test's own helper included, so that a
  failure names the line of the test. In Rust a closure and a function
  pointer lose the caller: write the helper as a function.
- Test support is shared, as code reuse requires (`rust.md`, `haskell.md`).
  A helper of a general shape lives in its language's shared test-support
  code and is reused, never written again in one test module. General shapes include a scripted source of bytes or
  events, a fake peer or server, and a fixture tree or repository. Process
  runners and log captures are general too. Look there before you write a helper. A helper
  about one module's own logic stays in that module's tests.
- The compositor's shared Rust test support is the `wmonad-test-support`
  crate, a dev-dependency. Integration tests (`tests/`) use all of it. A
  unit test inside `wmonad-comp` sees a second copy of that crate's types.
  It may use only a helper that takes and returns no type of the crate
  under test, such as one that makes a folder.
  The `test-assert` crate depends on no wmonad crate, so unit tests use
  it too.
- The checks' shared test support is the `check-engine-test-support`
  crate: the scripted runner, the scratch tree and a run of one entry.
  xtask's `tests/support` adds only what xtask's own tests share.
- A test of `wmonad-comp` or `wmonad-compositor` starts a fake WM only
  from `wmonad-test-support`'s `FakeWmProgram::command`. A fake that a
  compositor binary starts comes from `FakeWmProgram::command_under_child`,
  and the test starts that compositor through `Binary`. The kernel kills
  a fake when the thread that started it ends. It kills `Binary`'s
  compositor, with its fakes, when the test's thread that started it ends.
  Start a `command` fake from the test's own thread or the event loop's,
  and `Binary` from the test's own thread.
- Tests read logs and diagnostics as typed records through the shared
  capture, never by parsing rendered output.
- A test that can time out reports how far it got. It records its progress,
  such as bytes moved or steps reached. It fails at its own deadline,
  before the harness timeout, with that progress in the message. That
  deadline is the one use of the real clock a test may make.
- Update goldens and snapshots only through their review command
  (`cargo insta review`, the tasty golden accept flag), and read the diff
  before you commit it.
- Never commit a real trace, log or screenshot from the owner's sessions, and
  never paste one into an issue, pull request or commit. Test data comes
  from mocks, synthetic traces or the scripted test environment, and
  every committed trace says `source: synthetic` in its header.

## Time budgets

- `checks/test-budgets.toml` gives each tier a time budget.
  `just check-fast`, `just test-rust` and `just test-hs` fail when a run
  takes more than 150% of it. Fix the slow tests, or move them to a later
  tier. Raise a budget only in a pull request that says why.
- A property sets at most `max-cases` cases in its source
  (`xtask check property-caps`). Raise the count for a long run from outside:
  `PROPTEST_CASES` or `--hedgehog-tests`.
- CI caches the Nix store in the GitHub Actions cache, which holds 10 GB.
  Only master saves it, once per commit, and keeps only its newest.
  An eviction or cache-size error in a CI log is the signal to file an
  `A-ci` issue for a hosted cache such as cachix.

## Measuring

Coverage and benchmarks are measured, and neither is a target: a number
is a signal for the reviewer, and nobody reshapes code to move it. A
target, if one is ever set, comes after the numbers have been watched for
a while.

- Coverage: hpc for Haskell and `cargo llvm-cov` for Rust, with the
  change against `master` reported on each pull request. `just coverage`
  measures it, and `just coverage-compare BASE` shows the totals of
  `BASE` and of the branch.
- Benchmarks: every hot path has one. The hot paths are a manage cycle, layouts
  over many windows, codec encode and decode, and the log path. A manage cycle
  is the compositor sending a batch of events and the WM answering with
  commands. Use `tasty-bench` in Haskell and `tango-bench` in Rust, with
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
- A benchmark that cannot run fails the run. In Haskell, a `testCase`
  before the benchmarks in the same `defaultMain` checks what they measure.
  In Rust, check the setup and each measured call that can fail through the
  assertion library (above). Make the hint of a measured call before the
  measuring starts, so the call allocates nothing for it. A tango bench
  binary cannot run under the test runner: a Rust bench target sets `test =
  false` in its `Cargo.toml`, and the Rust flake check runs each benchmark
  once.
- tango may build a benchmark more than once. Make its state inside the
  function that `benchmark_fn` takes, and stop any thread it starts when
  that state is dropped.

## Turning a bug into a test

1. Find the cause. If the owner hands you a trace from their session,
   read it on their machine with the replay tool and `wmonad log --event
   N` (`logging.md`). It never leaves their machine.
2. Reproduce it synthetically: a model scenario, or a scripted session in
   the headless compositor with stand-in windows (made-up titles and
   classes), recorded with `source: synthetic`.
3. Shrink it with the replay tool's shrinker.
4. Commit it under `test/traces/` with its expected commands as a golden.
5. Run it against the code before your fix and confirm it fails.
