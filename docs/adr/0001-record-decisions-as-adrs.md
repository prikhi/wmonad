# 1. Record decisions as ADRs

## Status

Accepted

## Context

wmonad is designed before it is built, and agents write most of its code.
Each agent reads only the rule files and the issue in front of it. A
decision that lives only in `docs/architecture.md` or in an old issue
thread is easy to miss, and easy to undo without seeing why it was made.

Not contentious: the owner set this process in session: "I should only decide
contentious things."

## Decision

Every decision about how wmonad is built is an architecture decision
record (ADR) in `docs/adr/`, one decision per file, in the shape that
`docs/adr/README.md` gives. Agents write ADRs. An agent accepts one that
records a decision the owner already made or that nobody contests, and
the owner decides the contentious ones. A changed decision gets a new
ADR that supersedes the old one.

## Evidence

- The ADR format comes from "Documenting Architecture Decisions". It keeps
  records for "architecturally significant" decisions, so that later
  readers avoid "either blind acceptance or blind reversal".
  <https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions>,
  read 2026-12-20.
- The evidence audit of the architecture (#146) found that most design
  decisions had no recorded acceptance, and that some rested on weaker
  evidence than the design text implied. Five of them got spikes before
  any code relied on them.

## Alternatives

**Keep decisions in `docs/architecture.md` only.** It already describes the
whole design, and one file is easier to keep current than many. It loses
because it records the result, not the evidence or the alternative that
lost. It also cannot show which parts are settled, so an agent cannot
tell a settled decision from a draft.

**Keep decisions in issues and commit messages.** They are already written
for each change. They lose because an agent has to search for them, and
nothing marks one of them as the current word on a subject.

## Consequences

- Each decision has one place to read it, with its evidence and its
  status.
- Every new decision costs a short document and a pull request.
- `xtask check adr` keeps the records in one shape, so a record without
  evidence or alternatives cannot land.

## Amendments

- 2026-12-30: names the check `xtask check adr`, a mode of the check
  registry since ADR 0037 (#651).
