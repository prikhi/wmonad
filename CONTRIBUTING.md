# Contributing to wmonad

Thank you for your interest in wmonad. This page tells a person how to
start. Coding agents follow `AGENTS.md` instead, which binds every agent
that works on wmonad.

## Before you start

- Work on an issue the owner has accepted. To suggest something new, open
  an issue with one of the forms first: a bug, a task or a decision.
- Read `docs/architecture.md` for the design. The decisions behind it
  are in `docs/adr/`.
- Ask in the issue if anything is unclear.
- Report a security problem privately, as `SECURITY.md` says, never in a
  public issue.

## Set up

You need Nix with flakes enabled. Then:

```sh
nix develop        # the dev shell; it also installs the git hooks
just               # list the tasks
just check-fast    # the quick checks, the same as the pre-push hook
just check         # everything CI runs on master (flake checks, every mutant)
```

## Make the change

1. Fork the repository and make a branch.
2. Open a draft pull request as soon as you start, with `Closes #N` in
   its body. The draft tells others the issue is taken.
3. Follow the rules for the code you touch. `AGENTS.md` sends you to the
   right file in `docs/agents/`, for example the Rust or Haskell rules.
4. New behavior needs a test. A bug fix needs a test that failed before
   the fix.
5. Run `just check-fast` before you push.

## The pull request

- The title becomes the commit message's subject on `master`. Write it
  in Title Case, in 72 characters or fewer, as
  `docs/agents/commits-and-prs.md` describes.
- Fill in every section of the pull request template, including the AI
  use section. Pull requests that use AI are welcome, and the template
  asks only that you say so.
- Answer review comments yourself, in your own words.

The owner merges outside pull requests once CI passes and the review is
done. A pull request with an incomplete template, a red CI or no
accepted issue is closed without review.

## License

wmonad is licensed GPL-3.0-or-later. By contributing, you agree that your
contribution is licensed the same way. Code taken from another project
must keep its copyright notice. `AGENTS.md` says which projects' code may
be adapted and which may not.
