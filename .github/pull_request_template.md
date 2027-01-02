## Summary

<!-- What changes for users, and why, in a few sentences. The pull request
title becomes the commit subject on master: Title Case, at most 72
characters, no issue number (docs/agents/commits-and-prs.md). -->

Closes #

## Behavior

<!-- Each behavior this change fixes for a user (what a key does, where a
window lands, a default, a policy), one list item each: what decides it
(an ADR, a line of docs/architecture.md or a rule file, an issue that
states it outright, or the owner's ruling), what xmonad or awesome does
today, and the config value that changes it or why it is fixed. Write "None" and why when the change fixes no behavior
(docs/agents/planning.md, "While you work"). -->

## Commands run

<!-- Each command you ran and its result. For a bug fix, paste the new
test failing on the code before your fix. -->

```text
just check-fast
```

## Left out

<!-- What you did not do, and the issues you filed for it. -->

## Checklist

- [ ] The linked issue was accepted by the owner, and this pull request stays
      inside its scope.
- [ ] New behavior has tests; a bug fix has a test that failed before
      the fix.
- [ ] Generated files were regenerated, not edited.
- [ ] Docs describe any user-visible change.
- [ ] A change that users can see adds a fragment to `changelog.d/`.
      A change to a user-facing path that users cannot see adds an
      `internal` fragment that says why (`changelog.d/README.md` says how).
- [ ] I followed `AGENTS.md` and the `docs/agents/` files it sends this
      change to.

## AI use

<!-- Required. Tick one. -->

- [ ] An AI agent wrote some or all of this change.
- [ ] No AI was used.

Responsible human (GitHub user), who answers review comments in their
own words:
