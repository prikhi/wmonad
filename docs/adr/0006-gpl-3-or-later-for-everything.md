# 6. GPL-3.0-or-later for everything, the protocol spec included

## Status

Accepted

## Context

wmonad will adapt code from other compositors and window managers, and it
will ship binaries and a Haskell library. Its license decides which code
it may take in and what users may do with it.

Not contentious: issue #12 and AGENTS.md settle it, and no code under another
license is in the repository.

## Decision

All of wmonad is licensed GPL-3.0-or-later: the crates, the Haskell
package, the protocol schema and its spec, and the docs. `COPYING` at the
root holds the license text, and files carry no per-file license header.
wmonad takes in no code under GPL-3.0-only, so the whole program keeps the
"or later" option.

## Evidence

- niri, the main source of code worth adapting, is GPL-3.0-or-later in its
  `Cargo.toml`, as is Pinnacle's main crate. The reading for #147 checked
  both, 2026-12-20.
  <https://github.com/prikhi/wmonad/issues/147#issuecomment-7884775794>
- xmonad is BSD-3-Clause, and Smithay is MIT. Both may be combined with
  GPL code. <https://github.com/xmonad/xmonad/blob/master/LICENSE> and
  <https://crates.io/api/v1/crates/smithay>, read 2026-12-20.
- The GPL FAQ: all GNU GPL versions permit combinations "provided the
  combination is released under the same GNU GPL version". So adding
  GPL-3.0-only code would make the whole program GPL-3.0-only.
  <https://www.gnu.org/licenses/gpl-faq.html#WhatDoesCompatMean>, read
  2026-12-20.
- The FAQ also explains why programs should say "Version 3 of the GPL or
  any later version": a later GPL can then apply without asking every
  contributor.
  <https://www.gnu.org/licenses/gpl-faq.html#VersionThreeOrLater>, read
  2026-12-20.

## Alternatives

**A permissive license, such as MIT or Apache-2.0.** It is the simplest
for users and for anyone who builds on wmonad. It loses because wmonad
could then not adapt GPL code from niri, which holds the DRM, session and
transaction code most worth reusing.

**GPL-3.0-only.** It would let wmonad take code from cosmic-comp, river
and jay, which are GPL-3.0-only. It loses because the license could then
never move to a later GPL version without every contributor's consent.

## Consequences

- Code adapted from niri, Pinnacle's GPL-3.0-or-later parts, xmonad and
  Smithay's examples keeps its copyright notice and gets an entry in
  `THIRD_PARTY.md`.
- Code from cosmic-comp, river and jay, and the GPL-3.0-only files inside
  Pinnacle, is never pasted in. They may still be read as references.
- A dependency that ships must have a license that can join
  GPL-3.0-or-later code. Tools that never ship are exempt.
