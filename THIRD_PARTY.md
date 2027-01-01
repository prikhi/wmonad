# Third-party material

wmonad is GPL-3.0-or-later. This file lists what it holds from other
projects: what it is, where it lives in wmonad, where it comes from and
its license.

## libxkbcommon's keysym names

- What: the keysym names and values of libxkbcommon's
  `xkbcommon-keysyms.h`. They name the keysyms of a config's keys
  (ADR 0032).
- Where: `just gen` writes them into
  `haskell/wmonad/core/WMonad/Core/Keysyms.hs`, the modules in
  `haskell/wmonad/core/WMonad/Core/Keysyms/` and
  `haskell/wmonad/test/WMonad/Test/Keysyms.hs`. Each of these files
  starts with the copyright notices of the header.
- From: libxkbcommon, <https://github.com/xkbcommon/libxkbcommon>, at the
  version that `flake.lock` pins.
- License: MIT, among them the MIT Open Group variant that covers the
  names, which come from X11. The notices are in libxkbcommon's
  `LICENSE`:
  <https://raw.githubusercontent.com/xkbcommon/libxkbcommon/master/LICENSE>.
