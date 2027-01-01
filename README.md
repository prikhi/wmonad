# wmonad

A tiling window manager for Wayland, configured in Haskell.

wmonad is for people who like xmonad and want to move to Wayland without
giving up a config written in a real programming language. Your config is
a Haskell program, and mod+q rebuilds and reloads it without closing a
window. In the design, a config that crashes rolls back to the last one
that worked.

## Status

A nested session runs today: `nix develop`, then `just nested`, opens a
window with the stock WM or your config. No package installs yet, and
starting from a display manager or a bare terminal is still design.
The roadmap is the project's GitHub milestones.

- **What comes first:** a build the maintainer can use every day on
  their own machine, replacing their xmonad setup: logging in from a
  display manager, XWayland apps and games, a status bar, suspend and
  resume, and multiple monitors.
- **Hardware:** the first target is an NVIDIA card running NVIDIA's open
  kernel driver. AMD and Intel GPUs should work through the same code,
  but nobody tests them yet.

## What wmonad aims for

- **Your config is a program.** You write it in Haskell, and the
  compiler checks it before it runs. Keys are typed values, so a
  misspelled key is a compile error, not a binding that silently does
  nothing.
- **Reloading is safe.** mod+q (the default key) builds your config and
  swaps it in. Your windows stay open, because they belong to the
  compositor, not to your config. Today a config that fails to build
  leaves the running one in place, and the log says why. In the design,
  a config that crashes or stops answering for two seconds also goes
  back to the last one that worked, and a banner shows you why.
- **Predictable first.** The first builds draw a focus border only.
  Animations, blur, shadows and gaps are not a priority, but nothing in
  the design rules them out.
- **Open to inspection.** `wmonad log` shows what the compositor and your
  config did. Replaying a recorded session to find a bug is still design.

## How it works

On Wayland there is no separate X server: the program that draws the
screen, the compositor, also owns input and every window. wmonad is two
programs joined by a socket:

```mermaid
flowchart LR
    hw["Screen, keyboard<br/>and mouse"] <--> comp
    apps["Apps<br/>(Wayland and X11)"] <--> comp
    comp["Compositor<br/>Rust, owns the windows"]
    comp -- "what happened" --> wm["Window manager<br/>your Haskell config"]
    wm -- "where windows go" --> comp
```

- **The compositor** (Rust, built on [Smithay]) owns the screen, input,
  your windows, and, in the design, XWayland, which runs X11 apps such as
  Steam and most games. It runs for the whole session.
- **The window manager** (Haskell) is your compiled config: pure code that
  turns events into layout decisions. The compositor restarts it on
  mod+q, after a crash, or when it stops answering.

Splitting them is what makes reloads safe: a broken config can only take
down the process that holds no windows. While the window manager
restarts, the compositor keeps your windows where they were. In the
design, it lays them out in a plain built-in layout.
[docs/architecture.md](docs/architecture.md) has the full design.

## Coming from xmonad

wmonad keeps xmonad's ideas: a Haskell config, layouts, rules, and a pure
model of your windows. The current design does not port xmonad's API or
xmonad-contrib, so an existing `xmonad.hs` would not compile as is. A
migration guide would map common xmonad configs to wmonad. Workspaces are
called tags, and, as in awesome, a window can sit on more than one tag at
once.

## Install

Not yet. The plan is native packages, starting with the AUR and then deb
and rpm. You will not need Nix to run wmonad.

## Running and configuring

wmonad runs nested today: inside a window on your existing X11 session,
so you can try wmonad without logging out. Later builds run from a
display manager or a TTY. With no config, wmonad runs its stock WM.
[examples/minimal/wmonad.hs](examples/minimal/wmonad.hs) holds the
same defaults as a config to copy to `~/.config/wmonad/wmonad.hs`, or
into the folder that `WMONAD_CONFIG_DIR` names.

To try wmonad from a clone, run `nix develop`, then `just nested`, with
nothing to install. It opens a nested session with your config, or with
the stock WM when you have none. Copy the example into the config folder,
change it, and press mod+q: `just nested` builds it with the flake's GHC,
which holds the wmonad library. In the nested window, mod is Super+Alt,
and `just nested alt` makes it Alt. In another terminal, `nix develop -c
just log` shows the session's log, and `just log --follow` keeps showing
it.
Outside `just nested`, until wmonad is on Hackage, the copy also needs a
`stack.yaml` beside it that names the library from git (#76).

On a machine that runs NVIDIA's driver, `just nested` draws on the GPU
through [nixGL]. This is the default. The first run for a driver version
downloads NVIDIA's installer and builds nixGL's wrapper, which stays
until the driver, nixGL or the flake's nixpkgs changes.
`WMONAD_NESTED_GL=mesa just nested` draws with Mesa's software renderer
instead. Other GPUs draw with Mesa, their own driver. Programs in the
session that draw with OpenGL still use Mesa's software renderer on
NVIDIA: #54 tracks it.

## Inspiration

- [xmonad], whose model, config style and community this project grew
  out of.
- [tiny-wlhs], a C compositor with a Haskell layer that controls it, where
  the split into a compositor and a window manager in Haskell came from.
- [awesome], for tags a window can share and per-tag layouts.
- [tyrannical], awesome's dynamic tagging: tags created on demand from
  rules, and windows sent to them by class.

## Contributing

Pull requests from people and from other people's agents are welcome.
Start from an open issue, read [AGENTS.md](AGENTS.md), and fill in the
pull request template, which asks whether an AI wrote the change.
Development uses Nix: `nix develop` gives you the Rust and Haskell
toolchains and installs the git hooks.

## License

wmonad is licensed under the GNU General Public License, version 3 or
later. See [COPYING](COPYING).

[nixGL]: https://github.com/nix-community/nixGL
[xmonad]: https://xmonad.org
[Smithay]: https://github.com/Smithay/smithay
[awesome]: https://awesomewm.org
[tyrannical]: https://github.com/Elv13/tyrannical
[tiny-wlhs]: https://github.com/l-Shane-l/tiny-wlhs
