# Architecture decision records

An architecture decision record (ADR) holds one decision about how wmonad
is built, the evidence behind it, and the simplest alternative it beat.
Later code builds on these decisions, so each one shows its evidence, not
only a reason. Each record fits on one page.

## Propose a decision

Write an ADR only for a decision that other code builds on and that is
costly to reverse. A smaller choice goes in the pull request body that
makes it.

1. Copy the template below to `docs/adr/NNNN-kebab-title.md`, with the
   next free number.
2. Set the status to Proposed. The next section says who accepts it.
3. Fill every section. The Evidence section gives sources, each with a
   link and the date you read it, or measurements with the command that
   took them.
4. In Alternatives, argue the simplest alternative at its strongest: do
   nothing, use something that exists, or use less machinery. Then say
   why it loses.
5. When the evidence is thin, name the spike issue that will measure it,
   or the tripwire: the event that reopens the decision. The ADR stays
   Proposed until the spike reports.
6. Name no person. Write "the owner" or "a contributor" instead.
7. Name each thing by what it is, and define a term in the sentence that
   first uses it (`docs/agents/docs-style.md`).
8. Do not keep a list that grows after the decision up to date, such as
   every check or every crate. Name where the live list is: the code, or
   the command that prints it. A list of how things stood when the
   decision was made says so.
9. Open a pull request. The ADR may come with the code it decides.

`xtask check adr` refuses an ADR that lacks a section, has an empty
Evidence or Alternatives section, or has a status this page does not
name. It also refuses an Amendments section that is not a list of dated
items. It runs in the pre-commit hook and in `just check-fast`.

## Accept or reject a decision

The owner decides only contentious decisions. A decision is contentious
when a strong alternative still stands, when it changes something the
owner decided, or when it carries a cost or risk the owner has not
weighed.

- **Not contentious:** the agent sets the status to Accepted. The Context
  ends with a line that starts "Not contentious:" and says why: it quotes
  the owner's ruling, or names the issue or design text where the
  decision was settled and says that nothing contests it. Such an ADR may
  land as Accepted in its first pull request.
- **Contentious:** the agent asks the owner in session with a short
  digest. The digest gives the decision, the strongest alternative and
  why it loses, and what would reopen the decision. The owner accepts or
  rejects it. When the owner accepts the decision in session, the ADR
  lands as Accepted in its first pull request, unless its evidence is
  thin. Its Context quotes the acceptance.
- **Thin evidence:** an ADR that waits on a spike stays Proposed until
  the spike reports, whoever accepts it.
- **Added after the acceptance:** the owner accepts what the digest
  showed. A decision, an alternative or a claim that the agent adds or
  changes afterwards goes back to the owner in session before the pull
  request opens. This covers an answer to a review finding too. Without
  the owner's word on it, the ADR lands as Proposed.

A rejected decision gets the status Rejected, and the record stays as the
reason the idea was dropped. A later change of status may come with the
pull request that causes it.

## Change a decision

**Amend it in place** when the decision stands and part of the record is
wrong or out of date: a reason, a fact, a detail of the decision.

1. Ask the owner in session, as for a contentious decision. When the
   owner already ruled in session on the change, that ruling is the
   answer: amend the record to match it, and add nothing it did not rule
   on. The commit message says what changed and why, and it quotes the
   owner.
2. Edit the text where it is wrong, so that the record always reads as
   the decision of today. Keep no old wording: git has it.
3. Add one line to an `## Amendments` section at the end of the record,
   with the date, what changed and the pull request:

   ```markdown
   ## Amendments

   - 2026-12-22: corrected why a library was not taken (#310).
   ```

**Write a new ADR** when the decision itself is replaced. Its Context
names the old record. The same pull request sets the old record's status
to "Superseded by NNNN", with the new number.

An amendment, like a new ADR, may come with the code it decides.

## Template

```markdown
# NNNN. Title in sentence case

## Status

Proposed

## Context

The problem, and the facts that force a decision now.

## Decision

What wmonad does, in one or two paragraphs.

## Evidence

- A source: what it shows. <https://example.org/page>, read YYYY-MM-DD.
- A measurement: the number, and the command that produced it.
- Thin evidence: the spike issue or the tripwire that reopens this.

## Alternatives

The simplest alternative, argued at its strongest, and why it loses.
Other options, each with the reason it loses.

## Consequences

What gets easier, what gets harder, and what later work must follow.
```
