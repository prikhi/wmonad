# 21. The WM's runtime writes its effects with effectful

## Status

Accepted

## Context

The WM's runtime does IO: it reads and writes its socket, queues log
records, keeps time budgets and runs `runIO` tasks on their own threads.
`docs/agents/haskell.md` asks for "effects as small capability classes",
the mtl style, but no ADR argued that choice. The owner's recent projects
use effectful. Every runtime module builds on this choice, so it comes
before the runtime loop grows.

An earlier draft of this ADR proposed records of IO functions. It rested
on an unmeasured claim that the runtime stays a thin shell, and it
weighed speed and dependencies over correctness and testability. The
owner chose effectful in session after weighing the comparison below:
"are the effectful ergonomics better, even though perf takes a hit? is it
easier to write correct, more easily testable code?". Asked whether to
rewrite this ADR for effectful and mark it Accepted, the owner answered
"ok, you can rewrite".

## Decision

Each runtime capability, such as the socket, the log queue and the
clock, is an effectful effect with dynamic dispatch. Each has an IO
interpreter and a pure test double. A function's type lists the effects
it uses, and the compiler holds it to them. Static dispatch is for
effects that never need a double, such as state inside one interpreter.

Runtime code starts a thread only with `Effectful.Concurrent` from the
`effectful` package, never with `Control.Concurrent.forkIO` or by
unlifting `Eff` to `IO`. A forked thread gets a copy of its parent's
environment, so state that threads share lives in STM, never in a static
state effect. The effects stay inside `wmonad:runtime`,
so no effect library appears in public types (architecture section 5.1).

## Evidence

- A runtime slice (a socket, a log and a clock, with a loop that drops a
  step over its time budget) written with effectful and with records of
  IO functions. One hedgehog property passed 1,000 cases against each.
  <https://github.com/prikhi/wmonad/issues/219#issuecomment-7903431122>,
  run 2026-12-21.
  - The same property passed both. A test's assertions do not depend on
    the style, so neither style makes a test stronger.
  - effectful's doubles are pure (`runPureEff`), so a property needs no
    IO or threads. The record doubles needed STM state in IO.
  - effectful's `step` has the type `(Socket :> es, Log :> es, Clock :>
    es) => ...`, which the compiler enforces. The record version runs in
    `IO`, so its record arguments limit its IO only by convention, and
    each call passes `sock lg clock` on.
- A loop of 10,000 cycles of two effect calls: 113 µs with records,
  119 µs with mtl, 638 µs with effectful, against 5.94 ms for 10,000
  socket-pair round trips (`./bench --stdev 2 +RTS -T`). mtl took 557 µs
  without an `INLINABLE` pragma on the loop.
  <https://github.com/prikhi/wmonad/issues/219#issuecomment-7902751913>,
  run 2026-12-21.
- effectful-core 2.6.1.0's haddock for `UnliftStrategy`: with
  `SeqUnlift`, the default, "Any attempt of calling the unlifting
  function in threads distinct from its creator will result in a runtime
  error." `Effectful.Concurrent.forkIO` clones the environment before it
  forks: <https://github.com/haskell-effectful/effectful/blob/master/effectful/src/Effectful/Concurrent.hs>,
  read 2026-12-21.
- effectful-core depends on 10 packages, five of which do not ship with
  GHC: monad-control, primitive, strict-mutable-base, transformers-base
  and unliftio-core (`ghc-pkg field effectful-core depends`). One
  maintainer wrote 677 of its commits. A module compiled in about 255 ms
  with effectful, against 100 ms with records (`ghc -O1 -fforce-recomp`,
  five runs), and needs `TypeFamilies`.
- effectful's README: it supports "statically (implementation determined
  at compile time) and dynamically (implementation determined at run
  time) dispatched effects".
  <https://github.com/haskell-effectful/effectful/blob/master/README.md>,
  read 2026-12-21.

## Alternatives

**Records of IO functions, and no effect library.** It is the least
machinery: the fastest, the shortest code, no new package. It loses
because a function in `IO` can do any IO whatever records it gets, so
the compiler checks nothing about capabilities. Every capability is also
one more argument through every call, and the doubles need their own
state in IO.

**Capability classes (mtl style), as `haskell.md` says now.** mtl ships
with GHC, and its types restrict IO the way effectful's do. It loses
because each test double needs a newtype and an instance per class, and
its speed depends on an `INLINABLE` pragma that no check enforces.

## Consequences

- `haskell.md` says "effects as effectful effects, each with a pure
  test double" instead of "small capability classes", in a rule-file
  pull request of its own.
- The runtime adds `effectful-core` and `effectful` when its first
  effect lands. Each effect comes with its IO interpreter and its double.
- An hlint rule bans `Control.Concurrent.forkIO` and every function that
  unlifts `Eff` to `IO` (the `withEffToIO` and `localUnlift` families,
  `withRunInIO`) in `wmonad:runtime`, and tests start the runtime's real
  threads.
- `docs/architecture.md` section 3 names effectful for the runtime.
- Each effect call costs about 25 ns more than a record call. A
  manage-cycle benchmark (#149) shows whether that ever matters.
- The Act extension design in M1 is not decided here. If it wants effect
  rows in public types, it needs an ADR that changes section 5.1.
