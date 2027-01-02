# 37. The checks run from one registry

## Status

Accepted

## Context

`xtask` holds 17 checks that refuse something, one module each under
`crates/xtask/src/checks/`. Each one is wired by hand in up to four
places: a subcommand in `main.rs`, a git hook in `flake.nix`, a line of
`_check-fast` in the `justfile`, and for some a flake check or a CI step.
Nothing keeps these places in step.

- A check's files are named twice: as a regular expression in its hook,
  and as git pathspecs plus a filter in its Rust code.
- `_check-fast` stops at the first line that fails, so a push shows the
  refusals of one check at a time.
- Each new check repeats the wiring. Two are planned: one against fake
  WMs built by hand in tests, and an ast-grep rule for Haskell helpers.

The owner asked for "a single architecture each check is built around,
with a single entry point" on 2026-12-23. On whether it should work
outside this repository: "not a requirement now - though we could design
w/ that in mind". Shown a registry and, as the other option, a test that
the four places agree, the owner answered "A", the registry, the same
day. On 2026-12-24, on the kind of a check deciding where it runs, with
`doc-snippets` given a hook and `unsafe-crates` kept out: "sgtm". On
listing only through git, with `wmonad-xtask-docs` dropped: "sounds
good". On a committed `nix/checks.json` with its own check: "sure". On
each check as a mode of `xtask check` with its own options, which the
owner proposed, and programs through a runner that tests can script:
"sure", with the compile error made to name the check, the option and
the fix. On exit codes, one bit for each outcome and 64 for a bad
command line: "sgtm". On the closing line: "sgtm". On the shared report,
with typed details: "sure type them & add shared renderer for the
types", and on free text in it: "we should never have an open slot". On
a description in each entry as the hook's label: "i don'tsee what the
deal is". On the engine as a crate: "make the crate, join the tools,
feel free to add test-assert to that + mutation runs". On the other
xtask commands: "you can consider it if its a net improvement and
feasible in CI". On test helpers: "engine could provide test support
helpers to make testing easier, but code specific to a check should be
on just that check". A crate of its own for those helpers was the
owner's own proposal: "should it be the engine or a test-support crate
for the engine?". On the rule for outside tools: "that sounds like a
good rule for deciding on outside tools for the future as well". On the
parts of this record not quoted above: "sure".

## Decision

**One registry.** A list in `crates/xtask/src/checks/mod.rs` holds one
entry per check: its name, a description for people, its rule file,
its kind, and for most kinds its files and its place in the commit hook.
The description is the hook's label and the check's line in `xtask
check --help`. Adding a check is one module
and one line in that list.

**The kind decides where a check runs**, so no entry can ask for an
input that is missing where it runs:

| Kind    | What it gets                    | Commit hook       | `check-fast`            | CI                     |
| ------- | ------------------------------- | ----------------- | ----------------------- | ---------------------- |
| Files   | the files in its scope          | the staged ones   | all of them             | all, by the hook run   |
| Tree    | the root, and the base if given | if one is staged  | always                  | always, by the hook run |
| Branch  | the root and the base           | none              | against `origin/master` | one step, with `--branch-only` against `HEAD^1` |
| Message | the commit message file         | the commit-msg one | none                   | none                   |

A Files or Tree entry either runs in the commit hook or stays out of it,
with the reason in the entry. One that stays out runs in CI through a
flake check of its own. Only `unsafe-crates` stays out: a full run takes
26 s of cargo-geiger, and CI reads reports that Nix builds once.
`doc-snippets` gains a hook, since it has none for no recorded reason
and takes 0.23 s. A Tree check may use the base only to skip slow
work when nothing it reads has changed, as `unsafe-crates` does today.

**One scope.** A Files entry names its files with two regular
expressions over paths from the root: the files it takes, and the files
it leaves out. A filter by path lives only there. A check may still
treat its files apart, as `prose` picks its standard by path, or skip
one by what it holds, as `no-sleep` skips files with no tests. A Tree
entry in the commit hook has the same two expressions, which pick when
its hook runs.

**One entry point.** `xtask check` runs every Files and Tree check in
registry order, and the Branch checks too when `--base` names the base.
It goes on after a check refuses. `xtask check NAME` runs one check:
each check is a mode of `check`, with its own arguments and options.

