# 0039. Benchmarks are compared in paired rounds

## Status

Proposed

## Context

`docs/agents/testing.md`, "Measuring", wants each pull request to show
how it changes the hot-path benchmarks against `master`. One run of
each side does not show it. On the owner's machine, two runs of the
codec benchmark on master differed by 30% to 100%. Two runs of one
binary, back to back, differed by up to 50% on every benchmark at once
(Evidence). A comparison has to cancel what the machine does between
runs.

The owner set the method: "shouldn't the benchmark be like A->B->A->B
or something". Both sides' binaries are built first. Then they run in
rounds in the order A B B A, and each round gives B's time over A's for
each benchmark. Each round also runs A against A, and the spread of
those ratios is the noise floor on that machine at that time. A change
counts only when B's ratio sits outside that floor in most rounds. This
record decides what runs the rounds and what reads the times.

## Decision

`xtask bench-compare BASE` builds the benchmark binaries of `BASE`, in
a scratch worktree with its own target folder, and of the working tree.
Then it runs both in rounds of the order A B B A, with A run once more
against itself in each round. Each Rust run is a divan binary with a
small `--sample-count`, and the command reads the median column of
divan's table. Each Haskell run is `wmonad-bench` with `--csv`. For each
benchmark it prints the median of the rounds' B/A ratios, their spread,
the A/A spread, and whether the change is real. It fails only when it
cannot run, never on a slower benchmark.

The benchmarks stay on divan and tasty-bench. `xtask` gets a third
kind of command, next to the code generator and the repository checks:
the measuring commands.

## Evidence

- Two runs of the codec benchmark on master, one A/B pair apart, on a
  loaded machine: medians 30% to 100% apart (`cargo bench -p
  wmonad-proto --bench codec`, twice, 2026-12-24).
- Six runs of one codec binary, back to back, `--sample-count 20`, took
  10 ms each. Runs 3 and 6 were 30% to 55% slower on all eight
  benchmarks at once, and the other four within 3% (2026-12-24). A
  shift that hits every benchmark of a run cancels in a ratio taken
  within one round.
- divan 0.1.21 writes only its table: no JSON, CSV or serde code in its
  sources, and `--format` takes only `terse`, for `--list`
  (`divan-0.1.21/src/cli.rs:39`, read 2026-12-24).
- tasty-bench writes `--csv FILE`, and a later run compares itself with
  that file through `--baseline FILE`: one side runs after the other
  (<https://github.com/Bodigrim/tasty-bench>, "Comparison against
  baseline", read 2026-12-24).
- tango-bench measures a base and a candidate binary together, paired.
  Each benchmark is written for its own `benchmark_fn`,
  `tango_benchmarks!` and `tango_main!`, and it is a Rust crate
  (<https://github.com/bazhenov/tango>, README quickstart, read
  2026-12-24).
- Thin evidence: the A/A floor on GitHub's shared runners is not
  measured yet. Box 3 of #16 measures it before the report trusts it.

## Alternatives

**Use a tool as it is.** tango-bench already pairs runs, more finely
than rounds do. It loses: each divan benchmark is rewritten for its
macros, it has no A-against-A floor, and the Haskell benchmarks stay
outside it, so the two codecs would be measured two ways. criterion
with `--save-baseline` and critcmp, hyperfine, and tasty-bench's
`--baseline` run one side after the other, which is what the evidence
shows fails. Hosted services (bencher.dev, CodSpeed) compare against a
history kept elsewhere.

**Move the Rust benchmarks to criterion**, which writes its estimates as
JSON, so nothing parses a table. It loses: criterion's runs are seconds
long by design, and paired rounds need many short ones. The table's
median column is one number per row.

**A shell script in the justfile.** It loses: the ratios, the floor and
the table parsing would have no tests and no mutation run, which xtask
code gets.

**Count instructions** (gungraun, valgrind) instead of timing. It needs
no rounds, but measures Rust only, needs each benchmark rewritten, and
valgrind in the Nix sandbox is not known to work. It may come later as
a second Rust signal.

## Consequences

- The comparison is one command that box 3's CI job runs, and anyone
  can run locally.
- A divan release that changes its table breaks the parser. The parser's
  tests hold real divan output, so a version bump that changes it fails
  them.
- A new benchmark needs no edit to the command: it reads every row.
- `docs/architecture.md` lists xtask's measuring commands.
