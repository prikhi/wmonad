# 45. Code generators declare their parts and one harness runs them

## Status

Accepted

## Context

`xtask gen` runs two code generators. The protocol generator reads the
schema under `protocol/` and writes the Rust and Haskell codecs, their
test generators, the shared test vectors and `protocol/versions.lock`.
The keysym generator reads libxkbcommon's keysym header and writes the
`xK_` names of a config's keys. Both live in `crates/xtask/src/codegen/`,
and one function, `run` in `mod.rs`, drives both.

Each generator has its own path through that function. Most outputs go
through `write_folder`, which creates the folder, removes the files the
generator no longer makes, writes the rest and formats them. The keysym
generator's core and test modules go through a loop of their own beside
it. The versions lock and the vectors are written by `lock::update` and
`vectors::update`, which open and write their files themselves. A third
generator would copy one of these paths, or add a fourth.

`docs/agents/planning.md` asks that the second thing of one kind gets a
proposed shape before a third is built. Issue #784 asks for that shape.
The owner set its direction on 2027-01-02, in session:

> it feels like there's a more generic pattern kinda similar to how
> shake produces files. there could be the main pipeline and then a
> post-success hook for protocol to do the version lock & vectors too.
> list files, read files, transform files into some structured type
> describing the output folders, write files, run success hook

On what it is for, the owner asked for a shape that new generators need
not reinvent. It is to be flexible enough for them, but structured so
that "the implementations can't drift and do the double loop sidepath
like they do today". The full words are on #784.

On formatting: "do all the outputs require formatting, that could be an
opt-in declaration as well". The record differs from the owner's words
in one place, the after-success step, and the Decision says why.

On how inputs name their files: "why not a glob, don't we have
libraries to do all that fetching for us if they are globs instead of
like writing our own traversal + filter?". Shown the globs below, the
owner answered "that sounds good". On caching a transform by the hashes
of its inputs: "only worth it if gen today actually wastes time or not,
if its fast we can skip that idea", and once the run was timed, "skip
it". After reading the record whole, the owner accepted it in session
on 2027-01-02: "rest of ADR looks good". On the checks that list files
the same way: "we could do the checks too in the same PR, to reduce the
number of tickets we generate, if it's simple/straightforward".

## Decision

**A generator is a declaration.** Each generator is one entry of a list
in `crates/xtask/src/codegen/mod.rs`. An entry holds the generator's
name, its inputs, the places it owns and a transform. A transform is the
only code a generator writes. It takes the contents of the declared
inputs and returns a description of every file it writes or keeps. It
reads and writes nothing itself.

The protocol generator is one entry, with both schemas, the real one
and the fixture, as its inputs. One folder of hedgehog generators holds
a module from each schema, so two entries would claim one folder. The
keysym generator is a second entry.

**Inputs.** An input is a glob over the repository, from its root, such
as `protocol/**/*.proto`, or a file that an environment variable names,
as `WMONAD_XKB_KEYSYMS` names the keysym header. A glob crate lists and
matches a glob's files from the file system, since the `wmonad-gen`
check runs on a copy of the tree with no `.git`. No generator walks or
filters folders itself. The harness reads each input's files and hands
the transform their contents.

An input is required or optional. A glob that matches no file is a
missing input. A missing required input fails the run, and its message
names the glob, or the variable and the dev shell, as today. A missing
optional input reaches the transform as absent. Each file carries its
path, so a transform's error can name the file it could not read, as a
bad keysym header does today. A generator's own earlier output may be
an optional input, which is how the lock and the vectors fit.

**Places and parts.** An entry declares the places it owns: folders and
files, fixed in the entry. The transform returns parts of three kinds,
each inside one of those places:

| Part | What the harness does |
| --- | --- |
| Owned folder | makes the folder hold exactly the files given, and removes the rest |
| Owned file | writes the file with the text or bytes given |
| Kept file | writes the file only when it is missing, and never changes it |

Each file of a part declares its formatter, `rustfmt` or `fourmolu` with
its arguments, or none. Four claims fail the run before it writes
anything:

- a part outside its entry's places
- two parts that name one file
- a part inside an owned folder of its own entry, which that folder
  would remove
