# UI rules

Read this before you draw anything on screen or write a message a user
reads: borders, the bar, the prompt, the error banner, popups, notices.

A UI rule is a configurable default, unless it protects correctness or
safety. So this file has two lists. The fixed rules hold whatever a user
configures. Each default names the config value that changes it. Config
value names here are the design. Where the code differs, the code is the
truth.

## Fixed rules

Each rule says why it is fixed.

- Strip control bytes from foreign text before you style or draw it.
  Window titles, app IDs and status text from programs are foreign text.
  A title must never inject styling or move the cursor.
- Check that a glyph a user configures fits its slot: one character, one
  cell wide in the font. Layout math breaks if it does not.
- Report every config error in one pass. Each error names the key, the
  value and the accepted forms. A user who fixes one error must not
  discover the next one only on the next reload.
- An error or refusal names the fact, its context (the file, line or key)
  and what to do next. Show output from another tool, such as GHC, in its
  own words inside wmonad's frame. Never dump a raw value.
- A message carries its severity in its type, not only in its color:
  failure, warning, notice or success.
- Never show internal identifiers to users: window ids, protocol sequence
  numbers, socket fds.
- A long operation, such as the rebuild on mod+q, shows each stage as it
  runs and closes each stage with its result and duration. A failure
  shows after the progress line, never over it.

## Defaults

Each default names its config value. The owner's taste sets the values.

- `theme.palette`: one palette shared by borders, the bar, the tray area,
  the prompt, the banner and popups. Default: molokai on `#1B1D1E`, with
  magenta `#F92672` in the prominent roles. A surface may override any
  color.
- `theme.mono`: a colorless fallback. Color adds meaning but never
  carries it alone. Default: focus and chips in reverse video, the rest
  plain.
- `theme.contrast`: text must clear WCAG contrast 4.5 against its
  background, dim text 3.0. Default: the shipped theme passes, and a user
  theme below a floor gets a warning that names the role and its ratio.
  The user can turn the warning off.
- `bar.chip`: how the current tag shows. Default: filled, black on
  magenta. Other values: underline, foreground color only.
- `bar.separator`: none, text, an image, or an arrow wmonad draws in the
  colors of the two segments it joins. Default: text.
- `glyphs`: the glyph set for markers. Default: the set the configured
  font covers. Glyphs only decorate, so the ASCII set loses nothing.
- `surface.ground`: each surface paints its whole background. Default: on.
- `truncate.marker`: default `...`.
- `truncate.end`: which end of a cut line goes. Default: the tail for
  titles, the head for paths, so `...deep/leaf` keeps the leaf.
- `bar.drop-order`: when the bar runs out of width, it drops whole
  segments in this order, never part of one. Default: the part you act on
  (tags, the focused title) survives longest.
- `truncate.count`: a capped list says what it left out, such as
  "+3 more". Default: on, for bar titles, completions and popup stacks.
- `popup.overflow`: a popup that is too tall keeps its title and first
  lines. Default: the tail yields.
- `paths.home`: show the home directory as `~`. Default: on.
- `rebuild.detail`: how much the rebuild banner says. Default: one line
  per stage.

## Words

- Say "focused" for the window or row under focus, never "selected".
- An empty result has a shape: lowercase and in parentheses, such as
  `(no matches)`.

## Discoverable by design

Everything wmonad binds or draws must be listable from the config itself.
The first use is a keybindings overlay generated from the bind table. It
is low priority and comes in a late milestone. Until then, keep bindings
and markers as data that such a view can read.

## Later, with their feature

These rules apply when wmonad gets the feature. Copy the rule into that
feature's issue:

- A modal names the thing it acts on, and acting on it never follows
  focus that moved after the modal opened.
- A prompt with choices shows its valid answers. Enter never confirms
  something destructive by default.
- A counter such as `3/12` never lies about what it counts.
- A bar slot that a user action fills keeps its width, so the bar never
  reflows under the user's hand.
