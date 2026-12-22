# Changelog fragments

A fragment is one small file that describes one change. Each pull
request that changes a user-facing path adds its fragment here: one that
users can see, or an `internal` one that says why they cannot. At a
release, [towncrier] merges the fragments into `CHANGELOG.md` and deletes
them. One file per change means that two pull requests never edit the
same lines of the changelog. The user-facing paths are the ones that
`USER_FACING` in `crates/xtask/src/checks/changelog.rs` lists.

## Name

Name the file `<issue>.<type>.md`, for example `42.feature.md`. The issue
is the number of the issue that the pull request closes. The changelog
links to it. A change without an issue uses `+<word>.<type>.md`, for
example `+flicker.fix.md`.

The type is one of these:

| Type          | Section in the changelog | Use it for                            |
| ------------- | ------------------------ | ------------------------------------- |
| `breaking`    | Breaking changes         | a change that makes users edit their config or setup |
| `deprecation` | Deprecations             | something that still works but will go |
| `feature`     | Features                 | a new thing users can do              |
| `fix`         | Fixes                    | a bug that no longer happens          |
| `internal`    | Internal changes         | a change users cannot see, such as a refactor of the CLI's code |

An `internal` fragment says what changed and why users cannot see it, for
example "The CLI's output moves to one module. `wmonad` prints the same
text." The changelog check refuses one with fewer than five words.
Reviewers judge whether the reason is real, and whether users truly see
no change.

A change with two sides, such as a new function that replaces an old one,
gets two fragments with the same issue number: `42.feature.md` and
`42.deprecation.md`.

## Text

Write in Markdown, for users, in the present tense. Say what changed and
what a user must do, not how the code works. Wrap lines at 80 columns. A
breaking change says what breaks and how to fix a config:

````markdown
`TagRule` is now a record. A config that built it positionally must name
the fields:

```haskell
rule = TagRule {matchClass = "firefox", toTag = "web"}
```
````

## Commands

```sh
towncrier create 42.fix.md --content 'mod+q keeps the size of floating windows.'
towncrier check --compare-with origin/master
towncrier build --draft --version 0.0.0.1
```

The first command writes a fragment. The second fails when the branch
adds no fragment. The third prints the next release's section without
changing any file.

[towncrier]: https://towncrier.readthedocs.io/
