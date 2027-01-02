# Commits and pull requests

Read this before you write a commit message or open a pull request.

## The commit message

```text
Match Tags By Window Class

Tag rules could only match a window's title, so a config could not send
every Firefox window to the web tag. A rule now takes the class as well,
and configs that matched titles keep working unchanged. Closes #42
```

- The subject says what the change does. Write it in Title Case, with 72
  characters or fewer, no full stop and no issue number.
- After the subject comes a blank line, then the body, in the present
  tense.
- In the body, prose says why the change is needed. A list may show what
  it changes, when there is more than a sentence's worth.
- A body that is only a list is refused.
- `Closes #N` or `Fixes #N` goes in the body.
- A change that breaks configs says so in the body, in plain words. Say
  what breaks and what a user must change.
- The author is the human who runs the agent. The owner's agents commit
  as the owner.

The commit-msg hook checks the form, and its message says what to fix. It
leaves merge commits and `fixup!` commits alone. To check another message,
run `cargo run -q --locked -p xtask -- check commit-msg <file>`.

## One topic per pull request

Pull requests are squash-merged. Each one becomes one commit on `master`,
with the message you give the merge. So a pull request holds one topic:
its purpose at the level the owner reviews it. Examples are one feature, a
batch of small fixes in one area, or a session's rule-file fixes.

Several small edits of one purpose belong together, so never open one
pull request per edit or per ruling. Split a pull request only where a
part needs a different review focus or must be revertable on its own.

Never mix a refactor with a change in behavior, with one exception: debt
that the change found and touches, such as an existing helper moved into
a shared module to reuse it. That fix goes in a commit of its own.

A change keeps its parts together in one pull request, such as both
languages of a protocol change (`protocol.md`). Small follow-up work found
while working rides in the pull request that found it (`planning.md`,
"While you work"). One issue may take several pull requests.

Rule-file fixes go in a pull request of their own, one per session
(`maintaining-rules.md`).

## Changelog fragments

A pull request that changes what users can see adds a fragment: one
small file in `changelog.d/` that tells users about the change. A pull
request that edits a path the changelog check calls user-facing, but
changes nothing users can see, adds an `internal` fragment that says why.
Any other pull request adds none. `changelog.d/README.md` says how to
name and write a fragment.

## The owner's agents: branch, pull request, merge

Every change reaches `master` through a pull request. Nobody pushes to
`master` directly.

1. Work in your own worktree, on a branch named `agent/<N>-<slug>`. `<N>`
   is the issue number, the lowest one for a batch. A fix with no issue, such as debt you found, uses
   `agent/fix-<slug>`.
2. Before the branch's first push, tidy it with a rebase onto
   `origin/master`. Squash your `fixup!` commits in with
   `GIT_SEQUENCE_EDITOR=: git rebase -i --autosquash origin/master`.
3. Run `just check-fast`. The pre-push hook runs it again.
4. Write the message for the squash commit to `msg.txt` in your
   worktree. Follow "The commit message", and do not commit the file.
   Check it with `cargo run -q --locked -p xtask -- check commit-msg
   msg.txt`.
5. Push the branch and open the pull request with `gh pr create`. Use the
   message's subject as the title. Skip the template, which is for outside
   contributors. Put these in the body:
   - what changes for users, and why, with `Closes #N`
   - the commands you ran and their results
   - for a bug fix, the output of its test that failed before the fix
   - each behavior the change fixes for a user, as a list: its source, what
     xmonad or awesome does today, and its config value or why it is fixed
     (`planning.md`, "While you work"). Write "none" when the change fixes
     no behavior.
   - what you left out, and the issues you filed for it
   - for each new dependency, its health: last release and recent commits,
     number of maintainers, open security advisories and license. Say why
     no dependency already in use will do.
6. Wait for the report comment of CI's `report` job (`benchmarks.md`).
   Read the report whose header names your last commit.
   - Look at each benchmark that is slower than the noise in its own
     section, and at a coverage total that falls. Look too at each line
     the coverage sections list, for Rust and for Haskell. Explain each
     one in the pull request.
   - A report that says the pull request changes no code needs no
     reading.
   - If the job failed, read its log, then fix the job or ask.
   - When you push your own commits after step 7, turn the merge off
     first (`gh pr merge N --disable-auto`). Do step 6 again for the new
     report.
7. Set the pull request to merge when CI passes. Use the checked message
   as the squash commit's subject and body:

   ```sh
   gh pr merge N --squash --auto --subject "$(head -n 1 msg.txt)" --body "$(tail -n +3 msg.txt)"
   ```

8. If CI is red, fix it before any new work.
9. Once a branch is pushed, it is public. Never rebase it or force-push it
   again. To bring it up to date, merge `master` into it
   (`git merge origin/master`) and push. Fix mistakes with new commits.
   The merge commits never reach `master`, because the squash replaces
   the branch's commits with one commit.

## Outside contributors

- Open a draft pull request from your fork as soon as you start, with
  `Closes #N` in the body. The draft is your claim. The issue must be one
  that the owner accepted.
- Fill in every section of the pull request template.
- The title becomes the commit subject on `master`, so it follows "The
  commit message" above.
- A human answers review comments in their own words.

A pull request is closed without review in these cases:

- Its template is incomplete.
- Its CI is red.
- It links no accepted issue, or it widens that issue's scope.
- Its review replies are generated text.
