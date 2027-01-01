# 43. Each Wayland protocol is one adapter that declares its row

## Status

Accepted

## Context

The compositor speaks Wayland protocols through Smithay (ADR 0003, ADR
0017). No decision says how that code is laid out, how far Smithay's types
may reach, or which protocols wmonad offers. Today one file,
`crates/wmonad-comp/src/handlers.rs`, holds every handler. `state.rs` holds
one field per global. `tests/globals.rs` pins the interface names that the
compositor advertises, but not their versions.

Smithay's protocol objects already reach five modules outside the
handlers and the backends. `wm/link.rs` holds Smithay's `Window` and
`WlSurface`, and `snapshot.rs` holds `WlSurface`. `held.rs` reads
xdg-shell's surface data. `input.rs` finds the surface under the pointer,
and `outputs.rs` holds `Output`, its global and presentation feedback.
Each protocol added that way spreads them further. #54 adds linux-dmabuf
and xdg-output in M1 and leaves layer-shell and idle-inhibit to M3. M4b
adds screencopy and gamma control (architecture section 10).

The owner asked how protocols "hook in, how we treat them". Another
question was whether to "build a proxy module around each to encapsulate
the smithay dependency and translate that into an interface more suited
for our business logic". The owner asked "how do we maintain safety,
testability, mocks". Last came how to "ensure that some new protocol's
implementation cascade itself into nesting deeply within our internal
code or business logic". The owner also asked about version differences
and about newly released or experimental protocols. The owner's rulings
in session on 2026-12-26:

- A check guards the boundary: "check for the boundary sgtm".
- #54 waits for this record: "yes we should pause #54 work until this is
  ironed out".
- Each protocol's row comes from its own code, so every protocol documents
  itself. That was the owner's idea, answered yes.

The owner asked whether the record says what happens when wmonad
implements a protocol that Smithay does not support. The owner accepted
the record with the section that answers it: "yup, but adr looks good to
me otherwise".

## Decision

### One adapter per protocol

An adapter is the one module of a protocol,
`crates/wmonad-comp/src/protocols/<name>.rs`. Only that module names the
protocol's Smithay types. Smithay implements a protocol's dispatch for the
state type and asks for its handler trait on that type. So an adapter
cannot own a type of its own: it is the protocol's `impl ... for Comp`
block. The one `smithay::delegate_dispatch2!` call moves to
`protocols/mod.rs`.

An adapter checks what the client sent, raises protocol errors, and
handles the differences between versions. Then it calls the compositor's
own code with wmonad's types: a window id, an output id, a rectangle, a
request enum. An adapter also holds the protocol's constructor. It creates
the global and returns Smithay's state struct, which `state.rs` stores. An
adapter's log lines get the target `comp.protocols.<name>` from its module
path (`docs/agents/logging.md`).

A workaround for a Smithay bug in one protocol lives in that protocol's
adapter. Architecture section 3's `compat::smithay` keeps the workarounds
that concern no single protocol. The seat is a protocol too: the part of
`input.rs` that finds the surface under the pointer and gives a surface
the keyboard becomes the seat's adapter. The `wl_output` and xdg-output
parts of `outputs.rs` become the output adapter.

### The rest of the compositor never sees a protocol object

The WM link, the window registry, the snapshot, the held windows, the
control socket and the log hold no `WlSurface`, `Window`,
`ToplevelSurface`, `Output` or protocol enum. One module owns the map
between surfaces and window ids: the window registry of #628. An adapter
turns a request into an event of the compositor's own, and architecture
section 4.1 decides which of those reach the WM.

### A check holds the boundary

An ast-grep check in the registry (ADR 0037) covers
`crates/wmonad-comp/src`. It refuses any path that starts with one of
these, in a `use` line or written out in code:

- `smithay::wayland`
- `smithay::desktop`
- `smithay::output`
- `smithay::reexports::wayland_server`
- `smithay::reexports::wayland_protocols`

They are allowed in three places: `protocols/`, the backends with their
shared session setup, and `state.rs`, which holds Smithay's state structs.
Value types stay open to every module: `smithay::utils` (geometry,
serials, clocks), the event loop `calloop`, and the key types of
`smithay::input::keyboard`. Tests under `tests/` are out of its scope,
since they speak to the compositor as clients do.

### Each adapter declares its row

A row is the set of facts about one protocol, which its adapter declares
as one constant beside its code:

- the interface name, and the version wmonad advertises
- whether one global exists for the session or one for each output
- where the protocol comes from, one of the values of `protocols::Origin`
- its wayland-protocols phase: stable, staging, experimental, or unstable
  (the older phase whose names start with `z`)
