# 13. A public repository that holds living docs only

## Status

Accepted

## Context

wmonad is planned in private notes, built mostly by agents and published
as free software. Agents read whatever is in the repository as their
instructions or as data. Stale plans and history in the repository would
mislead them, and private details must never reach a public repository.

Not contentious: issue #12 and AGENTS.md settle it. The repository is public
today.

## Decision

The repository is public from its first commit. It holds the code and the
living docs only: the design (`docs/architecture.md`), the decisions
(`docs/adr/`), the code rules (`AGENTS.md`, `docs/agents/`) and the style
rules. Plans, research notes, private details and history stay out.
History lives in commit messages, pull requests and issues.

## Evidence

- `xtask check rule-history` refuses dates, issue numbers, decision
  records and quotations in the rule files, so history cannot creep into
  the rules agents follow. It runs in the pre-commit hook and in CI.
- `docs/agents/testing.md` forbids committing real traces, logs or
  screenshots from the owner's sessions, and every committed trace must
  say `source: synthetic`.
- A private-term scan runs on the owner's machine before every push. It
  checks tracked files, commit messages and added lines. It found no hit
  on the pull requests for #11, #12, #173 and #176, 2026-12-20.

## Alternatives

**Keep the plan and research in the repository.** Everything is in one
place, and contributors see why the design is what it is. It loses
because a plan goes stale as the code moves, and an agent that reads a
stale plan follows it. The evidence that matters moves into the ADRs
instead.

**A private repository until the first release.** Nothing leaks while the
project is young. It loses because the history would have to be cleaned
before going public, and the checks against leaks would not have run
from the start.

## Consequences

- An agent can trust that what it reads in the repository is current.
- Evidence from private notes must be restated with public sources before
  it enters an ADR.
- Every push from the owner's machine runs the private-term scan.

## Amendments

- 2026-12-30: names the check `xtask check rule-history`, a mode of the
  check registry since ADR 0037 (#651).
