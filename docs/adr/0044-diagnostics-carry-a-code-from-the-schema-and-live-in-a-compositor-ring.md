# 0044. Diagnostics carry a code from the schema and live in a compositor ring

## Status

Accepted

## Context

`docs/architecture.md` section 9 makes diagnostics "a separate, stronger
channel": typed values with stable codes, kept in a compositor ring that
survives WM restarts, shown on the banner when severe and mirrored into the
log. Section 2.4 gave each error a banner, at most three, bumped a banner's
counter on a repeat within 30 s, and counted warnings only in the status
feed. In section 5.1 a guard forces each
step under `try` and a time budget. Issue #50 builds them. The issues
numbered #51, #52, #53, #57 and #70 add codes or show them. Nothing yet
says what a code
looks like, or where the codes are listed so that none is reused. Nor does
anything say what makes two diagnostics the same, how large the ring is,
or what the guard's budgets are.

The owner accepted it in session (2026-12-27) after changing how it shows,
toward the "elm compiler errors" standard he set for every message. One
banner per error left a user who fixed three to find three more: "you could
get through all 3, reload, and then get 3 more to fix when you thought
you've finished already". He also asked that the stack's place be any of
nine, not only the corners. His word on the proposal, with that change:
"sure but it shouldn't just be corners".

## Decision

