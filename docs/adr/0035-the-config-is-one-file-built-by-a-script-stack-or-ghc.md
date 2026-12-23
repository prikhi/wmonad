# 35. The config is one file, built by a script, stack or ghc

## Status

Proposed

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
the ask". The generation path stands ("sure").

## Decision

A config is one file, `~/.config/wmonad/wmonad.hs`, whose `main` is
`wmonad` with its settings, such as `main = wmonad defaultConfig`.
Modules beside it in the folder may be imported. The front door builds
it into `$XDG_STATE_HOME/wmonad/generations/1/wmonad`, the one-slot form
of ADR 0008's generations, and starts the compositor with
`--wm <that path>`. A missing config builds the example config shipped
with the package (#26).

The front door picks the first of these that applies:

1. An executable `build` in the config folder. It runs in that folder
   with the output path as its one argument, and must leave the WM
   binary there, as xmonad's build script does.
2. A `stack.yaml` in the config folder: `stack build`, then `stack ghc`
   with the same flags as plain `ghc`.
3. Plain `ghc` from `PATH`, with `-threaded`, building `wmonad.hs` to the
   output path.

A `flake.nix` is detected after the MVP (#454). Until then a Nix user
writes a one-line `build`. The front door adds `-threaded` to every
build it runs itself. A `build` script that drops it gets a WM the
compositor cannot end while config code runs, which the docs say.

```mermaid
flowchart TD
    A[wmonad] --> B{executable build in the config folder?}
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

- xmonad's detection order and commands, read 2026-12-23 in the owner's
  checkout of xmonad (`~/.config/xmonad/xmonad/src/XMonad/Core.hs`,
  `detectCompile` and `compile`). It tries, in order:
  - an executable `build`, run with the output path
  - `stack.yaml`, with `stack build` and then `stack ghc -- <ghc flags>`
  - `flake.nix`, with `nix build` and then the first executable in
    `result/bin`
  - `default.nix`
  - `ghc`
- The owner's build script (`~/.config/xmonad/build`, read 2026-12-23)
  runs `stack build` and links the built binary to its first argument.
- Size of the deferred route: xmonad's flake build is two steps and a
  copy. Its cost for wmonad is the trap of flakes seeing only the files
  git tracks, which needs its own error message (#454).
- The NixOS xmonad module builds a configured xmonad at system-build
  time, or puts a plain binary on `PATH` that recompiles at run time
  (<https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/services/x11/window-managers/xmonad.nix>,
  read 2026-12-23). A Nix user's setup can call the `build` route
  meanwhile.
- `-threaded`: #425's test of the WM's run, and the #26 comment that
  records the need.

## Alternatives

**Only a `build` script, no detection.** Least code: the front door runs
one command or plain `ghc`. It loses on the MVP path: the owner's
config builds with stack, and every stack user would write the same
script. Stack detection is two commands that xmonad already proves.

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
