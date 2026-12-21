# 21. The WM's runtime passes its IO as records of functions

## Status

Proposed

## Context

The WM's runtime does IO: it reads and writes its socket, queues log
records and runs `runIO` tasks with a timeout. `docs/agents/haskell.md`
asks for "effects as small capability classes", the mtl style, but no ADR
argued that choice. The owner's recent projects use effectful, and the
owner expects it to help testability.

Every runtime module builds on this choice, so it comes before the
runtime loop grows. Two design lines bound it. Section 5.1 of the
architecture keeps all decisions in the pure `update` and says "No effect
library appears in public types". Section 12 keeps community extensions
pure. So the choice concerns only the runtime's own code.

## Decision

Each IO capability of the runtime is a record of IO functions, such as a
socket record with `receive` and `send`. The `Logger` that runtime code
logs through is one of them. A function gets the records it needs as
arguments. Each record has a test double over STM state, in the test
suite. The runtime uses no effect library and no capability classes.

`haskell.md` changes to say this once the ADR is accepted.

## Evidence

- A spike wrote one manage-cycle loop three ways: a record of IO
  functions, an mtl class and an effectful effect. Each has an IO
  interpreter and a test double, built on GHC 9.12.4 with `-O1`.
  <https://github.com/prikhi/wmonad/issues/219#issuecomment-7902751913>,
  run 2026-12-21.
  - Cost of 10,000 cycles of two effect calls (`./bench --stdev 2 +RTS
    -T`): 113 µs as records, 119 µs as mtl, 638 µs as effectful. For
    scale, 10,000 socket-pair round trips took 5.94 ms.
  - mtl is fast only with an `INLINABLE` pragma on the polymorphic loop.
    Without it the same run took 557 µs. The package turns off GHC's
    missed-specialization warnings, so only a benchmark would notice.
  - Test doubles, 10,000 cycles: 123 µs as records (in IO), 103 µs as
    mtl and 354 µs as effectful (both pure).
  - Compile time per module (`ghc -O1 -fforce-recomp`, five runs): about
    100 ms as records, 175 ms as mtl, 255 ms as effectful. Code lines:
    27, 36 and 37.
  - Under GHC2024 alone, the records and mtl versions compile. effectful
    needs `TypeFamilies` for `type instance DispatchOf`: "Illegal family
    instance for DispatchOf" (`ghc -XGHC2024 -c Eff.hs`).
  - effectful's test double first failed with an "Overlapping instances"
    error that did not name the cause, until `state` and `modify` got
    type applications.
- effectful-core depends on 10 packages (`ghc-pkg field effectful-core
  depends`). Five do not ship with GHC: monad-control, primitive,
  strict-mutable-base, transformers-base and unliftio-core. One
  maintainer wrote 677 of its commits.
  <https://github.com/haskell-effectful/effectful>, read 2026-12-21.
- Thin: the spike measures one capability, and the claim that the
  runtime stays a thin shell is not measured. Tripwire: a runtime test
  that needs a double which IO and STM state cannot make deterministic,
  or a runtime function that takes more than three records. Then
  effectful's pure interpreters are the ready alternative.

## Alternatives

**effectful, with dynamic dispatch.** Its test doubles are pure, and a
function's type lists its effects, which the compiler enforces. A record
limits a function's IO only by convention, since the function still runs
in `IO`. The owner already uses effectful. It loses because the runtime
is a thin shell around the pure core, so a pure double buys little: the
record's double, in IO, was close to mtl's pure one and about three times
faster than effectful's. It adds five packages, slower compiles and the
most per-call overhead of the three. Section 5.1 also
keeps it out of public types, so it could not reach config code.

**Capability classes (mtl style), as `haskell.md` says now.** mtl ships
with GHC, its errors are clear, and its pure doubles were the fastest. It
loses because each double needs a newtype and an instance for every
class, and its speed depends on a pragma that no check enforces.

**Plain IO with no seams.** It is less code again. It loses because the
runtime could then be tested only against real sockets and clocks.

## Consequences

- `haskell.md` says "IO capabilities as records of functions, each with
  a test double" instead of "small capability classes".
- The runtime needs no new library and no language extension for this.
- A record of functions can grow by accident. Each record holds one
  capability, as each class would have.
- Nothing in a function's type stops it from doing other IO. Review
  catches that, not the compiler.
- The Act extension design in M1 is not decided here. If it wants effect
  rows in public types, it needs an ADR that changes section 5.1.
