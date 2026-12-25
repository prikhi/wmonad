# 0041. No build key: GHC's own check decides what to rebuild

## Status

Accepted

## Context

`docs/architecture.md` section 6.1 skips a build whose build key, a
hash of the config sources, the resolved dependencies, the GHC version
and the library version, matches an earlier build's. Spike #153 asked
whether the key is cheaper and safer than letting the incremental build
decide, and #146 waits on its answer. The owner accepted this record in
session on 2026-12-25, after a digest of the old plan, the timings and
the choice: "that seems fine".

On the ghc route no build is incremental today. The front door empties
`generations/new` before each build, and GHC's `-outputdir` is a folder
inside it (ADR 0035), so each mod+q compiles every module again. Stack's
route keeps `.stack-work` in the config folder, so its `stack build`
step is incremental already. Only its `stack ghc` step starts empty. A
build script's own tool decides for itself.

## Decision

The front door keeps no build key. The ghc route, and the `stack ghc`
step, keep their `-outputdir` and their binary in a build folder that
outlives each build. GHC's recompilation check then decides what to
rebuild, and the front door copies the binary into the fresh folder,
which replaces slot 1 only when the build succeeds (ADR 0035). A binary
whose hash equals the current generation's reuses that generation. A
build script keeps doing as it does.

## Evidence

Measured on 2026-12-25 on the owner's desktop (32 threads), GHC
9.12.4, the wmonad library installed into a scratch cabal store with a
package environment file. The config is synthetic, shaped like the
owner's xmonad config: `wmonad.hs` and four modules of 645, 405, 278 and
131 lines of plain Haskell. Each row is `hyperfine --runs 10 --warmup 1`
with a `--prepare` for each command:

| What | Mean |
| --- | ---: |
| `wmonad build --json`, unchanged config, as today | 843 ms ± 32 |
| `ghc --make wmonad.hs -threaded -outputdir K -o K/wmonad`, then `cp` into the fresh folder, unchanged | 92 ms ± 7 |
| the same `-outputdir K`, with `-o` in the fresh folder, unchanged | 463 ms ± 17 |
| `-outputdir K -o K/wmonad` after `Config.hs` gained a comment | 617 ms ± 25 |
| a key: `sha256sum` over the sources, `ghc --numeric-version`, the environment file and `ghc-pkg dump` | 93 ms ± 9 |

- Relinked into a fresh path, the binary's hash changed with the path
  (`4dd43ece`). The kept binary's stayed `1260817b` across builds. So
  only a kept binary deduplicates by its hash.
- A stale key, shown: a unique comment appended to the library's
  `WMonad.hs`, then reinstalled. `ghc-pkg list` names `wmonad-0.0.0.0`
  before and after, so a key over names and versions matches. The
  environment file's unit id changed, and the kept-output build printed
  `[WMonad package changed]`, relinked, and the binary's hash changed
  (`9cae06bc` to `5cc7545d`). The library stays at 0.0 until its first
  Hackage upload (#146). The key timed above hashes the unit ids, so it
  sees this change, at the cost of GHC's own check.
- Not measured: stack's route, a key from `stack ls dependencies`, and a
  library built in place.
- Thin: plain Haskell compiles faster than a config that imports a large
  library, and the edit was a comment. Unchecked: how a kept folder
  behaves after a GHC change, which GHC should refuse and rebuild.
  Tripwire: a kept-output build that starts a stale WM, or a no-op build
  of a real config above 1 s, reopens this record.

## Alternatives

**Keep emptying the build folder, and no key.** The simplest: no cache
to go stale. GHC's check misses what it cannot see: a C library, an
environment variable, or a file that Template Haskell reads without
`addDependentFile`. A full build sees all of them. It costs 843 ms
here against 92 ms for an unchanged config, and more for a config that
imports a large library. This is the tradeoff the owner weighs: speed of
an unchanged mod+q against those blind spots.

**Keep the key, as section 6.1 says.** At its strongest, it skips GHC
entirely. That matters when GHC starts slowly. It loses because it costs
what GHC's no-op build costs, and over names and versions it goes stale
at a fixed 0.0 version. Made correct, it hashes what GHC's check tracks,
in each route, and saves nothing.

## Consequences

- An unchanged mod+q on the ghc route costs GHC's check and a copy.
- Accepting this record amends ADR 0035 (its `-outputdir <slot>/build`
  and its line on the build key), section 6.1, and #68's first box,
  which then deduplicates generations by the binary's hash.
- A reused generation keeps its own source snapshot and `meta.json`.
- GHC's blind spots above become the front door's. `wmonad build` with
  an empty build folder stays the way out.
