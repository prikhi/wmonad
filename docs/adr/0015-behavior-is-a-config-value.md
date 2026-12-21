# 15. Behavior is a config value

## Status

Accepted

## Context

wmonad replaces a long-lived, much-edited xmonad config. Its users change
how their window manager behaves, try it, and change their minds. A
window manager that fixes one workflow forces a fork or a patch for each
of those changes.

Not contentious: the owner ruled in session that behavior is configurable and
the docs mark it: "important to highlight what is configurable/fixed".

## Decision

Each behavior that a user may want to change is a config value, often a
sum type with one constructor per choice, never one fixed workflow. The
library provides actions and default values, and the default config only
wires them up. The docs mark each behavior as configurable, naming the
value, or as fixed, saying why it is fixed.

## Evidence

- xmonad already works this way for its core choices. Its `XConfig` record
  carries the border colors, the terminal, the layout hook, the manage
  hook and the event hook as plain fields.
  <https://raw.githubusercontent.com/xmonad/xmonad/master/src/XMonad/Core.hs>,
  read 2026-12-20.
- The owner's own config changes often, and its uncommitted experiments
  are what runs day to day. The reason given for this ADR is the ability
  to change a behavior, test it and change it back without a patch.

## Alternatives

**One opinionated workflow, with a few options.** It is less code, fewer
docs and fewer tests, and many window managers ship this way. It loses
because each user who disagrees has to patch the window manager, and the
owner, the first user, is one of them.

**Configurability through IO hooks only, as in xmonad.** Any behavior can
be replaced by code. It loses because it conflicts with pure config
actions (ADR 0009), and a hook gives no name to the choice it makes.

## Consequences

- New features add a value and a default, not a hard-coded rule.
- The docs carry a "configurable or fixed" note for each behavior.
- The test burden grows with each choice. Laws and properties over the
  values keep it in check.
