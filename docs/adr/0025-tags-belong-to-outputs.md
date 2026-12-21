# 25. Tags belong to outputs

## Status

Accepted

## Context

ADR 0010 gave each tag its own window order. It left open what a tag is
when there are several outputs. `docs/architecture.md` said only that
tags "carry lists of preferred outputs", and that rules return a tag
list. The model's types (issue #43) and the rules (issue #53) both need
the answer first.

The owner's xmonad config uses `IndependentScreens`: every screen has its
own `term`, `www`, `media` and the rest. The owner asked for the same
here: "each specified tag can/should be specifiable _per-output_, no?
like my xmonad config does?".

Not contentious: the owner ruled each point below in session, and the
rulings are recorded on issue #43. On rules: "put mpv in media tag of
whatever focused output", and "default of focus should follow is fine".
On outputs: "i don't want to be putting my EDID in every matching rule".
On guests: "guests separate seems like great win".

## Decision

**A tag's identity is its home output plus its name.** `www` on the left
output and `www` on the right output are two tags. The scope is a config
value with two cases. `PerOutput` is the default. `Global` gives one set
of tags that moves between outputs, as in plain xmonad, and the model
keys its tags by output and name in both cases.

A tag in the config's spec exists on every output, unless the spec
narrows its list of outputs. The number keys, `toggleTag` and the bar act
on the focused output's copy.

**A rule's target is an output selector plus a tag.** The selector is a
sum type: the focused output, the window's own output, a named output, or
the first output the tag's spec allows. A rule that names no output uses
the focused output. A rule may target a tag on another output, and it
creates that tag there if the tag is volatile. Focus follows a window
that a rule moves. Each rule can turn that off.

**The config names outputs once, and rules use the names.** The stable
identity under a name stays the EDID make, model and serial.

**A missing output keeps its tags.** A tag whose home output is not
connected lives as a guest on a connected output, and it goes home when
its output returns. A rule that names a missing output still sends the
window to that output's tag. Guests stay separate from local tags of the
same name. The number keys act on local tags, and the bar shows guests
after them. A spec tag whose only outputs are missing stays hidden until
something targets it.

## Evidence

- The owner's rulings, with the config they come from.
  <https://github.com/prikhi/wmonad/issues/43#issuecomment-7918989734>,
  read 2026-12-21.
- Two sketches of the model with tags keyed by home output and name. An
  unplug and a replug changed no window and no tag in either sketch. Only
  the table of outputs changed. The property "an unplug and a replug move
  no window" passed 2000 cases against each
  (`haskell/wmonad/core/WMonad/Core/Sketch/check.sh` at commit a70dc9f,
  on the branch `spike/43-tag-models`).
  <https://github.com/prikhi/wmonad/issues/43#issuecomment-7929376453>,
  run 2026-12-21.
- Thin: no code builds rules, guests or the `Global` scope yet. No spike
  is planned, because the rulings state what the owner wants. Tripwire: a
  property that cannot hold in the issue that builds each part reopens
  this decision. The issues are #53 for rules, #91 for missing outputs
  and #273 for the `Global` scope.

## Alternatives

**One set of tags for all outputs.** This is plain xmonad, and it needs
no output in a tag's identity. Its users know it, and a tag never needs a
host. It loses as the default because the owner's daily config gives
every screen its own tags. It stays available as the `Global` scope.

**Tag names that carry the output, such as `0_www`.** This is how
`IndependentScreens` does it, and it needs no change to the model. It
loses because rules, keys and the bar would each have to parse names.

**Merge a guest into the local tag of the same name.** The bar would
show fewer tags. It loses because the windows could not go home in their
old order. It stays possible as a config value.

## Consequences

- The model keys tags by output and name. An output's key must exist
  while the output is unplugged, so the key is not the connection.
- ADR 0010 stands: each tag keeps its own order. This record only says
  which output its "all of a window's tags live on one output" means: the
  tags' home output, which a guest tag keeps.
- An unplug moves no window. A window that was pulled to a tag of the
  lost output stays on that tag as a guest. So an unplug and a replug put
  every window back where it was, and section 10 of the architecture
  drops its rule that such a window returns home at once.
- The rules lint gains a check: a rule that targets a tag on an output
  that the tag's spec leaves out. Two tags on one output are a legal
  target. Tags on two outputs are not.
- Three points are not decided here. Issue #91 decides the config value
  that maps output names to monitors, and how a user learns an output's
  name. Issue #53 decides whether focus follows only a window that the
  user launched.
