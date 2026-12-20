# Planning: issues from claim to close

Read this before you claim, file, triage, block on, finish or close an
issue.

## Pick an issue

The wmonad GitHub Project is the work queue. Several agents can work at
once, so each agent picks its own issue and claims it.

An open issue is ready for work, except in these cases:

- It is an epic that is not yet split into tasks.
- An open issue blocks it.
- It has the `S-needs-owner` label or the `S-needs-triage` label.
- Its Status is not Todo.

If the owner names an issue, work on that issue. If not, pick the ready
issue in the earliest open milestone with the highest Priority. Between
equal issues, pick the lowest issue number.

One issue, one branch, one worktree.

## Claim

Every one of the owner's agents acts as the owner's account. So "assigned
to me" cannot tell two agents apart. The claim comment does.

1. Post a comment that starts with `Claimed by session <name>` and names
   your branch.
2. Assign the owner, and set the issue's Status to In progress.
3. Read the issue's comments again. If an earlier claim comment from
   another session exists, delete your claim, set nothing else, and pick
   again.

Outside contributors claim an issue with a draft pull request that has
`Closes #N` in its body.

## While you work

- **Check the premises first.** Before you write code, check the facts
  your issue rests on: read the ADR or the source it cites. Run a small
  test when a claim has no evidence. If the evidence contradicts the
  issue, ask the owner in your session and stop. File an issue for each
  later issue that the answer changes.
- Stay inside the issue's acceptance criteria and its out-of-scope list.
  Anything else you find becomes a new issue. File it, and name it in
  your report.
- **Blocked:** comment on the issue with what blocks you and what you
  tried. Add the blocked-by link, and stop. Never widen the scope to get
  unblocked.
- **A question only the owner can answer:** ask it in your session, in
  one or two plain sentences, and stop. Never ask it only on GitHub.
  Design choices, public names and changes to an ADR are such questions.
  ADRs are the one-page decision records in `docs/adr/`.
- **While you wait for the answer:** you may add `S-needs-owner` to mark
  the issue as waiting. Remove the label when the owner answers, and
  record the answer in the issue.

## Done

- CI is green on your pull request, and the pull request merges.
- Docs change with user-visible behavior.
- A changed decision gets a new or superseding ADR in `docs/adr/`. Agents
  propose ADRs. The owner accepts them.
- An ADR gives its evidence: sources with the date you read them, or
  measurements. It argues the simplest alternative at its strongest and
  says why it loses. Thin evidence gets a spike issue before code relies
  on the decision.
- Status moves to In review when the pull request opens. It moves to Done
  when the pull request merges.

## Filing and triage

Agents file and tidy the issues they find, so the owner never has to.

- Search first (`gh issue list --state all --search ...`). Comment on an
  existing issue rather than filing a duplicate.
- Link a new issue from the issue or pull request that found it.
- A new issue starts with the `S-needs-triage` label. Remove the label
  when the issue has all of these:
  - an issue type: Task, Feature, Bug, Spike or Decision
  - an `A-*` area label
  - the milestone whose goal needs it, if there is one
  - a place in the wmonad Project, with Status, Priority and, for a task,
    Size
- An issue you add to a milestone also blocks the milestone's close issue.
- Triage an issue that someone else filed in the same way.
- Close an exact duplicate with a comment that names the issue you keep.
- Close an issue that an agent filed when its cause is gone. Say why in a
  comment.
- Never close an issue that a person opened. Never close an issue to mark
  work done: the merged pull request does that.

## Where each fact lives

| Fact                                        | Where                                   |
| ------------------------------------------- | --------------------------------------- |
| Milestone                                   | the GitHub milestone                    |
| Kind of work                                | the issue type                          |
| Area, risk, waiting (`A-*`, `R-*`, `S-*`)   | labels                                  |
| Epic and its tasks                          | sub-issues                              |
| Order of work                               | blocked-by links                        |
| Status: Todo, In progress, In review, Done  | the Project's Status field              |
| Priority: P0 to P3                          | the Project's Priority field            |
| Size: S or M (L means split it first)       | the Project's Size field                |
| Related, neither blocking nor contained     | a `Related: #N` line in the body        |

What each priority means:

- P0: it breaks the owner's daily session, loses data or is a security
  hole.
- P1: the current milestone's demo needs it.
- P2: the next milestone or two need it.
- P3: accepted, with no date.

## Friction

File a `friction` issue when something surprised you, a doc was wrong, or
a check failed and you think it should not have. Use the friction form's
headings. If a rule file was wrong, fix it too (`maintaining-rules.md`).

A cause that comes back climbs from prose to a check:

1. A rule in a rule file.
2. A check that fails on its own.
3. Then the prose goes, because the check's message carries the rule.

A new or changed check is code, so it goes through an issue.

## Milestones

M0 to M4b together are the MVP: the build that the owner uses every day.
M4 comes in two halves: M4a (on the metal) and M4b (daily driver).

A milestone closes when the owner signs off its demo and has dogfooded the
build. The research milestones R1 to R4 hold spikes. A spike is a short
experiment that answers one question. It ends in an ADR, not in code.

## Quality pass at each milestone's close

Each milestone has a close issue, `Close M<N>: ...`. Every other issue in
the milestone blocks it, so it runs last. It runs this pass, the rule-file
review in `maintaining-rules.md` and the dogfooding sheet below.

The pass covers the whole codebase, because code written by agents decays:
less refactoring, more duplication, rising complexity. It files issues for
what it finds and fixes nothing itself. It records the milestone's size and
complexity numbers as the next pass's baseline.

The lenses, most valuable first:

1. Hotspots: code that is both complex and changes often, from the git
   history. Look there first. Leave quiet code alone, even if it is ugly.
2. Change coupling: files that always change together, mostly across the
   Rust and Haskell boundary. It shows a missing abstraction or
   architecture drift.
3. Rules as checks: every rule that exists only as prose gets a check, or
   an issue to build one. Check `docs/architecture.md` against the code.
4. Decay numbers: duplicated code, refactored lines against added lines,
   and lint and complexity counts, each against the last milestone.
5. Performance: benchmark history across the milestone, with a noise
   threshold. It catches slow drift that one pull request does not show.
6. Configurability: behavior that got hard-coded but should be a config
   value.
7. Stability: flaky or slow tests, mutants that survive, and crashes and
   banners seen while dogfooding.
8. Dead code and dependencies: unused code, risky code without tests,
   and outdated, vulnerable or unused dependencies.
9. What users see: messages against `ui.md`, configs that broke, and
   whether each deprecation was announced.

## Dogfooding

Dogfooding means the owner runs the milestone's build on their own
machine, for their own work. It is not the demo and not a test run, so no
agent can do it for them.

- In the close issue, give the owner the sheet below, filled in from the
  dogfooding checklist in the GitHub milestone's description.
- Never tick a dogfooding item. Never write that you dogfooded. Never tick
  an item that needs the owner's hardware.
- You may run the automated demo. Report it under its own heading,
  "Automated demo".

```markdown
# Dogfooding <milestone>: <name>

Build: <commit>. Run it with: <command>. Logs: `wmonad log`.
Suggested length: <for example, one working day nested>.

## Try in your normal work (the owner ticks)

- [ ] <item from the milestone's dogfooding checklist>

## Notes (the owner)

<what felt wrong, with the time, so the log lines can be found>
```
