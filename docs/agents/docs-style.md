# Docs style

Read this before you write docs, a doc comment, a decision record or any
Markdown.

## Where docs live

- `README.md`: the front page for people who decide whether to use
  wmonad.
- `docs/architecture.md`: the design, for contributors.
- `docs/adr/NNNN-kebab-title.md`: architecture decision records (ADRs).
  Each record holds one decision and fits on one page.
- `docs/agents/`: files for agents, like this one.
- Haddock and rustdoc hold the API.

## Which standard applies

Two plain-language standards apply. Each one fits a different kind of
text. `xtask check prose` counts what can be counted: sentence length,
paragraph length in agent files, and semicolons. Its limits are 25 words
for agent files and 30 words for docs for people. Review covers the
rest.

| Text | Standard |
| --- | --- |
| Doc comments on functions, types, fields and `where` bindings | ASD-STE100 |
| Agent files: `AGENTS.md` and `docs/agents/` | ASD-STE100 |
| Module headers, `README.md`, `docs/architecture.md`, ADRs | ISO 24495-1 |

### ASD-STE100 (Simplified Technical English)

The rule numbers refer to ASD-STE100 Issue 9, Part 1.

- A sentence that tells the reader to do something has 20 words or
  fewer (rule 5.1). A sentence that describes has 25 words or fewer
  (rule 6.3).
- Write one instruction in each sentence (rule 5.2).
- Give each paragraph one topic (rule 6.5). A paragraph has six
  sentences or fewer (rule 6.6).
- Do not use the semicolon. Write two sentences instead (rule 8.1).
- In a list, each item after a colon is a new sentence with the same
  limit (rule 8.4).
- Use the active voice.

### ISO 24495-1 (plain language)

The standard asks that readers get what they need, find it, understand
it and can use it.

- Include one idea in each sentence. Keep sentences short, and vary
  their length.
- Give each paragraph one topic, and state the topic near its start.
- Use headings so readers can predict what comes next.
- Do not join sentences with a semicolon. Write two sentences instead.
- Use a list for an enumeration. Use prose to explain why.

## For every text

- Write to the reader as "you", in the present tense.
- Lead with the point: what it does, then how.
- Number the steps of a procedure. Each step is one action and starts
  with a verb.
- Define a term the first time a page uses it. Use one word for one
  thing: "tag", not also "workspace", unless you contrast with xmonad.
- Show a working example before you explain the options.
- Say plainly what is not supported yet, and link its issue.
- When you describe a behavior, say what kind it is. If it is a default,
  name the config value that changes it. If it is fixed, say why.
- Name no person. Say "the owner", or "the maintainer" on pages for
  users. Names belong only in license and copyright fields, and in
  package metadata that asks for one, such as cabal's `author` and
  `maintainer`.
- Do not use filler: "easy", "simple", "simply", "obviously", "of
  course", "please", "e.g.", "i.e.", "etc.".
- Do not use em-dashes, emoji or exclamation marks. `typos` enforces US
  spelling.

## Markdown

`markdownlint-cli2` checks every Markdown file in `just check-fast`. Its
message names the rule and the fix. Pages for people wrap prose at 80
columns and give every code fence a language. Agent files under
`docs/agents/` skip both rules, because agents read the raw text.

- A Haskell block in a doc for people is a copy of a marked region in a
  file under `docs/snippets/`. The region starts at `-- snippet: NAME`
  and ends at `-- end snippet`, and the file typechecks.
  `xtask check doc-snippets` keeps the doc and the file the same.
- Pictures come from the headless compositor in CI, not from hand-made
  screenshots. Diagrams are mermaid.
- Generated pages (config reference, CLI, protocol) are rebuilt from
  their source. Never edit them.