**Codes come from the schema.** A protobuf enum, `wmonad.diagnostics.v1.Code`,
lists every code in `protocol/`, and the generator writes it for both
languages (ADR 0007). Its numbers follow the schema's rules: never
renumbered, a removed one reserved, so a code is never reused, and
`versions.lock` holds the enum like any other message. A code shows as
`WMONAD-` and its number in four digits, such as `WMONAD-0012`, on the
banner, in the log record's `code` field and in `wmonad msg errors`. Its
documentation page names the number (#73's check holds each code to one).

**A diagnostic** is the code, a severity, what went wrong, and what to do
next, which every diagnostic must say. It may also carry a source location
(file and line) and a subject (a binding's, rule's or layout's name). It may
carry another tool's output, such as GHC's, kept in that tool's own words. There
are two severities, error and warning, which ui.md's message types call
failure and warning. A config load reports every error
it finds in one pass. Two diagnostics are the same when code, location and
subject agree: a repeat within 30 s bumps the first one's count instead of
adding another.

**On screen**, the compositor shows up to three error notices, each one
line in M1 and numbered against the total, as in "error 1 of 7". When an
error or any warning is not shown, one more notice counts them and names
the command, as in "4 more errors and 2 warnings: run `wmonad msg errors`".
Warnings show only there. The notices stack at one of nine places, top,
middle or bottom crossed with left, center or right. The place is a config
value, and the compositor keeps the last one a WM sent. Before any WM has
sent one, the compositor uses the same default the stock WM sends. A
broken build never replaces the running WM, so the last good config's
place stays. With no config, the stock WM sends the default.

**The WM sends its own** in a `Diagnostic` message on the session socket,
in the next minor version, gated on the agreed version (#640). The
compositor raises its own (a build failure, a WM crash, a protocol
mismatch) the same way. Both land in one ring in the compositor, beside
the log ring, bounded at 256 diagnostics, the oldest dropped and counted.
Each also writes one log record at its severity with the `code` field.
`wmonad msg errors` lists the ring, newest last. The schema gains
`SpawnFailed` (compositor to WM) beside `Diagnostic`, and #52's spawn sends
it.

**The step guard** forces each step under `try` and a time budget. A step
whose layout or named choice throws or passes its budget runs once more
with that subject's stand-in in its place: the stock `tall` layout for a
layout, the default choice of its kind for a choice. The window opens and
tiles, and the error diagnostic says the stand-in ran. When that run fails
in the code of another layout or choice, the failure blames and counts
that slot, and the step runs again with its stand-in added too. Each slot
is stood in once at most, so a step runs at most once more for each slot
it reaches. A choice that a command takes, such as a `RatioEdge`, has no
stand-in yet (#51). Any other step that throws or passes its budget is
dropped whole, with an error diagnostic naming the step, and so is a step
whose stand-in fails too: that failure blames none. The budget is a config
value, 50 ms by default.

A fault budget, also a config value, counts failures per slot, throws and
runs past the budget apart. A slot is a layout at its place in its tag's
list of layouts, on that tag, or a choice by its kind. A config holds one
choice of each kind. No layout is keyed by its name, so two layouts
that share a name never share a budget: names stay in what the user reads.
After 10 failures of one kind of one slot in 60 s, with one warning, the WM
quarantines the slot and runs its stand-in in its place. Pure code throws
again on the same input, so a quarantine for throws ends only at a
restart, or when the user picks that layout on that tag again. A quarantine for
runs past the budget, which load can cause, also ends when the 60 s end.
The front door builds configs with `-fno-omit-yields` so the time budget
can interrupt a loop that does not allocate.

## Evidence

- Stable codes beside the message are what the toolchains wmonad users run
  do: `ghc -fno-code Bad.hs` printed `Bad.hs:3:17: error: [GHC-88464]`,
  and `rustc bad.rs` printed `error[E0425]: cannot find function`, with
  `rustc --explain E0425` printing "An unresolved name was used." (GHC
  9.12.4 and the workspace's rustc, run 2026-12-26.)
- The time budget needs the yields. A strict `Int` loop built with `-O2
  -threaded` was not interrupted by `timeout 300000`, and still ran at
  10 s. Built with `-fno-omit-yields`, or at `-O0`, it was interrupted,
  and so was an allocating loop in every build (spike on #50,
  2026-12-26). Configs build at `-O0` today (`cli/WMonad/Cli/Build.hs`,
  `ghcFlags`), so the flag protects configs built with optimization.
- The 30 s repeat window and the error-or-warning split are section 2.4's.
  The ring's 256, the 50 ms and the 10 in 60 s are picks, not measured:
  ADR 0040 measured the slowest whole cycle of a 100-window model at
  11.4 ms at one capability. That is under the 50 ms step budget, and its
  soft deadline of 100 ms stays above both.
- Not measured: no real config has run under the guard yet, and both
  budgets are config values. Tripwire: a step of a real
  config dropped for its time budget, or a ring that drops diagnostics in
  a day's session, reopens the numbers.

## Alternatives

**No codes: the message alone, as xmonad's `xmessage` window shows a
build's text.** Simplest, and nothing to keep unique. It loses because
a key must survive a reworded message: section 9's ring, the dedup of the
banner (#57), the docs pages (#73) and `wmonad msg errors` all need one.
And a test can assert a code where a message would pin wording.

**Codes as strings in each language, such as `keymap.duplicate`.**
Readable, and no schema change. It loses because two languages would hold
two lists that can drift. And "never reused" would need a check of its
own. The schema's numbering rules and `versions.lock` already give one.

**A fault budget that only quiets a subject's diagnostics.** Less
machinery: each failing step is dropped, and a spent budget silences its
subject until the 60 s end. It loses because a dropped step is lost whole:
a window whose opening step drops never enters the model, so one broken
layout keeps every new window off the screen.

**No time budget, only the compositor's hard deadline (#56).** Less
machinery: the compositor restarts a WM that stops answering. It loses
because a restart drops the whole WM for one slow binding, where the guard
drops one step and keeps going, as section 5.1 says.

## Consequences

- Adding a diagnostic is a schema change: a new enum value, regenerated
  code, and its docs page.
- The banner (#57), the keymap's load errors (#51), actions' exceptions
  (#52) and the fallback chain (#70) each name the codes they add.
- `docs/architecture.md` section 2.4 says how the notices show, in this
  record's pull request.
- The banner (#57) picks the default place, clear of where notification
  daemons draw by default.
- The front door's ghc and stack routes add `-fno-omit-yields`. A build
  script's own flags are its own, and the docs say so.

## Amendments

- 2027-01-01: a failing layout or choice gives way to its stand-in for the
  step. A spent fault budget quarantines its slot, and the budget counts by
  slot and kind of failure, not by subject (#50, the owner's ruling in
  <https://github.com/prikhi/wmonad/issues/50#issuecomment-8276885573>).
