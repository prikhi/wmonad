# 16. How agents work on wmonad

## Status

Accepted

## Context

Coding agents write most of wmonad, several at a time. They share one
GitHub account with the owner. They need a way to divide the work and to
ask questions. They also need to land changes without the owner merging
each one by hand.

Not contentious: AGENTS.md and `docs/agents/planning.md` settle it, from the
owner's rulings in session.

## Decision

- The owner's agents act as the owner's GitHub account.
- Each agent picks the next ready issue from the wmonad GitHub Project
  and claims it with a comment that names its session and branch.
- An agent asks the owner in its session, never only on GitHub.
- Every change lands through a pull request. The pull request is set to
  merge when CI passes, as one squashed commit.
- Outside contributors work from a fork, fill in the pull request
  template, and the owner merges their work.

(`AGENTS.md`, `docs/agents/planning.md`, `docs/agents/commits-and-prs.md`.)

## Evidence

- GitHub's auto-merge merges a pull request "once all requirements are
  met", and it is available in public repositories on GitHub Free.
  <https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/incorporating-changes-from-a-pull-request/automatically-merging-a-pull-request>,
  read 2026-12-20.
- The repository's ruleset requires a pull request and a passing `check`
  job on `master`, and allows squash merges only. Pull requests #171,
  #172, #174 and #177 merged this way on 2026-12-20, each after CI passed.

## Alternatives

**The owner reviews and merges every pull request.** It catches mistakes
that CI does not. It loses because the owner becomes the bottleneck for
work that the checks already gate, and the owner wants to answer
questions, not to merge.

**One agent at a time, with no claims.** No two agents ever collide. It
loses because independent issues would wait in line, and the Project
already says what is ready.

## Consequences

- CI is the gate, so every rule that matters must become a check.
- Claims are comments, because every agent acts as the same account.
- The owner's questions arrive in the session, where they are answered
  quickly.