- its privilege class
- who serves it: Smithay, or wmonad's own code
- the backends that offer it, one of the values of `protocols::Backends`,
  since linux-dmabuf needs a renderer and the headless backend has none

`crates/wmonad-comp/src/protocols/mod.rs` holds the one list of rows and
the types of its fields, which grow as protocols need new values. The
privilege filter of architecture section 13 reads the privilege class
from the rows, so its unit test per global is a test per row.

The globals test checks what a client sees on the headless backend with
two outputs. Each row of a session global is advertised once, with its
version. Each row of an output global is advertised once for each output.
Nothing else is advertised. So a global with no row fails it, and so does
a row with no global. The version in a row is typed out on purpose, as a
pin. A Smithay bump that changes a version fails the test, and the bump's
pull request changes the row after reading Smithay's changes.

Each row is tested on at least one backend it names. The page of
supported protocols is drawn from the rows once the docs site exists
(#133). Until then the list in `protocols/mod.rs` is the live list.

### Versions

wmonad advertises the newest version Smithay implements. Where that
version needs something a backend cannot give, the backend offers the
newest version it can give and logs why. For linux-dmabuf that version
is 3, since versions 4 to 6 need a default feedback. Smithay fixes most
versions in its code, so wmonad can lower one only where a constructor
takes a version. It can never offer more than Smithay implements.

Removing a global, or lowering its version, breaks the clients that bound
it. So each such change is an issue of its own.

### Phases

Stable, staging and unstable protocols are offered once an issue needs
them. A protocol from wlroots or KDE is offered the same way, and its
privilege class decides which clients see it.

No experimental protocol is offered now. Smithay implements none at its
pinned revision, and no milestone needs one. The first issue that needs
one decides how it is turned on, starting from the README's advice: a
runtime option, off by default (ADR 0015).

### Protocols Smithay does not implement

wmonad writes the server side of such a protocol itself, on the same
Wayland server library Smithay uses, with the protocol's published Rust
bindings. It lives in that protocol's adapter, under the same boundary:
the check allows those paths in `protocols/` alone. Its row says who
serves it, Smithay or wmonad, and every other field works as for any
protocol. Real clients of the headless compositor test it the same way.

When Smithay gains the protocol, the adapter moves to Smithay's in an issue
of its own, and the row's pinned version shows any change in what is
advertised. An agent may draft wmonad's version as a contribution to
Smithay, and the owner decides whether to send it (ADR 0003). An
experimental protocol, when one is needed, is most likely one of these.

### Tests

The adapters are tested with real Wayland clients of the headless
compositor in the same process, as `tests/globals.rs` does. The clients'
side of each protocol grows in `wmonad-test-support`. Nothing mocks
Smithay. The code behind the adapters is tested with wmonad's own types
and needs no Wayland at all. The fake WM stays the stand-in at the WM's
boundary.

Some rows need a device for their newest version. The adapter's test
gives it a device path and checks that version. The nested backend in
CI, on Mesa's software renderer, checks the fallback to version 3.

## Evidence

- Smithay at the pinned revision ac5991e, read 2026-12-26. Its handler
  traits go on the state type, joined by one `delegate_dispatch2!` call
  (`handlers.rs:209`). That macro carries no list of protocols
  (`src/wayland/dispatch2.rs:45`).
- Most versions are fixed in Smithay's code: `wp_viewporter` 1
  (`src/wayland/viewporter/mod.rs:88`), `wp_presentation` 2
  (`src/wayland/presentation/mod.rs:108`), `xdg_wm_base` 7
  (`src/wayland/shell/xdg/mod.rs:1250`) and `wl_seat` 10
  (`src/wayland/seat/mod.rs:188`). `CompositorState::new` and `new_v6`
  pick between two `wl_compositor` versions
  (`src/wayland/compositor/mod.rs:696-722`).
- At that revision, the privileged protocols take a filter that decides
  which clients see their global. Among them are session lock, security
  context, layer shell, both data control protocols, virtual keyboard and
  pointer, input method and image copy capture. Some others take one too.
  `xwayland_shell` lets only XWayland see it
  (`src/wayland/xwayland_shell.rs:239-241`). Command, in Smithay's
  checkout: `grep -rn 'new_with_filter\|filter: F' src/wayland`.
- Smithay serves only wayland-protocols, wlroots and misc protocols. Its
  `Cargo.toml:61-63` depends on `wayland-protocols` (with `unstable` and
  `staging`), `wayland-protocols-wlr` and `wayland-protocols-misc`. Its
  `src` names no `wayland_protocols_experimental`. That crate reaches
  wmonad's `Cargo.lock` through `smithay-client-toolkit`, and
  `wayland-protocols-plasma` through `winit-wayland`.
- The five modules come from `grep -rn 'smithay::'
  crates/wmonad-comp/src` at db77eca: `wm/link.rs:15,18`,
  `snapshot.rs:25`, `held.rs:4-7`, `input.rs:8` and `outputs.rs:6-11`.
  The other importers outside the handlers, the backends and `state.rs`
  use only `calloop`, `smithay::utils` or the keyboard's key types.
- wayland-protocols 1.50, `README.md`, read 2026-12-26 from the release's
  source (nixpkgs' `wayland-protocols.src`, which mirrors
  <https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/1.50/README.md>).
  Lines 24-29: "Backward-incompatible changes can only be introduced in a
  new major version of a protocol." A staging protocol "should try to
  minimize backward-incompatible changes". In staging, "implementation is
  encouraged in clients and compositors where the functionality it
  specifies is wanted" (lines 39-42). An implementation of an experimental
  protocol "must work to support the latest version of the protocol at all
  times" (lines 186-188). And: "A runtime option to enable features may
  also be useful to ensure users do not opt-in to potentially broken
  behavior." (lines 191-192). An unstable protocol's interface names are
  "prefixed with `z`" (lines 55-63).
- In the same release, protocols that wmonad's milestones need sit in
  `staging/`: ext-session-lock, security-context, xwayland-shell,
  xdg-activation, fractional-scale, cursor-shape and linux-drm-syncobj.
  `experimental/` holds only `xx-` protocols.
- `tests/globals.rs` can see versions: the test client records each
  global's name, interface and version (`wmonad-test-support`'s
  `client.rs:66`).
