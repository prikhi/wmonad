# 31. One public layout module

## Status

Accepted

## Context

The layouts are built in the private core. A config needs a public,
stable place to import them from, and a stable module's name and exports
are hard to change later (`docs/agents/haskell.md`, "Public API"). The
plan listed a module for each layout, as xmonad-contrib has.

Not contentious: the owner ruled in session on 2026-12-22. Shown one
module against the split, with the trade-offs of each, the owner said
"3) one module for now".

## Decision

A config imports every layout, every function that changes or combines
layouts, the tiling parameters and the border policy from one module,
`WMonad.Layout`. The names are the core's names.

A layout gets a module of its own once it has state, commands or options
to fill one. `WMonad.Layout` keeps exporting it, so no config breaks.

## Evidence

- The shipped layouts are small. `tall` and `full` are one value each,
  and `mirror`, `ifWider`, `named` and `noBorders` are functions over
  any layout, not layouts: `haskell/wmonad/core/WMonad/Core/Layout.hs`
  at commit ee86927, read 2026-12-22.
- The owner's xmonad config imports three xmonad-contrib modules for
  the three modifiers of its one layout hook: `NoBorders`, `Maximize`
  and `PerScreen`.
  <https://github.com/prikhi/xmonad-config/blob/556f80025b5a83d16035ad7ba4ad28c37b93acab/src/Config.hs#L20-L22>,
  read 2026-12-22.
- Thin: no config imports the module yet, because the config record is
  not public. Tripwire: the first layout with state or commands of its
  own (issue #46) shows whether one module still reads well.

## Alternatives

**A module for each layout**, as xmonad-contrib has. Its users know the
shape, and a third-party layout looks like a shipped one. It loses for
now because three of the modules would hold one value or one function,
and a split that turns out wrong is a breaking change. Merging modules
later breaks configs. Splitting one later does not, because the first
module can keep its exports.

**Export the layouts from `WMonad` itself.** It is one import fewer. It
loses because the top module would grow with every feature, and a config
could not tell where a name comes from.

## Consequences

- A stable module carries every layout name, so a new name there is a
  minor version and a removed one is a major version.
- A layout from another package lives in a module of that package.
- The docs show one import for layouts.