- a place of one entry inside or over a place of another

**The harness alone runs the pipeline**, in three steps:

1. For every entry, it reads the inputs and calls the transform. If any
   input or transform fails, the run stops and writes nothing at all, as
   `gen` does today with no keysym header.
2. It writes, creates and removes what every part describes.
3. It formats the files it wrote in step 2 that declare a formatter.
   Every file exists by then, since rustfmt follows a module's `mod`
   lines. A kept file that already existed is not formatted.

`just gen` runs `xtask gen`, which runs every entry.

**No after-success step.** The owner's words give the protocol
generator a step after the write for the lock and the vectors. Both fit
as parts instead. The lock is an owned file whose new text the transform
makes from its old text, and it refuses a changed fingerprint as
`lock::update` does today. Each vector is a kept file, and the
transform reads the vectors that exist so that the vector tables list
them. The tables need the vectors before they are rendered, so a step
after the write would come too late for them. A step that no part can
describe is the tripwire that adds an after-success step to the
harness.

**Schemas in memory.** protox, the `.proto` compiler the protocol
generator uses, loads files through a resolver it is given, so the
harness hands it the schema's contents and not a folder to read.

**Tests.** The harness's own tests cover the pipeline once: reading
inputs, required and optional ones, the three kinds of part, the
refused claims, the order of the three steps, opt-in formatting and a
failed transform. A generator's tests call its transform on inputs in
memory and check the parts it returns. They need no scratch folder and
no scripted formatter. The committed tree is a further check: `just gen`
on it changes no file.

**The generated-files check.** The flake check `wmonad-gen` runs
`xtask gen` in a copy of the tracked tree and compares the whole tree
(`nix/repo-checks.nix`). It covers every part of every entry with no
list of its own, so it stays as it is.

## Evidence

- The keysym generator's loop beside `write_folder`:
  `crates/xtask/src/codegen/mod.rs`, line 252, on `master` at
  `bf521de5`, read 2027-01-02. It creates its folders, writes and
  formats each file by hand.
- The lock and the vectors write outside the shared writer:
  `lock.rs`, line 176, and `vectors.rs`, lines 446 to 470, same commit.
- The vector tables are rendered from the vectors that `vectors::update`
  returns: `mod.rs`, lines 210 to 226, same commit.
- A vector is written once and never again, and another major's vectors
  and a stray file are left alone: the test
  `gen_never_rewrites_a_vector`, `vectors.rs`, line 931, same commit.
  That is a kept file, not an owned folder.
- The keysym header comes from an environment variable:
  `keysyms.rs`, line 24, and `main.rs`, line 164, same commit.
- The flake check compares the whole tree, so it needs no list of
  outputs: `nix/repo-checks.nix`, lines 38 to 61, same commit.
- Not every output is formatted. The vectors are binary CBOR, and the
  lock is a plain list. The Rust and Haskell modules go through rustfmt
  and fourmolu (`mod.rs`, lines 178 to 237).
- The lock may be missing, and then starts from its header
  (`lock.rs`, line 133, same commit). The vectors' folder may be missing too
  (`vectors.rs`, lines 468 to 473, same commit). So some inputs must be
  optional.
- Today no file is written when the keysym header is missing: the header
  is read before any write (`mod.rs`, lines 172 to 176, same commit),
  and the test
  `waits_gen_with_no_header_writes_nothing` (`mod.rs`, line 567) holds
  it. The three steps keep that.
- One folder collects a module from each schema, written once after
  both: `mod.rs`, lines 238 to 246, same commit.
