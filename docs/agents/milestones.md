# Milestones: the close, the quality pass and dogfooding

Read this before you close a milestone or prepare its dogfooding sheet.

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
