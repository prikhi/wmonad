# 34. The transport and a frozen hello

## Status

Accepted

## Context

The compositor and the WM talk over a socket pair that the compositor
makes and the WM inherits (ADR 0019). Before either side can read a
message, both must agree on the bytes around it and on one protocol
version. `docs/architecture.md` section 4.1 lists the transport only as
"a 4-byte length prefix", "a 16 MiB frame cap" and "magic `wmnd` plus an
envelope version". It names no byte order, no place for the magic, no
purpose for the envelope version, and no way for a frame to say which
message it holds. Section 4.2 freezes keys 1 to 15 of `Hello`,
`HelloAck` and `HelloRefused`, and puts the runtime facts in the hello.
Section 4.6 puts the clock record and `rng_seed` there too.

Whatever a peer reads before the version is agreed can never change, so
every field there is a field each build sends and reads forever. The
risks the hello guards against are not attackers. The socket pair has no
path, and only the WM's end is inherited (`docs/architecture.md`,
"Security"). The risks are version skew between wmonad's own builds,
traces that must stay readable, the stock-WM fallback, and a WM that
someone writes in another language from the documented protocol.

The owner set its bounds in session on 2026-12-22. On exposure: local
sockets only, and remote access through a proxy that brings its own
security. On other WMs: "they would just have to follow our documented
internal protocol". On GREASE-style junk keys: "wouldn't we just put an
unspecified key in the conformance test suite?" The owner then ruled on
the review's open points (below) and accepted the record in session on
2026-12-22: "and that i think brings me to accepting the ADR".

## Decision

**The magic, frozen.** Each side starts its stream once with the 4 bytes
`wmnd` in ASCII. They name the stream as wmonad's and are never changed.
A stream that does not start with them is a failed WM start for the
compositor, and the WM exits. The magic sits outside every frame, its
length and its cap. There is no transport version byte.

**The frame.** A frame is a 4-byte unsigned length in network byte
order, as CBOR writes its own integers, then that many bytes of body.
The length counts the body only. The body is a CBOR array of two items:
the message's type number, then the message's map. A zero length, bytes
after the array, an array that is not two items, or a type that is not an
unsigned integer is a decode error.

**The hello frames, frozen.** The first frame each side sends is its
hello frame: the WM's `Hello`, and the compositor's `HelloAck` or
`HelloRefused`. A first frame of any other type is a failed start. A
hello frame holds at most 1 MiB. Its framing and that cap never change,
because a hello is read before any version is agreed. Types `1`, `2` and
`3` are `Hello`, `HelloAck` and `HelloRefused`, frozen.