- `_check-fast` calls `xtask check --base origin/master` once.
- CI's one Branch checks step calls `xtask check --base HEAD^1
  --branch-only`, so a new Branch check runs in CI by its registry entry
  alone.
- A commit hook calls `xtask check NAME`, with the staged files of a
  Files check, or the message file for `commit-msg`.

**One report.** Every refusal has one shape: `check: place: what`, then
its details, then the fix, indented. A detail is a typed value with one
shared renderer per type. There are two today: a `Quote` of the text
refused, as `prose` and `commit-msg` show, and a `ToolOutput`, the words
of an outside tool such as GHC or hlint. No detail is free text: a
check that needs a new kind adds a type and its renderer, so no check
lays out its own output again. After each check's refusals
comes `N refused. Rules: FILE`, with the file from its entry. The run
ends with one line that names the checks that refused and those that
could not run.

**Exit codes**, one bit for each outcome: 0 when clean, 1 when a check
refused, 2 when a check could not run, and 3 for both. A command line
that xtask cannot parse exits 64, in place of the 2 that clap gives, so
that 2 always means a check did not run.

**Generated hooks.** `xtask check --write-hooks` writes `nix/checks.json`
from the registry: each hooked entry's name, description, kind and two
expressions.
From the kind, `nix/hooks.nix` builds one hook per entry, its stage and
whether it takes file names. So each check keeps prek's own file filter
and its "Skipped" line, under the check's name. An entry of the
registry, `hooks-file`, refuses a `nix/checks.json` that differs from
what the registry writes, and names the command. It is a Tree check, so
the commit hook, `check-fast` and CI all run it.

**Listing.** The engine lists files as the checks do today, with
`git ls-files -co --exclude-standard`, and stops with exit 2 when git
fails. A run given FILES lists nothing, so a caller with no git, such as
a flake check, passes its files. No flake check needs that today: CI's
hook run builds a repository of its own, and `unsafe-crates` reads the
crate folders itself. So `wmonad-xtask-docs` goes in pull request 3,
once CI shows that the hook run typechecks the snippets.

**Settings.** A check reads its files from the root it is given, and
runs outside programs, such as GHC or cargo-geiger, through a runner
the engine hands it. The real runner starts them, and a test hands a
scripted one, so the flags that only tests set (`--budgets`, `--ghc`,
`--cargo`) go. An input that only a caller has is an option the entry
declares, so it exists only under that check's mode. Today the one such
option is `unsafe-crates --reports DIR`, the geiger reports that Nix
builds for CI. Two modes may share an option name. A mode that repeats
an option of `check` itself, or one of its own, fails the build, with a
message that names the check, the option and the fix.

**A crate of its own.** The engine is the crate `check-engine`, which
depends on nothing of wmonad's and never ships, like `test-assert`. It
lists, runs, reports and writes the hook file. Paths, limits and rule
files are data in xtask's entries, so the compiler keeps the engine
free of wmonad. It and its test-support crate join the crate list of
`docs/architecture.md` and the tools that `unsafe-crates` lets through.
The mutation runs, which today mutate only `xtask`, cover both and
`test-assert` too.

**Two layers.** The engine's lower layer is the outcome: typed
refusals and their report, the exit codes and the runner. Every xtask
command uses it, `gen`, `budget`, `mutate-configs` and
`lint-settings-changed` too, so no second report path stays. Its upper
layer, the registry with its kinds, scopes, hooks and modes, is for
checks only. `mutate-configs` moves into the registry as a Tree check
out of the hook that uses the base to skip its work, if CI can run it
that way. Its pull request shows CI's run, or it stays a command.

**Tests.** The crate `check-engine-test-support`, a dev-dependency,
gives the checks' tests their shared helpers: the scripted runner, a
scratch root and a captured report. It uses only the engine's public
interface, as `wmonad-test-support` does for the compositor. The
engine's own unit tests keep their small helpers inside the engine. A
test helper about one check stays in that check's tests, and each check
keeps its own tests.

**Outside tools.** An outside tool joins the registry when its files
would otherwise be named twice: in a hook pattern and again in a
recipe's arguments. It is then a Files entry whose function runs the
tool through the runner. A tool stays out when it picks its files from
its own config, or when it runs over the whole project with no hook.
This rule decides each tool that comes later too.

- In: the two hooks that run hlint with `checks/hlint-core.yaml` and
  `checks/hlint-runtime.yaml`, and ast-grep with its rules.
- Out, picking files from their own config: treefmt, typos,
  markdownlint, statix, deadnix, actionlint and plain hlint, which
  git-hooks.nix provides as ready modules.
- Out, over the whole project: clippy, cargo-deny, the cabal build with
  `-Werror`, the doc tests and jscpd.

### How the checks move

The checks when this was decided, by kind. The live list is the
registry in `crates/xtask/src/checks/mod.rs`, which `xtask check --help`
prints.

| Kind    | Checks                                                                                                         |
| ------- | -------------------------------------------------------------------------------------------------------------- |
| Files   | `no-em-dash`, `log-targets`, `console-places`, `no-sleep`, `rule-history`, `adr`, `property-caps`, `prose`, `hlint-core`, `hlint-runtime` |
| Tree    | `agent-files`, `core-reexports`, `internal-fences`, `unsafe-placement`, `doc-snippets`, the new `hooks-file`; out of the hook: `unsafe-crates` |
| Branch  | `changelog`, `versions-lock`                                                                                    |
| Message | `commit-msg`                                                                                                    |

`prose` loses its own walk and its path filter. Its entry takes
`AGENTS.md` and `README.md` in any folder and the Markdown under
`docs/`, and leaves out `snippets/` folders and `CLAUDE` files. The
work goes in this order. Each pull request is built on the one before,
and opens once that one has merged:

1. The `check-engine` and `check-engine-test-support` crates, the
   registry, `xtask check`, `--write-hooks` and the committed hook file,
   with the Files checks.
   Their subcommands stay, and call the same functions. The mutation runs
   cover both crates and `test-assert` from here on.
2. The Tree, Branch and Message checks, with `hooks-file` and
   `unsafe-crates --reports`. The other xtask commands move onto the
   engine's outcome layer.
3. `nix/hooks.nix` builds the hooks from `nix/checks.json`, after #492
   has split the flake's Nix code into `nix/`. `_check-fast`, the CI step and
   `wmonad-unsafe-crates` call `xtask check`, and `wmonad-xtask-docs`
   goes once CI shows the hook run typechecks the snippets.
4. The subcommands of the checks go, and `docs/architecture.md` and the
   docs that name them follow.
5. The rule files that name the subcommands, and the rule for outside
   tools where the rule files say how to add a check, in a pull request
   of their own.

## Evidence

- The wiring on `master` at `c3e7917`, read on 2026-12-24: 13 hooks call
  an `xtask` check (`flake.nix`, `pre-commit.settings.hooks`) and 16
  lines of `_check-fast` do. `doc-snippets`, `changelog`, `versions-lock`
  and `unsafe-crates` have no hook. `commit-msg` is in no recipe.
- The mutation runs mutate only `xtask`: `cargo mutants -p xtask` over
  the diff of `crates/xtask`, in the `justfile` and in `ci.yml`, read
  2026-12-24. `test-assert` is in neither.
- `budget` and `mutate-configs` already return refusals (`budget.rs`,
  line 84, `mutate_configs.rs`, line 70). `budget`, `mutate-configs`
  and `gen` start outside programs (`budget.rs`, line 192,
  `mutate_configs.rs`, line 531, `codegen/mod.rs`, line 268).
- An outside tool's files named twice, same commit: the `hlint-core`
  hook has `^haskell/wmonad/core/.*\.hs$`, and `_check-fast` runs
  `hlint --hint=checks/hlint-core.yaml haskell/wmonad/core`.
- Files named twice, same commit: the `log-targets` hook has
  `^crates/.*\.rs$`, and its Rust code lists `crates` and keeps the
  Rust files (`log_targets.rs`, line 64). The `prose` hook takes every
  `.md` file, and its Rust code drops all but three places.
- The hook runner filters with fancy-regex. Spike on 2026-12-24: prek
  0.6.1 with `files: '^(?!drop)\w+\.md$'` ran its hook on `keep.md`
  alone, a look-ahead the `regex` crate lacks. fancy-regex: "If your
  regex or parts of it does not use any special features, the matching
  is delegated to the regex crate."
  <https://docs.rs/fancy-regex/latest/fancy_regex/>, read 2026-12-24.
  The engine's `regex` crate accepts no such feature, so both read the
  registry's expressions alike.
- CI runs the hooks: the flake check `pre-commit` runs `git init`,
  `git add .` and `prek run --all-files` (its derivation's build phase,
  read 2026-12-24).
- A flake check has no git: `wmonad-xtask-docs` builds its source with
  `lib.fileset.toSource` from three paths, and `.git` is not one. It runs
  `prose` and `doc-snippets`, which the `pre-commit` check runs too.
- Speed is not the reason. The 16 `xtask` lines of `_check-fast` took
  1.72 s warm in all, on 2026-12-24. Each ran as
  `cargo run -q --locked -p xtask -- CHECK`, with `date` around it. A
  `cargo run` start costs about 0.045 s, so one call saves about 0.7 s.
- Adversarial reviews of a first draft on 2026-12-23 and of this record
  on 2026-12-24, summed up in its pull request. Their findings gave it
  separate hooks, the kind in place of a run tier, and CI's own base.
  They also gave it both expressions in the entry, no skipped Tree
  check, and a check of the hook file that `check-fast` runs.
- The two checks without a hook, timed on 2026-12-24 with `date` around
  the built binary: `doc-snippets` took 0.23 s and 0.22 s, and
  `unsafe-crates` with no base took 26.09 s. `doc-snippets` has had no
  hook since the first commit, and no commit gives a reason.
- clap exits 2 on a command line it cannot parse: `USAGE_CODE: i32 = 2`
  in `clap_builder` 4.6.10, `src/util/mod.rs`, line 32, read
  2026-12-24. 64 is `EX_USAGE`, "command line usage error", in
  `/usr/include/sysexits.h`, line 96.
- What the four checks with a layout of their own add: `prose` and
  `commit-msg` quote the text (`prose.rs`, line 114, and
  `commit_msg.rs`, line 101). `doc-snippets` shows GHC's output as it is
  (`doc_snippets.rs`, line 85). `rule-history` changes only the spacing
  (`rule_history.rs`, line 86). Four write their own rules line
  (`commit_msg.rs`, line 101, `doc_snippets.rs`, line 94, `prose.rs`,
  line 127, and the trailer of `rule_history.rs`).
- Spikes on 2026-12-24 with clap 4.6.10, xtask's version, in a scratch
  crate. Modes built from constant entries parsed `check unsafe-crates
  --reports DIR` and refused `check no-em-dash --reports DIR`. Two modes
  that both declared `--reports` each read their own. A `const`
  assertion over the entries, with `const_panic` 0.2.17 (Zlib), stopped
  the build on a mode option named `base`, with the text "check
  `unsafe-crates`: its option --base is already an option of `xtask
  check` itself".
- Tripwire: `xtask check --base origin/master` on a branch that changes
  no manifest or lock file takes over 5 s warm. Then the engine runs the
  entries at once.

## Alternatives

**A test that the four places agree** (strongest). Keep the subcommands,
and add one test that fails when the hooks, the `_check-fast` lines and
the subcommands disagree. It changes no hook and no CI step. Both
reviews leaned to it, since no check is known to have
missed something through drift. It loses because it keeps four lists by
hand and only watches them, and each check's files stay named twice.
The owner asked for one architecture, and the test would go once a
registry lands.

**One commit hook for every check** (the first draft). It loses prek's
filter by file, its batching and its "Skipped" lines, and it runs Tree
checks on any staged file.

**The registry as a TOML file that Rust and Nix both read.** It needs no
generated file. It loses because Rust then needs a second list that ties
each name to its function, and the files a check reads sit away from
its code.

**ast-grep rules as data, or prek as the one engine.** Twelve of the 17
checks are no code patterns, and the Branch checks fit no hook.

**A module of xtask.** It needs no new crate. It loses because a
module's boundary is only a convention: nothing but review would stop
the engine from reaching into `checks/`, and all of xtask is visible to
it.

## Consequences

- A push shows every refusal of the `xtask` checks at once. The outside
  tools that stay out of the registry still stop `check-fast` at the
  first one that fails.
- The hook labels change wording once, to the checks' descriptions.
- `xtask mutate-configs` drops lines of `checks/hlint-*.yaml` and
  expects a check to catch it. The pull request that moves the two hlint
  hooks shows that this still holds.
- The 33 lines of `crates/xtask/tests/cli.rs` that read printed text
  (`grep -c` for `stderr` and `contains`) change to the shared report,
  in the pull request that moves each check.
- The tests that pass `--ghc`, `--cargo` or `--budgets` move to a
  scripted runner or a scratch root. Pull requests 1 and 2 change much
  of `xtask`, so their mutation runs are long.
- One `xtask` build serves every check in `check-fast`, so a stale build
  hits them all at once.
- A change to the registry shows in review as a change to
  `nix/checks.json`. The dev shell reads that file, so a broken copy
  stops `nix develop` until `git checkout nix/checks.json`.
- `prose` reads the files git lists, so it no longer reads ignored
  folders.
- Tripwire: a second repository wants the engine. It is already a
  crate, so only publishing it remains, and releases are the owner's.
- Tripwire: a run of several checks needs one check's option, or a
  caller needs a subset of the checks in one run. `check` then gains a
  way to pick them.
- Tripwire: a check needs a full list of files where there is no git.
  Listing is then decided again, with a walk of the folder as one way.
- Tripwire: a check needs an input that no kind gives. The engine gets a
  new kind, never a side door in `main.rs`.

## Amendments

- 2026-12-24: the run-time tripwire is 5 s on a branch that changes no
  manifest or lock file, not 2 s, and its action is to run the entries
  at once (#507).
- 2026-12-24: `nix/hooks.nix` builds the hooks, since #492 split the
  flake's Nix code into `nix/` (#511).
- 2026-12-24: the table of checks is the list when this was decided and
  names the registry as the live list, and ast-grep is no longer called
  planned (#524).
- 2027-01-01: CI runs every Branch check through one step with
  `--branch-only` against `HEAD^1`, so a new Branch check needs no
  workflow edit (#59).