- Tripwire: a module outside the three places that needs a refused path
  goes back to the owner, and the check is not widened without the
  owner's word.

## Alternatives

**Do nothing: keep `handlers.rs` and add each protocol to it.** This is
the strongest case. Smithay is already an abstraction over the wire, and
an adapter adds a layer of translation and some code for each protocol.
`handlers.rs` is 209 lines today. It loses because the leak has already
happened without any decision. Five modules hold Smithay's protocol
objects, so a change to a protocol reaches the code that serves the WM,
and tests of that code need Wayland objects. Every protocol of M1 to M4b
would join the same file and the same state struct.

**The boundary check alone, with no rows and no move into `protocols/`.**
It keeps the leak out with one check, and `tests/globals.rs` could pin
names and versions as a golden list. It loses because the privilege
filter of architecture section 13 needs each global's class in code
anyway, and a golden list would hold the names a second time. The rows
also give the owner's ask that each protocol documents itself. Without
one module per protocol, the check has no simple place to allow.

**Registration with `inventory` or `linkme`, with no list.** It adds a
dependency and works at link time. The globals test already catches a row
that is missing from the list, so the list costs nothing.

**A trait over Smithay, so tests can mock it.** A mock tests wmonad's idea
of Smithay, not Smithay. Real clients of the headless compositor run in
the same process and are cheap.

**Write the supported-protocols page now.** There is no docs site to put
it in before #133, and the list in code reads just as well.

**Decide the switch for experimental protocols now.** Smithay serves none
of them, so wmonad would write the server side itself, and no milestone
asks for one. A switch decided before its first protocol has nothing to
test it against.

## Consequences

- One refactor pull request, after #628's registry merges, moves the
  handlers into `protocols/`. It takes Smithay's protocol objects out of
  the five modules, adds the boundary check, and updates architecture
  sections 3 and 13 to match.
- #54 resumes on the adapter shape. #616's three globals (primary
  selection, viewporter, presentation time) are among the first rows.
- A Smithay bump touches adapters and rows only. A changed version shows
  up as a failed globals test, never as a silent change.
- #133 gets a box: draw the supported-protocols page from the rows.

## Amendments

- 2026-12-26: a row's origin and backends point to the types that hold
  their values, in place of lists. A row is tested on at least one backend
  it names, since linux-dmabuf is tested on the nested backend (#684,
  #688).
- 2027-01-01: On the owner's ruling, wmonad advertises the newest
  version Smithay implements. A backend that cannot give what a
  version needs offers the newest version it can give and logs why.
  For linux-dmabuf that version is 3 (default feedback, #54).