**Every later frame belongs to the protocol version.** Its framing and
its cap are those of the agreed major version, so a change to them is a
major change. The schema states the cap once per major, for both
directions, as the file option `wmonad.frame_cap`: 16 MiB in the first
major. It numbers every other message type with the message option
`wmonad.frame_type`. Both are part of the schema, so
`protocol/versions.lock` (#373) covers them, and a change to either
without a version bump fails. A type the agreed version lacks is a
decode error, like an unknown variant (ADR 0007). A length over a cap
ends the stream, and a frame that does not decode takes the ordinary
decode-failure path.

**The hello's keys, frozen.** A hello is read before a version says what
a key means. So every key of the three messages, and of the version
entries inside `Hello`, keeps its meaning forever and is never removed.
A key added later is `optional`, records its `since` like any schema
element, and takes a number up to 23, which CBOR writes in one byte (RFC
8949, section 3). A hello key never carries bulk data: what is not
needed to agree on a version goes in `SessionStart`.

- `Hello`, from the WM: `1 versions`, a list of `{1 major, 2 max_minor}`
  in any order, and `2 build`, an optional string such as the WM
  library's version and commit. The list is never empty and names each
  major once, or the hello is a failed start. `build` is for logs, the
  mismatch notice and `wmonad doctor`, and no code branches on it.
- `HelloAck`, from the compositor: `1 major` and `2 minor`, the agreed
  version: the highest major both sides support, at the lower of the two
  `max_minor` values. A WM exits on an Ack naming a version it did not
  list.
- `HelloRefused`, from the compositor: `1 reason`, text for logs.

**The order.** The WM's runtime sends its magic and `Hello` first thing,
before any config code runs, as it takes its socket before any config IO
(ADR 0019). The compositor decides, because it owns the fallback. It
answers in one write with its magic, `HelloAck` and `SessionStart`, or
with its magic and `HelloRefused`, and then closes the socket. A WM
exits on end of file, and on an Ack that `SessionStart` does not follow.
The WM never refuses: a WM that cannot run exits.

```mermaid
sequenceDiagram
    participant C as Compositor
    participant W as WM runtime
    C->>W: spawn, socket on stdin
    W->>C: wmnd, Hello{versions, build}
    alt a shared major
        C->>W: wmnd, HelloAck{major, minor}, SessionStart{...}
        Note over C,W: every later frame uses the agreed version
        W->>C: first ordinary message, with its log directives
    else no shared major
        C->>W: wmnd, HelloRefused{reason}
        C->>C: close the socket: a failed WM start
    else no Hello within the hello deadline, or one that does not decode
        C->>C: a failed WM start
    end
```

**A failed hello is a failed start.** The magic and `Hello` must arrive
within the hello deadline, a compositor setting of its own, 2 s from the
spawn by default. A refusal, a late hello or one that does not decode
counts as a failed WM start. A late or undecodable hello is retried at
once, as a crash is, and steps down after a run of failures. The
compositor ends a WM that missed its deadline as it ends a hung one:
SIGTERM, then SIGKILL after 500 ms. A refused WM first gets those 500 ms
to exit on its own, so that the reason it writes to its stderr is not cut
off. Only then come SIGTERM and SIGKILL. The fallback chain follows
(`docs/architecture.md` section 2.4, and ADR 0008 during probation). A
refusal steps down at once, since a retry would be refused again. It
does not mark the generation `bad`, since a matching compositor can run
it. The stock WM always matches, and if it fails too, the chain ends in
safe mode. The banner shows the mismatch notice of section 6.4.

**Mismatches are caught before a spawn.** A generation's probe (section
6.1) prints the same version list its `Hello` sends. On mod+q the
compositor checks a rebuilt generation's list before the switch. With no
shared major, the compositor does not switch: the old WM keeps running,
and the banner shows the section 6.4 notice to restart the session. The
new generation stays `current`, so the next login starts it on the new
compositor. Within the session, the chain's generation step takes the
newest good generation whose list shares a major with the running
compositor: the last one it would not refuse.

**What is not frozen.** `SessionStart` is an ordinary message under the
agreed version. It holds the clock record, `rng_seed`, the session's
runtime facts and the spawn generation. Runtime facts are typed fields,
such as whether XWayland runs, and grow by minor versions. A minor
version gates schema elements, and a runtime fact tells what this session
has. Neither stands in for the other. The WM's log directives go in its
first ordinary message.

