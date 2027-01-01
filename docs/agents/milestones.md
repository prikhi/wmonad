# Milestones: the close, the quality pass and dogfooding

Read this before you close a milestone or prepare its dogfooding sheet.

## Milestones

M0 to M4b together are the MVP: the build that the owner uses every day.
M4 comes in two halves: M4a (on the metal) and M4b (daily driver).

A milestone closes when the owner signs off its demo and has dogfooded the
build. The research milestones R1 to R4 hold spikes. A spike is a short
experiment that answers one question. It ends in an ADR, not in code.

## Quality pass at each milestone's close

Each milestone has a close issue, `Close M<N>: ...`. Every other open
issue in the milestone blocks it (`planning.md`), so it runs last. It runs this pass, the rule-file
review in `maintaining-rules.md` and the dogfooding sheet below.

The pass covers the whole codebase, because code written by agents decays:
less refactoring, more duplication, rising complexity. It files issues for
what it finds and fixes nothing itself. It records the milestone's size and
complexity numbers as the next pass's baseline.

Run each lens as a review of its own. Check every finding against the
code, `docs/architecture.md` and the ADRs before you file it.

File by change, not by finding. One issue holds what one pull request
would fix. Findings that one change fixes are boxes of one issue, such as
several patterns that one lint file gains. Keep each issue to one
milestone and to size M at most. A finding that an open issue's acceptance
criteria already cover goes on that issue (`planning.md`, "Filing and
triage"). Before you file, list the planned issues with the findings each
holds, and merge any two that one pull request would close.

The lenses, most valuable first:

1. Hotspots: code that is both complex and changes often, from the git
   history. Look there first. Leave quiet code alone, even if it is ugly.
2. Change coupling: files that always change together, mostly across the
   Rust and Haskell boundary. It shows a missing abstraction or
   architecture drift.
3. Design: how the code is cut up.
   - God modules: a module that holds more than one concept, or grows
     each milestone.
   - Layering: the pure core, the runtime's effects and the compositor
     each stay in their layer, and the `Internal` fences hold
     (`haskell.md`, "Design").
   - Boundaries: what each crate, package and module exports, against
     what its callers use, and the public Haskell API.
   - Abstractions: missing, leaky or premature ones, and logic repeated
     under other names, which the copy detector cannot see.
   - Consistency: one word per concept in the docs and both languages,
     and one way to handle errors, logging and config.
   - Parity: protocol types, codecs and shared rules drifting apart
     between Rust and Haskell.
   - State: states the types allow but the design forbids.
   - Failure paths: swallowed errors and panics.
   - Bounds: what blocks the event loop (`rust.md`), what each thread and
     lock holds, and each queue against architecture section 4.7.
   - Trust: input from clients, the control socket and the WM, the
     commands that are spawned, and the soundness of `unsafe` code.
   - Extensibility: how many places change to add a layout, a rule, a
     protocol message or a check.
   - Test design: tests that pin the implementation instead of the
     behavior, and tests that skip the shared test support.
4. Rules as checks: every rule that exists only as prose gets a check, or
   an issue to build one. Check `docs/architecture.md` and each Accepted ADR against the code.
5. Decay numbers: duplicated code, refactored lines against added lines,
   and lint and complexity counts, each against the last milestone.
6. Performance: benchmark history across the milestone, with a noise
   threshold. It catches slow drift that one pull request does not show.
7. Configurability: behavior that got hard-coded but should be a config
   value.
8. Stability: flaky or slow tests, mutants that survive, and crashes and
   banners seen while dogfooding.
9. Dead code and dependencies: unused code, risky code without tests,
   and outdated, vulnerable or unused dependencies.
10. What users see: messages against `ui.md`, configs that broke, and
   whether each deprecation was announced.

## Dogfooding

Dogfooding means the owner tries the milestone's new features in its
build, nested or on the metal, and checks that each one feels right. The
automated demo does not count, and no agent can do it for them.

- In the close issue, give the owner the sheet below. It lists each new
  behavior of the milestone with the keys or command that tries it. Take
  them from the milestone's issues and from the dogfooding checklist in
  the GitHub milestone's description.
- Before a large change merges, you may ask the owner to try its build,
  with a sheet of that change's behaviors alone. Leave its merge off until
  they answer. This is an option, never a required step.
- Tick a dogfooding item, or an item that needs the owner's hardware, only
  after you walked the owner through it. Quote their feedback or sign-off
  in the issue beside the tick. Never write that you dogfooded.
- You may run the automated demo. Report it under its own heading,
  "Automated demo".

```markdown
# Dogfooding <milestone>: <name>

Build: <commit>. Run it with: <command>. Logs: `wmonad log`.

## Try each new feature (the owner ticks)

- [ ] <behavior>: <the keys or command that try it>

## Notes (the owner)

<what felt wrong, with the time, so the log lines can be found>
```
