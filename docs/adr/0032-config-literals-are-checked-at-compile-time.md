# 32. Config literals are checked at compile time by plain calls

## Status

Accepted

## Context

A config writes many small literals: tag names, layout names, output
names and, above all, keys. A typo in one should stop the build, at the
line that holds it, and not wait for the config to load. The architecture
planned a quasiquoter for keys, `[key|M-S-h|]`. The owner found that
"annoying to type for every one of my keybindings", and asked for a call
such as `key "C-M-s"` that is still checked at compile time.

Not contentious: a spike showed that the plain call works, and the owner
agreed to record it ("sure").

## Decision

A literal that a config writes is a plain call that GHC checks while it
builds the config, such as `key "M-S-<Return>"`, and one call for each
name type. The string is a type-level string, passed with
`RequiredTypeArguments`, which the library turns on, and a type family or a
class checks it. A string
that breaks the rule is a compile error at the call, with a message that
says what is wrong.

- The names share one rule: not empty, and no control character
  (`WMonad.Core.Name`).
- A key is xmonad-style: modifiers, then one character or a keysym name
  in angle brackets. The keysym names are xkbcommon's.
- A config needs no language extension for the call: it compiles with
  no pragma and no flag. So the front door and editor tools build it
  with their usual settings.
- Each literal type also has a parser for text that arrives at run time,
  such as `parseKey :: Text -> Either KeyError Key`.
- A key may also be a plain string, `"M-S-h"`, through an `IsString`
  instance, as a convenience for quick edits. GHC does not check it.
  `fromString` runs `parseKey`, and a string that is no key makes a
  key that throws a typed `KeyNotParsed`, with the parser's error, when
  it is forced. The WM forces each binding's key when it loads the
  config, so a bad string is a load error that names the string and the
  binding's file and line. The rebuild's `--check` run reports it before
  the new WM replaces the old one.

## Evidence

- A spike on GHC 9.12.4 compiled `key "C-M-s"` and `nonEmpty "www"` as
  plain calls, with `ghc -XGHC2024 -c` on each file in the dev shell.
  The checks use `DataKinds`, `TypeFamilies`, `UndecidableInstances` and
  `TypeError`. `key "C-Ms"` failed to compile with "not a key: "C-Ms" (a
  modifier needs a dash)", and `nonEmpty ""` with "a name must not be
  empty", each at the call. Run 2026-12-22.
- With one class instance for each of xkbcommon's 2638 keysym names, the
  module of instances compiled in 0.33 s, once. A config with 50 key
  bindings such as `key "M-S-<Return>"` compiled in 0.14 s, and in 0.18 s
  with `-O`, each timed with `time ghc -XGHC2024 -c`. The instances were
  generated from the `#define XKB_KEY_` lines of the header. A keysym
  name with two letters swapped failed to compile with "not a key name",
  followed by the name. Run 2026-12-22.
- A config that imports `WMonad.Keys` and calls `key "M-S-<Return>"`
  compiled with `cabal exec -- ghc -package wmonad`, with no pragma and
  no `-X` flag, so under GHC2021, the default of GHC 9.12.4. The same
  call with `"C-Ms"` failed with "not a key". Run 2027-01-01 on #785.
- `RequiredTypeArguments` is in GHC since 9.10.1:
  <https://downloads.haskell.org/ghc/latest/docs/users_guide/exts/required_type_arguments.html>,
  read 2026-12-22. The dev shell's GHC, which ran the spike, is 9.12.4.
- xkbcommon is Wayland's keyboard library, not X11's. Wayland's one
  keymap format, `xkb_v1`, is "libxkbcommon compatible":
  <https://gitlab.freedesktop.org/wayland/wayland/-/raw/main/protocol/wayland.xml>,
  read 2026-12-22. Smithay already depends on the `xkbcommon` crate
  (`Cargo.lock`), and the compositor links `libxkbcommon`
  (`nix/rust.nix`).
- libxkbcommon's notices are MIT, among them the MIT Open Group variant
  that covers the keysym names, which come from X11:
  <https://raw.githubusercontent.com/xkbcommon/libxkbcommon/master/LICENSE>,
  read 2026-12-22.

## Alternatives

**A quasiquoter, `[key|M-S-h|]`.** It runs the run-time parser at compile
time, so there is one parser and the keysym table costs nothing in the
type checker. It loses because every binding carries the extra syntax,
and the owner writes many bindings.

**An `IsString` instance alone.** `"M-S-h"` is the least to type. It
loses as the main form because the string is checked only when the
config loads, so a typo passes the build. It stays as a convenience for
quick edits, and the rebuild's `--check` run catches a bad string.

**A public config and a private config.** The public config's
`IsString` for a plain string that is no key makes an error branch on
the key type. The conversion from the public config to the private one
strips those keys and logs each as a warning. The owner weighed it and
ruled the throw: "yeah throw is fine". It loses, in the owner's words:
"thats complex and not big benefit if we don't do other public->private
conversions or checks". Tripwire: a second config value that a config
writes as a plain string moves both values to this design.

**Checking in `wmonad check` only.** It needs no type-level code. It
loses because it runs after the build, and the compiler can already
report the line.

## Consequences

- There are two parsers for keys: the type-level check and `parseKey`.
  Both take the keysym names from one list generated from xkbcommon's
  header, and a test runs both on the same strings.
- A literal must be written in the config. A key or a name built at run
  time, such as the number keys made in a loop, uses the combinators or
  the run-time parser.
- The keymap issue (#51) builds `key`, the keysym generator and
  `parseKey`. The keysym names are data from libxkbcommon. The owner
  agreed to adapting them ("don't block 51 on my libxkbcommon stamp, i
  stamp it now"), and #51 adds them to `THIRD_PARTY.md`.
- The first issue that makes a name type public builds its literal call
  and picks its name. `tagName` is taken: it is the field of `TagId`.
- `docs/architecture.md` section 5.5 names `key` in place of the
  quasiquoter.

## Amendments

- 2026-12-24: the compositor links `libxkbcommon` in `nix/rust.nix`,
  since #492 split the flake's Nix code into `nix/` (#511).
- 2027-01-01: a config needs no `RequiredTypeArguments` flag, since a
  `key` call compiles with none (#785).
- 2027-01-02: a key may be a plain string, and a string that is no key
  throws `KeyNotParsed` when the load forces it. The alternative the
  owner weighed and its tripwire are recorded (this pull request).
