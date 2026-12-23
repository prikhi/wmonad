# 36. Copied code is found by jscpd, and master holds none

## Status

Accepted

## Context

Copies of code keep coming back. The reviews that look for them found the
same fixtures and helpers written twice, in the tests and in the checks,
several times over. A review finds a copy only after it has merged, and
only when someone runs the review.

A copy detector finds one when it is written. No such tool was in the
repository, and a check tool is a new kind of thing, so its choice needs a
record.

The owner accepted this decision in session on 2026-12-23. On the
smallest copy that counts: "50 is fine". On the packaging and the order
of work below: "our nixpkgs & your order sgtm". On a comment that
switches the tool off: "yes no switchoff, if we need one we should
re-eval our settings instead". On the floor of 5 lines: "sure, both
line count & token count can be iterated by copy counter".

## Decision

jscpd finds copied code in the Rust and the Haskell. It comes from its
own flake at a release tag, and that flake's `nixpkgs` and `crane` inputs
follow ours. Its settings are in `.jscpd.json`:

- A copy is 50 tokens or more, over 5 lines or more.
- Comments do not count, nor do imports, module headers, Rust
  attributes, Haskell pragmas and `deriving` lines.
- The five folders of generated code are left out, each by its full
  path.

`master` holds no copy. The work goes in this order, so that the check
never has copies to catch up on:

1. The tool is in the dev shell, and `just copies` lists the copies.
2. The copies on `master` are removed, in pull requests by area.
3. A flake check refuses any copy. It lands last, on a `master` that has
   none.

No comment switches the tool off for a piece of code. The check of step 3
refuses the tool's own switch-off comment anywhere in the tracked files.
A change to the ignore list in `.jscpd.json` is read in review as a
change to a check.

## Evidence

- The count on `master` at `bc756f4` by the smallest copy, with
  `jscpd -k N` and the settings above, on 2026-12-23: 262 at 20 tokens,
  117 at 30, 57 at 40, 38 at 45, 26 at 50, 7 at 70 and none at 150.
- All 57 copies at 40 tokens were read. Three are no copies: five or six
  lines where a method of one code generator ends and a method of the
  same name begins in the other, at 42, 43 and 46 tokens. None of the 26
  at 50 tokens is of that kind. A check with no way to switch it off
  must report no such fragment, so the smallest copy is 50 tokens. The
  cost is the real copies under 50, such as one error type in five
  checks at 40 tokens.
- The 5-line floor leaves out 27 more at 40 tokens and 6 more at 50, a
  mix of dense real copies and of two-line match arms and three-line
  test openings. It depends on how the formatter wraps a line.
- Tripwire for both settings: the count of copies is watched once the
  check is live. A copy that slips under them, or a fragment that is no
  copy and is refused, reopens the token count and the line floor.
- Speed: a scan of both languages took 0.03 to 0.08 s on the same day,
  timed around the command.
- PMD's CPD 7.30 refuses Haskell ("Unknown language: haskell"), and
  skipped one Rust file on a lexer error. Tried on 2026-12-23.
- The packaging, tried on 2026-12-23 with `nix flake lock` and
  `nix build` in a scratch flake at our pins. With the two `follows`,
  `flake.lock` gains four entries (fenix, rust-analyzer-src, flake-utils,
  systems), the tool builds in 162 s and its closure is 147 MiB, with
  our glibc. Without them the lock gains six, among them a second
  nixpkgs six months old.
- jscpd's flake builds with a Rust toolchain of its own, from its
  `rust-toolchain.toml` and a fixed hash:
  <https://github.com/kucherenko/jscpd/blob/v5.4.4/flake.nix>, read
  2026-12-23. A bump of our toolchain therefore does not rebuild it.
- Tripwire: a bump of our nixpkgs or crane that breaks the tool's build.
  Taking the two `follows` lines out builds it on its own pins again.

## Alternatives

**Keep finding copies by review.** It needs no tool, and a reviewer sees
copies that differ in more than names. It loses because it runs after
the merge, and its last runs found copies that an earlier run had already
listed. The tool takes under a tenth of a second on each push.

**A gate that compares a branch with `master`.** It allows the copies of
today and refuses only new ones, so it can land before any copy is
removed. It loses because it needs git history, which a flake check does
not have, so it would need a step of its own in the CI workflow. An edit
inside a known copy also reads as a new copy. Removing the copies first
needs neither.

**A committed list of known copies.** A reviewer broke it in a scratch
copy: a one-word edit inside a long copy split it in two, and the count
grew with no code copied.

**Our own package of jscpd.** It adds no entry to `flake.lock`. It loses
because it builds with our toolchain, so every toolchain bump rebuilds
its 392 crates, and the package would copy the patch step of jscpd's
flake.

**CPD.** It loses on Haskell, above.

## Consequences

- A fix that must copy five lines has no way around the check of step 3.
  The shared part goes in one place first.
- Two pieces of code that mirror each other on purpose, such as the two
  code generators, count as copies. Each such pair gets its own decision
  when step 2 reaches it.
- Until step 3 lands, nothing stops a new copy. `just copies` lists
  them, and fails while there is one.
