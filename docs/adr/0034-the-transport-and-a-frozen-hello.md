# 34. The transport and a frozen hello

## Status

Proposed

## Context

The compositor and the WM talk over a socket pair that the compositor
makes and the WM inherits (ADR 0019). Before either side can read a
message, both must agree on the bytes around it and on one protocol
version. `docs/architecture.md` section 4.1 lists the transport only as
"a 4-byte length prefix", "a 16 MiB frame cap" and "magic `wmnd` plus an
envelope version". It names no byte order, no place for the magic, and
no way for a frame to say which message it holds. Section 4.2 freezes
keys 1 to 15 of `Hello`, `HelloAck` and `HelloRefused`, and puts the
runtime facts in the hello. Section 4.6 puts the clock record and
`rng_seed` there too.

Whatever a peer reads before the version is agreed can never change, so
every field there is a field each build sends and reads forever. The
risks the hello guards against are not attackers. The socket pair has no
path, and only the WM's end is inherited (`docs/architecture.md`,
"Security"). The risks are version skew between wmonad's own builds,
traces that must stay readable, the stock-WM fallback, and a WM that
someone writes in another language from the documented protocol.

Not decided yet: the owner reviews this record. In session on 2026-12-22
the owner set its bounds. On exposure: local sockets only, and remote
access through a proxy that brings its own security. On other WMs: "they
would just have to follow our documented internal protocol". On
GREASE-style junk keys: "wouldn't we just put an unspecified key in the
conformance test suite?" On the plan below: "sure sgtm".

## Decision

**Transport bytes, frozen.** Each side starts its stream with a 5-byte
preamble, once: the magic `wmnd` in ASCII, then a transport version byte,
now 1. Then come frames. A frame is a 4-byte unsigned length in network
byte order, as CBOR writes its own integers, then that many bytes of
body. The body is a CBOR array of two items: the message's type number,
then the message's map.

**Two caps on a frame's length.** A reader trusts the length to decide
what to allocate and how long to wait, so a garbled length must not make
it allocate or wait for gigabytes. A hello frame, read before any
version is agreed, holds at most 1 MiB, and that cap is frozen. Every
later frame's cap belongs to the agreed protocol version: 16 MiB from
the first version, and a minor version may raise it. A length over the
cap ends the stream.

**Types 1 to 3 are the hello, frozen.** `1` is `Hello`, `2` is `HelloAck`
and `3` is `HelloRefused`. The schema numbers every other message type,
under the protocol version, so a type the agreed version lacks is a
decode error, like an unknown variant (ADR 0007).

**The hello, frozen.** Every key of the three messages never changes
meaning, whatever its number, because a hello is read before a version
says what a key means. A key added later is `optional`, and takes a
number from 1 to 23, which CBOR writes in one byte (RFC 8949, section
3). A hello key never carries bulk data, so the hello stays far below
its cap: what is not needed to agree on a version goes in
`SessionStart`.

- `Hello`, from the WM: `1 versions`, a list of `{1 major, 2 max_minor}`,
  never empty, and `2 build`, an optional string such as the WM
  library's version and commit. `build` is for logs, the mismatch notice
  and `wmonad doctor`, and no code branches on it.
- `HelloAck`, from the compositor: `1 major` and `2 minor`, the agreed
  version: the highest major both sides list, at the lower of the two
  `max_minor` values. The compositor names only a version the WM listed.
- `HelloRefused`, from the compositor: `1 reason`, text for logs.

**The order.** The WM's runtime sends its `Hello` first thing, before any
config code runs, as it takes its socket before any config IO
(ADR 0019). The compositor decides, because it owns the fallback. It
answers with `HelloAck` and a `SessionStart` in one write, or with
`HelloRefused`, and then closes the socket and starts the stock WM. The
WM exits on end of file. The WM never refuses: a WM that cannot run
exits.

```mermaid
sequenceDiagram
    participant C as Compositor
    participant W as WM runtime
    C->>W: spawn, socket on stdin
    W->>C: preamble wmnd + 1, then Hello{versions, build}
    alt a shared major
        C->>W: preamble, HelloAck{major, minor}, SessionStart{...}
        Note over C,W: every later message uses the agreed version
        W->>C: first ordinary message, with its log directives
    else no shared major
        C->>W: preamble, HelloRefused{reason}
        C->>C: close the socket, start the stock WM
    else no Hello within 2 s, or a hello that does not decode
        C->>C: a failed WM start: the fallback chain
    end
```

**A failed hello is a failed start.** The `Hello` must arrive within the
existing 2 s hard deadline after the spawn, and it must decode. If it
does not, that counts as a failed WM start, as a crash does. The
fallback chain follows (`docs/architecture.md` section 2.4, and ADR 0008
during probation).

