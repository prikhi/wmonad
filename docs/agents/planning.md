# Planning: issues from claim to close

Read this before you claim, file, triage, block on, finish or close an
issue. A milestone's close and its dogfooding sheet are in
`milestones.md`.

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
equal issues, pick the lowest issue number. The earliest open milestone is
the active milestone.

Take small product fixes as a batch: pull the ready small issues of one
area together, work them as one change and open one pull request.

One issue, or one batch of small issues, per branch and worktree.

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

- **Check the premises first.** Before you write code or run a spike,
  check that the reason for your issue still holds, and the facts it
  rests on. Read the ADR or the source it cites, and the code and rule
  files as they are now: later work may have done what the issue asks
  another way. Run a small test when a claim has no evidence.
- **When the reason or a fact fails that check,** ask the owner in your
  session and stop. File an issue for each later issue that the answer
  changes.
- **Give each behavior a source.** A behavior is something a user sees,
  such as what a key does, where a window lands, a default or a policy.
  Its source is an ADR, a line of `docs/architecture.md` or a rule file,
  an issue that states the behavior outright, or the owner's ruling. A behavior with no source is a question for the
  owner, as below.
- **Read what wmonad replaces.** Before you pick a default, read how
  xmonad and awesome behave today, in their source. Read the owner's
  public configs of both as well. An ADR or a ruling wins where they
  differ. Say where wmonad differs on purpose.
- **Make each behavior a config value** with a default. If it must be
  fixed, say why in the docs that describe it
  (`docs/adr/0015-behavior-is-a-config-value.md`).
- **A value that picks a window, a tag or an output** is a function over
  the public reads. Each choice that the library offers is a value of
  that function with a checked name beside it. A choice that needs a
  private read shows a missing public one: make it public.
- Stay inside the issue's acceptance criteria and its out-of-scope list.
  The owner's agents fix small follow-up work they find on the way in the
  same pull request. The issue's out-of-scope list still holds. Small work
  keeps the pull request's topic and is size S at most. Work too big for
  the pull request becomes a new issue. File it, and name it in your
  report.
- **Fix the debt you find right away.** Debt is a copy of a shared
  helper, a stale line or a wrong shape. Fix it in the pull request that
  found it, root cause first. File an issue only for debt you cannot fix
  now, and take that issue next. Debt left waiting is copied by the next
  change that reads it. A stale line in a rule file goes in the session's
  rule-file pull request instead.
- **Design a kind of thing at its second instance.** A second check or a
  second protocol adapter are examples. When you add the second thing of
  one kind, propose how that kind is organized before a third one is
  built. Propose it in an ADR or a design issue.
- **Blocked:** comment on the issue with what blocks you and what you
  tried. Add the blocked-by link, and stop. Never widen the scope to get
  unblocked.
- **A question only the owner can answer:** ask it in your session, in
  one or two plain sentences, and stop. Never ask it only on GitHub.
  Contentious design choices (`docs/adr/README.md` says which), public
  names, a behavior with no source and changes to an accepted ADR are
  such questions.
  ADRs are the one-page decision records in `docs/adr/`.
- **Before you ask:** search the rule files, `docs/architecture.md` and
  the ADRs for the line that decides it. When one does, follow it and
  cite it instead of asking.
- **A ruling covers its edits:** a ruling also covers the mechanical edits
  it needs. For example, the owner rules that a module may be imported only
  from its own tree. That ruling also covers the check's self-test case
  for the rule. Make such edits without asking again.
- **While you wait for the answer:** you may add `S-needs-owner` to mark
  the issue as waiting. Remove the label when the owner answers, and
  record the answer in the issue.

## Done

- CI is green on your pull request, and the pull request merges.
- Docs change with user-visible behavior.
- A changed decision gets an amended or a new ADR, written and accepted
  as `docs/adr/README.md` says.
- Status moves to In review when the pull request opens. It moves to Done
  when the pull request merges.
- An issue closes through the pull request that says `Closes #N`.
- Some issues close through no pull request: an epic, a record, or one
  whose last pull request said `Part of #N`. Close one when every box is
  ticked and every sub-issue is closed. First check that its goal holds.
  Say how in the closing comment, and set its Status to Done.
- A milestone's close issue also waits for the owner to sign off its
  demo (`milestones.md`).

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
  GitHub allows an issue 100 blocked-by links. When the close issue has
  100, unlink its closed blockers. List them in a comment on it.
- When you reopen an issue in a milestone, make it block the close issue
  again.
- An issue that joins the active milestone after work on it began names
  its gate in one line of its body. An issue with no gate goes to a later
  milestone whose goal needs it, or to none. The gates:
  - The milestone's goal or demo needs it.
  - It blocks work in flight.
  - It sets the shape of a kind of thing that has appeared twice.
  - It fixes a pattern that agents would copy.
- Triage an issue that someone else filed in the same way.
- Close an exact duplicate with a comment that names the issue you keep.
- Close an issue that an agent filed when its cause is gone. Say why in a
  comment.
- Never close an issue that a person opened, nor one to mark work done,
  except as "Done" says.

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
