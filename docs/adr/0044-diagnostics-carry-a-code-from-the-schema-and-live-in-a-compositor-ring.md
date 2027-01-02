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

**The step guard** forces each step under `try` and a time budget. Config
code is the code of a layout or of a named choice in the config. When a
step fails in config code, the guard tries the step again, in one of two
ways, by how the code failed. Stock code is what replaces config code: the
stock `tall` layout for a layout, and the default config's choice of the
same kind for a choice.

- **After a throw**, the step runs again with stock code in the place of
  the code that threw, and of no other code. The window opens and tiles,
  and the error diagnostic names what ran in the place of the code that
  threw. When that attempt throws in the code of another layout or
  choice, the throw blames and counts that code, and the step runs again
  with that code replaced too. Each code is replaced once at most, so a
  step runs at most once more for each code that throws in it.
- **After the first time the step runs past the budget**, wherever it
  runs past it, the step runs once more with the stock config: stock code
  in the place of each layout, on each tag, and of each choice. Only
  config code that ran past the budget counts the failure. Code replaced
  without a failure of its own counts nothing, and neither does a run
  past the budget outside config code.

A choice that a command takes, such as a `RatioEdge`, has no stock code
yet (#51). So the WM runs it as it is, in the attempt with the stock
config too, and its failures count nothing. The WM drops a step whole,
with an error diagnostic, in two cases. One is a throw outside config
code, in stock code or in a choice with no stock code. The other is any
failure of the attempt with the stock config. A failure in stock code
blames no config code. The budget is a config value, 50 ms by default.

A fault budget, also a config value, counts the failures of config code
by where the code runs, throws and runs past the budget apart. For a
layout, that is the layout at its place in the list of layouts of one
tag. For a choice, it is the config's choice of one kind, since a config
holds one choice of each kind. No layout is counted by its name, so two
layouts that share a name never share a budget: names stay in what the
user reads. After 10 failures of one kind of one layout or choice in
60 s, with one warning, the WM quarantines that code: it runs the stock
code in its place. Pure code throws again on the same input, so a
quarantine for throws ends only at a restart, or when the user picks
that layout on that tag again. A quarantine for runs past the budget,
which load can cause, also ends when the 60 s end.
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
  soft deadline of 100 ms stays above both. Each attempt at a step has a
  budget of its own, though. A step runs again once for each code that
  throws in it. The forcing of a thrown error's text gets a
  budget of its own too, so an attempt that throws can take twice the
  budget. A step can take its number of attempts times twice the budget,
  and two attempts that throw take it past that deadline. Take a step whose
  layout, or choice that has stock code, runs past the budget. It takes
  that one budget, then one attempt with the stock config, which runs
  only the library's code. So it stays near one budget, under the
  deadline. Slow code outside config code, or in a choice with no stock
  code, can run past the budget again in that attempt. Then the step
  takes two budgets.
- Not measured: no real config has run under the guard yet, and both
  budgets are config values. Tripwire: an event of a real config that
  ran the stock config for its time budget, or a ring that drops
  diagnostics in a day's session, reopens the numbers.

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

**No time budget, only the compositor's hard deadline (#56).** Less
machinery: the compositor restarts a WM that stops answering. It loses
because a restart drops the whole WM for one slow binding. The guard
that #763 built dropped only the step and kept going, and after 10 such
failures it kept the diagnostics of that layout or choice quiet. The
guard of today runs the step once more with the stock config instead, as
section 5.1 says.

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

- 2027-01-01: a failing layout or choice gives way to stock code for the
  step. A spent fault budget quarantines that code where it runs. The
  budget counts by that place and kind of failure, not by name (#50, the
  owner's ruling in
  <https://github.com/prikhi/wmonad/issues/50#issuecomment-8276885573>,
  built in #786).
- 2027-01-01: after a throw, only the code that threw gives way to stock
  code. After a run past the budget, the step runs once more with the
  stock config. Only the code that ran past it counts (#50, the owner's
  ruling in
  <https://github.com/prikhi/wmonad/issues/50#issuecomment-8288091549>,
  built in #786).