**What is not frozen.** `SessionStart`, from the compositor after an Ack,
is an ordinary message under the agreed version. It holds the clock
record, `rng_seed`, the session's runtime facts and the spawn generation.
Runtime facts are typed fields, such as whether XWayland runs, and grow
by minor versions. A minor version gates schema elements, and a runtime
fact tells what this session has. Neither stands in for the other. The
WM's log directives go in its first ordinary message.

**A CBOR profile for every reader and writer.** A writer sends definite
lengths, the shortest head for each integer, and each float at its
declared width. A reader skips a key it does not know at any depth,
accepts indefinite lengths, and refuses a key given twice. Both of
wmonad's readers keep this today, pinned by their shared tests (#363).

**Conformance.** The shared vectors (#19) hold hellos that are never
edited, and messages with unknown keys of every CBOR type for a reader to
skip. A check fails if a key of the three hello messages, or a type
from 1 to 3, changes.

## Evidence

- The owner's bounds above, in session on 2026-12-22.
- `docs/architecture.md` 6.4: "The WM then runs at the highest shared
  versions." An old compositor that keeps running reads only what it
  knew when it was built. So the WM's list of versions must be there from
  the first build. Read 2026-12-22.
- RFC 8949 section 1.2: "All multi-byte values are encoded in network
  byte order". The length prefix follows CBOR's own order.
  <https://www.rfc-editor.org/rfc/rfc8949.txt>, read 2026-12-22.
- How other protocols shaped their handshakes, read 2026-12-22. X11's
  connection setup fixes a byte order and a major and minor version, and
  the protocol grows through extensions found with `QueryExtension` (<https://xorg.freedesktop.org/archive/X11R7.7/doc/xproto/x11protocol.html>).
  QUIC freezes only a version field and a few header bits
  (<https://www.rfc-editor.org/rfc/rfc8999.html>). TLS 1.3 negotiates
  from a list the server picks from, and "MUST only select a version of
  TLS present in that extension"
  (<https://www.rfc-editor.org/rfc/rfc8446>, section 4.2.1). OpenSSH
  parses peers' version banners to switch bug workarounds on, so an
  identity string gets branched on unless a rule says no
  (<https://raw.githubusercontent.com/openssh/openssh-portable/master/compat.c>).
  LSP has "no version handshake" and exchanges capabilities instead
  (<https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#initialize>).
- The two readers agree on the CBOR profile: the shared byte tests of
  #363 in `crates/wmonad-proto/src/tests.rs` and
  `haskell/wmonad/test/ProtocolTest.hs`.
- Thin: no hello exists in code, so the 2 s deadline is not measured
  against a real WM start. Tripwire: #15's hello goldens and the first
  spawn test (#22) measure the time from spawn to `Hello`.

## Alternatives

**The hello as architecture 4.2 drafted it:** clock, `rng_seed` and the
runtime facts frozen in the hello. One message fewer. It loses because
each of those keys would be sent forever in today's types, and the clock
record's type is not designed yet. Nothing needs them before the version
is agreed.

**One version, not a list.** A single `{major, minor}` is simpler. It
loses because a list added later is invisible to a compositor built
before it, and section 6.4's usual case is exactly that compositor.

**Both sides send a `Hello` at once.** No side waits on the other. It
loses because only the compositor decides, so its own `Hello` would
carry nothing the Ack does not.

**Junk keys in every hello, as TLS's GREASE does**
(<https://www.rfc-editor.org/rfc/rfc8701.html>), so every reader keeps
skipping. It loses because both of wmonad's readers come from one
generator and run the shared vectors, and a WM written by someone else
can run them too.

**A feature list, an extension mechanism.** It suits a standard with
many independent implementations, as Wayland has. It loses because this
protocol has one compositor and one WM library, and typed fields under
the version say the same thing.

**One cap for every frame, frozen at 16 MiB.** It is one number. It
loses because a version that needs bigger frames would then need a new
transport version, and only the hello is read before a version is
agreed. A hello cap as small as 64 KiB was weighed too: a reader
allocates only the length it is sent, so headroom costs nothing in normal
use, and 1 MiB leaves room for keys 3 to 15.

## Consequences

- `docs/architecture.md` follows once this is accepted: section 2.2 step
  4, the `wmonad msg version` line in section 3, 4.1, 4.2's runtime
  facts and golden bytes, 4.6's clock and seed, and the log directives
  in section 9. So do `docs/agents/protocol.md`, ADR 0012's wording and
  the comment in `WMonad.Core.Random`.
- #15's third slice writes `Hello`, `HelloAck`, `HelloRefused` and
  `SessionStart` in the schema, and the generator learns the frame type
  numbers.
- The protocol reference page (M2) documents the transport, the CBOR
  profile and the hello, for anyone who writes a WM.

## Amendments

- 2026-12-22: a frozen 1 MiB cap for hello frames and a versioned cap,
  16 MiB at first, for every later frame, in place of one frozen 16 MiB
  cap. Every key of the hello messages is frozen, not keys 1 to 15, and a
  new one takes a number from 1 to 23. Asked of the owner in session
  (#369).