- protox 0.10.0, the version in `Cargo.lock`, has
  `Compiler::with_file_resolver` (`src/compile/mod.rs`, line 80), the
  public `FileResolver` trait (`src/file/mod.rs`, line 34) and
  `File::from_source` (`src/file/mod.rs`, line 189), read in its source
  on 2027-01-02
  (<https://docs.rs/protox/0.10.0/protox/file/trait.FileResolver.html>).
  A spike on 2027-01-02 loaded both schemas through a resolver of
  their contents in memory, chained before protox's own
  `GoogleFileResolver`, and compared the result with today's load from
  the folders: the real schema's 7 files and the fixture's 2 gave equal
  descriptor sets, source info included. Its control, one file changed
  in memory, gave unequal sets. The spike was a scratch crate run with
  `cargo run --offline -- ~/Projects/wmonad`, outside the repository,
  and its control with `SPIKE_CONTROL=1` set.
- Today's listing is a walk of its own: `files::under`
  (`crates/xtask/src/files.rs`, line 207, same commit) recurses through
  a folder and keeps one extension. The schema loader calls it
  (`codegen/schema.rs`, line 537), and so do five checks (`core_reexports`,
  `doc_snippets`, `unsafe_placement`, `banned_call_locations` and
  `internal_fences`). No workspace crate depends on a glob
  crate: `glob-match` 0.2.1 is in `Cargo.lock` only as a dependency of
  `tango-bench`.
- `xtask gen` on an unchanged tree, with xtask built: 3.97 s, 4.00 s
  and 4.00 s in three runs on 2027-01-02, changing no file. Each run was
  timed with `date` around the built binary in a scratch worktree of
  `bf521de5`.

## Alternatives

**Keep `run` and fix the one copy** (strongest). Route the keysym
modules through `write_folder`, or a `write_file` beside it, and stop.
It is a small change, and two generators are few. It loses because the
order of the steps, the formatting and the stale-file removal stay in
one function that each new generator edits. The lock and the vectors
keep their own writes, so their tests and the whole-run tests in
`mod.rs` still need a scratch folder, and the whole-run tests a
scripted formatter. The owner asked that generators "can't drift",
and the keysym loop shows a drift that the current shape allowed.

**A build system in the manner of Shake**, tracking each output's inputs
and rebuilding only what changed. A lighter form keeps the hashes of the
inputs in each output, as hpack keeps its own in a cabal file. Both lose
because a whole run takes 4 s, and a run is needed only after a schema,
a header, a generator or a formatter changes. A generator's code is an
input too, so a stale hash would need a version bumped by hand. The
vectors are binary, with no place for a hash. The flake check would have
to skip the cache to stay a check. Tripwire: `just gen` takes over 10 s
warm with nothing changed. Then the harness skips an entry whose inputs
did not change.

**A crate of its own**, as `check-engine` is. It loses because only
xtask uses the harness, and it needs no test-support crate. Tripwire: a
generator reaches into the harness's private parts, or a second
repository wants it.

**An after-success step for the lock and the vectors**, as the owner's
words put it. It loses for the vector tables' order, above. It would
also keep two generators' writes outside the harness, where a check of
the parts cannot see them.

## Consequences

- A new generator is one entry and one transform. Its tests test only
  its transform. A generator may read a new environment variable or
  need a formatter the harness lacks. It then also edits the dev shell
  and the `wmonad-gen` check, which set the variables and provide the
  tools.
- `lock::update` and `vectors::update` become transforms of their
  files' old contents. Their errors stay theirs, in the generator's
  error type.
- The tests in `codegen/mod.rs` that run a whole generation with
  scripted formatters move to the harness's tests.
- A glob crate joins xtask's dependencies, picked by a hands-on trial
  in the pull request that builds the harness, with its health reported
  there. The protocol generator's listing moves to it. The five checks
  that call `files::under` move to it in the same pull request, each
  where the move only swaps the listing and changes nothing the check
  refuses. A check whose move is not that plain waits for a pull request
  of its own.
- No `xtask gen --check` is built. It would still need to format the
  parts somewhere before it compares them, and the flake check already
  covers it.
- The harness work is one pull request: the harness, both generators on
  it, the checks' plain moves to the glob crate, and
  `docs/architecture.md` sections 3 and 4.3 updated, with no change to
  any generated file. The harness's tests test the pipeline, and an
  unchanged tree after `just gen` shows that both generators still
  write what they wrote before.

## Amendments

- 2027-01-02: inputs are globs listed by a library, and the checks
  that list files the same way move to it with the harness. Input-hash
  caching is rejected on a timed run, the in-memory schema load is shown
  by a spike, and the owner accepted the record (this pull request).
