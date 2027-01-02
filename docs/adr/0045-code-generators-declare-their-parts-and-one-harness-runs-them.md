# 45. Code generators declare their parts and one harness runs them

## Status

Proposed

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
opt-in declaration as well". This record is Proposed for the owner to
accept. It differs from the owner's words in one place, the
after-success step, and the Decision says why.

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

**Inputs.** An input is a file or a folder of the repository, or a file
that an environment variable names, as `WMONAD_XKB_KEYSYMS` names the
keysym header. The harness reads each input and hands the transform its
contents. An input is required or optional. A missing required input
fails the run, and its message names the path, or the variable and the
dev shell, as today. A missing optional input reaches the transform as
absent. Each input carries its path, so a transform's error can name
the file it could not read, as a bad keysym header does today. A
generator's own earlier output may be an optional input, which is how
the lock and the vectors fit.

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
  (`vectors.rs`, lines 468 to 473, same commit). So some inputs must be optional.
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
  No spike has loaded the schema this way yet: the pull
  request that builds the harness does, and if it cannot, this record
  goes back to the owner.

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

**A build system in the manner of Shake**, tracking each output's
inputs and rebuilding only what changed. It loses because nothing is
slow enough to need it. The outputs are committed, and the flake check
runs every generator from scratch anyway. Tripwire: `just gen` takes
over 10 s warm with nothing changed. Then the harness skips an entry
whose inputs did not change.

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
- No `xtask gen --check` is built. It would still need to format the
  parts somewhere before it compares them, and the flake check already
  covers it.
- The work is one pull request: the harness, both generators on it, and
  `docs/architecture.md` sections 3 and 4.3 updated, with no change to
  any generated file. The harness's tests test the pipeline, and an
  unchanged tree after `just gen` shows that both generators still
  write what they wrote before.
