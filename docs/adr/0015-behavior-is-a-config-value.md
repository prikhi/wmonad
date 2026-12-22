# 15. Behavior is a config value

## Status

Accepted

## Context

wmonad replaces a long-lived, much-edited xmonad config. Its users change
how their window manager behaves, try it, and change their minds. A
window manager that fixes one workflow forces a fork or a patch for each
of those changes.

Part of xmonad's power is not in its config fields. Its hooks and actions
let a user make a choice that no field offers, such as where the focus
goes after a window closes. A user who moves to wmonad from xmonad or
awesome should not lose that power. wmonad need not copy their shape to
keep it.

Not contentious: the owner ruled in session that behavior is configurable and
the docs mark it: "important to highlight what is configurable/fixed".
The owner then asked for "parallel paths for both configuration &
customization so that migrants don't feel like they _lose_ power", and
agreed to encode it: "adr 15 changes sound good to encode".

## Decision

Each behavior that a user may want to change is a config value, never one
fixed workflow. The library provides actions and default values, and the
default config only wires them up. The docs mark each behavior as
configurable, naming the value, or as fixed, saying why it is fixed.

A user has two paths to a behavior:

- **Configuration:** a config value, set to one of the library's named
  choices.
- **Customization:** user code over the public API, through a pure `Act`
  action or a hook point (`docs/architecture.md` section 12), such as an
  event handler (#343).

The kind of a value follows from what its choice reads:

- A value whose choice picks a window, a tag or an output from the model
  is a function over the public reads. The library's choices are named
  values of that type, such as `focusNeighbor` and `focusRecent` for the
  window that gets the focus when the focused window leaves a tag. A user
  writes a new choice as another value of the type.
- A value whose choices are a small set that nobody would compute is
  plain data: a ratio, a switch, or a sum type such as `PerOutput` or
  `Global`.

A test suite that depends only on the public library writes each of the
library's named choices again, and checks that it gives the same result.
So every built-in choice could have been written by a user.

## Evidence

- xmonad already works this way for its core choices. Its `XConfig` record
  carries the border colors, the terminal, the layout hook, the manage
  hook and the event hook as plain fields.
  <https://raw.githubusercontent.com/xmonad/xmonad/master/src/XMonad/Core.hs>,
  read 2026-12-20.
- The owner's own config changes often, and its uncommitted experiments
  are what runs day to day. The reason given for this ADR is the ability
  to change a behavior, test it and change it back without a patch.
- In xmonad, some choices have no config field. The focus after a window
  closes is decided by `unmanage = windows . W.delete`, not by `kill`:
  <https://github.com/xmonad/xmonad/blob/4bf95005370805544d565a1b81b82a70cb0f2b3d/src/XMonad/Operations.hs#L129-L130>.
  `delete` moves the focus down, or else up:
  <https://github.com/xmonad/xmonad/blob/4bf95005370805544d565a1b81b82a70cb0f2b3d/src/XMonad/StackSet.hs#L492-L512>.
  A user who wants another choice writes a `handleEventHook`, which runs
  before the default handler:
  <https://github.com/xmonad/xmonad/blob/4bf95005370805544d565a1b81b82a70cb0f2b3d/src/XMonad/Core.hs#L121-L123>.
  All read 2026-12-22.
- awesome makes the same choice in its library code, not in a setting.
  When no visible client has the focus, it asks to activate the client
  focused most recently on the screen:
  <https://github.com/awesomeWM/awesome/blob/ddd835c1934e32317448ecfd8373c78441e6900c/lib/awful/permissions/init.lua#L98-L112>.
  The request goes through a signal whose default handler a config can
  replace with its own:
  <https://github.com/awesomeWM/awesome/blob/ddd835c1934e32317448ecfd8373c78441e6900c/lib/awful/permissions/init.lua#L799>.
  Both read 2026-12-22.

## Alternatives

**One opinionated workflow, with a few options.** It is less code, fewer
docs and fewer tests, and many window managers ship this way. It loses
because each user who disagrees has to patch the window manager, and the
owner, the first user, is one of them.

**Configurability through IO hooks only, as in xmonad.** Any behavior can
be replaced by code. It loses because it conflicts with pure config
actions (ADR 0009), and a hook gives no name to the choice it makes. The
customization path keeps the hooks, pure.

**A closed sum type for every value.** Every choice can be compared with
`Eq`, and a pattern match sees all of them. It loses where the choice
picks from the model, because a choice that nobody foresaw then needs a
patch. A closed type can become a function type later, but once configs
use it, the change breaks each config that names a choice.

## Consequences

- New features add a value and a default, not a hard-coded rule.
- The docs carry a "configurable or fixed" note for each behavior.
- A function value carries a checked name (ADR 0032) beside its
  function, so a config check, the docs and a failing test can show which
  choice is set. A user's own choice names itself. The name gives `Show`
  but not `Eq`, because two functions may share a name, so tests compare
  what a choice does to a model.
- A named choice may need a fact that the public reads do not give. That
  read then joins the public API, as the order in which a tag's windows
  had the focus does for `focusRecent` (#330).
- A check refuses the public-only test suite a dependency on the private
  core. It runs when a cabal file changes. #344 builds both.
- Until `Act` and the model-event handlers exist (#52, #343), the
  configuration path is the only one.
- The test burden grows with each choice. Laws and properties over the
  values keep it in check.

## Amendments

- 2026-12-22: added the two paths to a behavior, configuration and
  customization. A value that picks from the model is a function with
  named choices, and a public-only test suite writes each again (#346).
- 2026-12-22: dropped the consequence that `Arrival` and `Borders` are
  sum types, since both are named choices now (#358, #360).
