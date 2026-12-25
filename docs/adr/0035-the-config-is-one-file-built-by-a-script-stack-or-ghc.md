# 35. The config is one file, built by a script, stack or ghc

## Status

Accepted

## Context

`wmonad`, the front door, builds the user's config into the WM binary
that the compositor starts (ADR 0002). Before the front door can exist,
four things need a decision (#26): where the config's entry point is,
how the build finds GHC and the wmonad library, where the built binary
goes, and how the compositor gets its path. The last is settled: the
compositor takes the WM's path as `--wm PROGRAM [ARG...]` (#451).

Users come with a toolchain already chosen. The owner's xmonad config
builds with stack through a build script, and xmonad itself supports a
build script, stack, a Nix flake, a `default.nix` and plain `ghc`. The
config's program must be built with GHC's threaded runtime, so the WM's
reader thread ends it while config code runs (#425).

The owner ruled in session on 2026-12-23. The minimum is required, with a
build script for anything custom ("minimum required, w/ a build script
like my ~/.config/xmonad/build if something custom needed?"). The front
door detects `stack.yaml` and `flake.nix`, but each is weighed for the
MVP: "consider if they are MVP worthy or deferred, based on the size of
the ask". The generation path stands ("sure"). Plain `ghc` stays: "we'd
want to support plain ghc as soon as we publish anyways". The owner
accepted the decision in session on the same day, with stack and a git
`extra-deps` entry as the way to the library before Hackage: "the first,
we don't need the MVP to add in a hack around the fact that we haven't
published to hackage yet".

## Decision

A config is one file, `~/.config/wmonad/wmonad.hs` (or `wmonad.hs` in
the folder that `WMONAD_CONFIG_DIR` names), whose `main` is
`wmonad` with its settings, such as `main = wmonad defaultConfig`.
Modules beside it in the folder may be imported. The front door builds
it into `$XDG_STATE_HOME/wmonad/generations/1/wmonad`, the one-slot form
of ADR 0008's generations, and starts the compositor with
`--wm <that path>`. A missing config starts the stock WM: `defaultConfig`,
built into `wmonad` itself, which the compositor runs as
`wmonad stock-wm`, with no build and no GHC, as xmonad runs its defaults
with no config (#26).

The front door picks the first of these that applies. Each runs in the
config folder, so `wmonad.hs` imports the modules beside it.

1. An executable `build` in the config folder, run with the output path
   as its one argument. It must leave the WM binary there, as xmonad's
   build script does. A `build` that is not executable is skipped with a
   warning that names `chmod u+x`, as xmonad does.
2. A `stack.yaml` in the config folder: `stack build --stack-yaml
   stack.yaml`, then `stack ghc --stack-yaml stack.yaml --` with the
   flags of route 3. The `stack.yaml` names the wmonad library: before
   Hackage, as a git `extra-deps` entry (`docs/architecture.md` 6.4).
3. Plain `ghc` from `PATH`: `ghc --make wmonad.hs -threaded`, with
   `-outputdir` and `-o` in a build folder that outlives each build,
   then the binary copied into the slot (ADR 0041). It needs the wmonad
   library in GHC's package environment, which Hackage gives from M8.
   Before that, this route serves a library installed from a checkout.
   It also serves `just nested`, which puts a GHC from the flake that
   holds the library on `PATH`. A config then builds with nothing
   installed.

A build goes to a fresh folder that replaces slot 1 only when it
succeeds. A failed build keeps the WM that runs (section 6.2 of
`docs/architecture.md`), and shows GHC's errors on stderr (#26). In M0 a
slot holds the binary and `build.log`. The rest of a generation
(`meta.json`, the source snapshot, `current` and `last-good`) comes
with M2's generations (#69). When the route's tool is missing, the front
door refuses with the tool it looked for, why, and how to get it
(`docs/agents/ui.md`).

A `flake.nix` is detected after the MVP (#454). Until then a Nix user
writes a one-line `build`. The front door adds `-threaded` to every
build it runs itself. A `build` script that drops it gets a WM the
compositor cannot end while config code runs, which the docs say.

```mermaid
flowchart TD
    A[wmonad] --> S{wmonad.hs or an executable build in the config folder?}
    S -- no --> T[wmonad-compositor --wm wmonad stock-wm]
    S -- yes --> B{executable build in the config folder?}
    B -- yes --> C[run build with the output path]
    B -- no --> D{stack.yaml?}
    D -- yes --> E[stack build, then stack ghc -threaded]
    D -- no --> F[ghc -threaded wmonad.hs]
    C --> G[generations/1/wmonad]
    E --> G
    F --> G
    G --> H[wmonad-compositor --wm generations/1/wmonad]
```

## Evidence

- xmonad's detection order and commands, in `src/XMonad/Core.hs`
  (`detectCompile`, `compile`) of a checkout of
  <https://github.com/xmonad/xmonad>, read 2026-12-23. Each runs in the
  config folder. It tries, in order:
  - an executable `build`, run with the output path
  - `stack.yaml`, with `stack build` and then `stack ghc -- <ghc flags>`
  - `flake.nix`, with `nix build` and then the first executable in
    `result/bin`
  - `default.nix`
  - `ghc`
- The owner's xmonad build script, read 2026-12-23, runs `stack build`
  and links the built binary to its first argument.
- Size of the deferred route: xmonad's flake build is two steps and a
  copy. Its cost for wmonad is the trap of flakes seeing only the files
  git tracks, which needs its own error message (#454).
- The NixOS xmonad module builds a configured xmonad at system-build
  time, or puts a plain binary on `PATH` that recompiles at run time
  (<https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/services/x11/window-managers/xmonad.nix>,
  read 2026-12-23). A Nix user's setup can call the `build` route
  meanwhile.
- `-threaded`: #425's test of the WM's run, and the #26 comment that
  records the need, both read 2026-12-23.

## Alternatives

**Plain `ghc` only, as xmonad first did.** Least code, and a `build`
script covers everything else. Plain `ghc` stays as route 3 regardless:
it is the route a published library serves. As the only route it loses
before Hackage: plain `ghc`
cannot see a library that comes from git, and a `stack.yaml` with a git
`extra-deps` entry is how `docs/architecture.md` 6.4 gives a config the
library until M8. Without stack detection, every such config would need
the same two-line script. Stack detection is two commands that xmonad
already proves.

**Only a `build` script, no detection.** It loses for the same reason,
and asks every user to write a script before a first build.

**A full cabal or stack project as the only form.** Every dependency is
explicit. It loses because a first config is one file, and xmonad's
users start with one file. A project still works through `stack.yaml`
or a `build` script.

**Detect `flake.nix` now.** Same size as stack. It loses for the MVP: no
one on the MVP path uses it, a one-line `build` covers it, and its
untracked-files trap needs care (#454).

## Consequences

- The front door's build is three routes, each testable with a fake
  tool on `PATH`.
- M2 adds generation numbers, probation and garbage collection to the
  same path, not a new layout.
- The config docs give the order above and the `-threaded` warning for
  build scripts.
- #454 adds `flake.nix`. `default.nix` waits for someone to ask.

## Amendments

- 2026-12-24: a missing config starts the stock WM built into `wmonad`, in
  place of building an example config, on the owner's ruling on #26 (#497).
- 2026-12-25: route 3 keeps its build folder and binary between builds,
  and a generation carries no build key, on the owner's acceptance of
  ADR 0041.
- 2026-12-25: `just nested` builds the config with a GHC from the flake
  that holds the library, on the owner's ruling on #594. The dev shell's
  package database, which route 3 named before, has no wmonad library.
  `WMONAD_CONFIG_DIR` names a config folder in place of
  `~/.config/wmonad`, as xmonad's `XMONAD_CONFIG_DIR` does.
