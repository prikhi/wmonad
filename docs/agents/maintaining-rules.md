# Maintaining the rule files

Read this before you trim, split or fix `AGENTS.md` or a file under
`docs/agents/`. Any agent may do this work: rule files that nobody prunes
grow until agents stop reading them.

## What a rule file holds

The rules an agent follows today, each as one plain sentence that says
what to do, plus the few facts needed to follow it. Nothing about how a
rule came to be.

| Keep                                          | Move out                                  | Where it goes                       |
| --------------------------------------------- | ----------------------------------------- | ----------------------------------- |
| The rule, as an instruction                    | Why it was chosen, who asked, quotes       | the commit message, pull request or issue that changed it |
| One short example when the rule needs it       | Long examples, background, reference tables | a file under `docs/agents/ref/`, linked from the rule |
| Rules for the code as it is                    | Dates, issue numbers, phrases tied to a time | git history                          |
| A link to the one place a rule lives           | A copy of another file's rule              | nowhere: link instead                |

`xtask check rule-history` refuses dates, issue and pull request references,
records of decisions and quotations in these files. It runs in the pre-commit
hook and in `just check-fast`.

## Rules

- Keep each rule in one place, and link to it from anywhere else that
  needs it.
- Change rule files in their own pull request, never inside a feature one:
  one per session, holding every rule-file fix the session found. Its
  message says what moved where, and why.
- Trimming, merging, splitting and moving are yours to do. Once a check
  enforces a rule, delete the prose: the check's own message carries the
  rule. Ask first before you drop or loosen a rule that no check enforces. Ask
  first, too, before you change anything on the Never list in `AGENTS.md` or any
  "ask first" line.
- Name a check in a rule file only once it exists. A check you want
  is an issue, not a sentence here.
- When a rule becomes a check, prefer one the compiler enforces: a type,
  a class with a custom type error, or a clippy lint. Write an `xtask`
  check only for what needs another tool, such as ast-grep.

## When a file grows

1. Ask whether the file still holds one task. If it holds two, split it
   by task into a new `docs/agents/<topic>.md` and add a row to the
   table in `AGENTS.md`. Split by what an agent is doing ("editing the
   backend"), not by kind of rule.
2. Delete prose that a check now enforces.
3. Merge rules that say the same thing.
4. Move long examples and background to `docs/agents/ref/<topic>.md`,
   leaving one line that links to it.
5. Still too long with one task: split that task into smaller ones the
   same way.

## At each milestone's close

The milestone's close issue runs this review. Read every rule file against the code as it is. Report each file's length and
the rules that a check now enforces. Group the milestone's friction issues by
cause. For a cause filed twice or more, propose the check that would catch it.