**A CBOR profile for every reader and writer.** A writer sends definite
lengths, the shortest head for each integer, and each float at its
declared width. A reader skips a key it does not know at any depth,
accepts indefinite lengths, and refuses a key given twice. Both of
wmonad's readers keep this today. Their shared tests (#363) pin it for
top-level keys, and the vectors (#19) add nested ones.

**Conformance.** The shared vectors (#19) hold hellos that are never
edited, and messages with unknown keys of every CBOR type for a reader to
skip. A check fails if the magic, a key of the three hello messages, or a
type from 1 to 3 changes.

## Evidence

- The owner's bounds and rulings above, in session on 2026-12-22. On the
  later-frame cap as one schema option per major: "yeah that seems
  fine". On the hello's own deadline: "3 seems fine". On the refusal, the
  mod+q check and dropping the transport byte: "sure". After the
  acceptance, on a refusal stepping down at once: "yeah, what else would
  we do? retry seems more reasonable for the timeout failures, not
  explicit refusals". On ending a WM that missed its deadline: "sure". On
  the probe printing the hello's list: "sgtm". On the chain: "fallback
  chain should go to last gen that it doesn't refuse".
- `docs/architecture.md` 6.4: "The WM then runs at the highest shared
  versions." An old compositor that keeps running reads only what it
  knew when it was built. So the WM's list of versions must be there from
  the first build. Section 6.1: each new binary "is probed with
  `--probe`, which prints its protocol range without starting it". Read
  2026-12-22.
- RFC 8949 section 1.2: "All multi-byte values are encoded in network
  byte order". The length prefix follows CBOR's own order.
  <https://www.rfc-editor.org/rfc/rfc8949.txt>, read 2026-12-22.
- i3's IPC puts a magic string on every message "to ensure the integrity
  of messages". It "will only be changed when a change in the IPC API is
  done which breaks compatibility". Its version is a request of its
  own, `GET_VERSION` (<https://i3wm.org/docs/ipc.html>, sections 2 and
  4.8, read 2026-12-22).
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
  In LSP, "The set of capabilities is exchanged between the client and
  server during the initialize request"
  (<https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/>,
  "Capabilities").
- The two readers agree on the CBOR profile: the shared byte tests of
  #363 in `crates/wmonad-proto/src/tests.rs` and
  `haskell/wmonad/test/ProtocolTest.hs`.
- Thin, and cheap to change: no hello exists in code, so the 2 s default
  is not measured against a real WM start. Tripwire: #15's hello goldens
  and the first spawn test (#22) measure the time from spawn to `Hello`.

## Alternatives

**A transport version byte after the magic**, as section 4.1's "envelope
version". It loses because it guards nothing: the hello frames are frozen
anyway, and every later frame already follows the agreed version, which
the hello negotiates. A byte the WM sends before it reads anything cannot
be negotiated, and it would only change if the frozen bytes did.

**One cap for every frame, frozen at 16 MiB.** It is one number. It
loses because bigger frames would then need a change to the frozen
bytes. A cap a minor version may raise was weighed too: it needs a
history of caps per minor, where one number per major is enough for a
WM protocol.

**The hello as architecture 4.2 drafted it:** clock, `rng_seed` and the
runtime facts frozen in the hello. One message fewer. It loses because
each of those keys would be sent forever in today's types, and the clock
record's type is not designed yet. Nothing needs them before the version
is agreed.

**One version, not a list.** A single `{major, minor}` is simpler. It
loses because a list added later is invisible to a compositor built
before it, and section 6.4's usual case is exactly that compositor.

**Both sides send a `Hello`, the compositor with its own version list.**
No side waits on the other, and the WM would learn why a major failed.
It loses because the compositor decides, shows the notice and owns the
fallback, so the WM needs nothing from that list.

**Junk keys in every hello, as TLS's GREASE does**
(<https://www.rfc-editor.org/rfc/rfc8701.html>), so every reader keeps
skipping. It loses because both of wmonad's readers come from one
generator and run the shared vectors, and a WM written by someone else
can run them too.

**A feature list, an extension mechanism.** It suits a standard with
many independent implementations, as Wayland has. It loses because this
protocol has one compositor and one WM library, and typed fields under
the version say the same thing.

## Consequences

- `docs/architecture.md` follows: section 2.2 step 4, 2.4's hello
  deadline and a refusal's step down, the `wmonad msg version` line in
  section 3, and 4.1. So do 4.2's frozen keys, runtime facts, golden
  bytes and stock WM on a major mismatch, and 4.6's clock, seed and
  recorder, which keeps both sides' magic. So do 6.2's mod+q check and
  the log directives in section 9.
- `docs/agents/protocol.md` follows: "the first message each side
  sends", the stock WM "On a major mismatch", "Never change the hello's
  shape" and "the hello's clock record". So do ADR 0007's frozen keys 1
  to 15, ADR 0012's wording and the comment in `WMonad.Core.Random`.
- #15's third slice writes `Hello`, `HelloAck`, `HelloRefused` and
  `SessionStart` in the schema. `options.proto` gains `frame_cap` and
  `frame_type`, and the generator writes both into the codecs.
- The protocol reference page (M2) documents the transport, the CBOR
  profile and the hello, for anyone who writes a WM.

## Amendments

- 2026-12-22: before acceptance, from the owner's review in session
  (#369). The transport version byte is dropped, and the magic alone is
  frozen. Hello frames get a frozen 1 MiB cap, and later frames one cap
  per major, in the schema. Every hello key is frozen, and new ones are
  numbered up to 23. The hello gets a deadline of its own. A refusal
  walks the fallback chain, and mod+q checks the probed range first.
- 2026-12-24: a refused WM gets the 500 ms grace period to exit on its
  own before SIGTERM, from the owner's ruling in session (#542).
- 2026-12-25: a late or undecodable hello is retried at once, not with
  backoff. The owner ruled on 2026-12-23 that a failed WM starts again at
  once, and architecture section 2.4 already says so.
