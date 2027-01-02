# wmonad architecture

This is the design overview of wmonad. It covers what the parts are, how
they talk to each other, and why they are built that way. It assumes no
knowledge of the research behind it.

wmonad is two programs. The compositor is the display server: it owns the
screen, the input devices and every app's window. The window manager (WM)
is the user's compiled Haskell config. It hears what happens and answers
with layout decisions. Pressing mod+q replaces the window manager without
closing a window.

```mermaid
flowchart LR
    hw["Screen, keyboard<br/>and mouse"] <--> comp
    apps["Apps<br/>(Wayland and X11)"] <--> comp
    comp["Compositor<br/>Rust, owns the windows"]
    comp -- "what happened" --> wm["Window manager<br/>your Haskell config"]
    wm -- "where windows go" --> comp
```

Conventions:

- **Proposal** marks something this plan or the research recommends that
  the owner has not decided.
- **(inferred)** marks a conclusion drawn from the sources, not read in
  them.
- **unverified** marks a fact nobody has checked.
- Crate, package, module, file and command names are the build's names.
  A part that is not built yet is marked with its milestone or issue, or
  as not scheduled, and its names are proposals.
- Milestones `M0`-`M8`, research tracks `R1`-`R4` and side project `S1`
  are the GitHub milestones of those names.
- M4 comes in two halves. M4a is "on the metal": wmonad runs on real
  hardware instead of in a window. M4b is "daily driver": wmonad is ready
  for everyday use.
- M0-M4b together are the MVP (minimum viable product). The MVP is the
  maintainer's daily driver, not a proof of concept.

## 1. Goals and non-goals

**Goals.** wmonad is a tiling window manager for Wayland. It fills
xmonad's niche: the configuration is a Haskell program, and the result is
a fast, predictable, keyboard-driven desktop.

The display server is a Rust compositor built on Smithay, a Rust library
for writing Wayland compositors. The window management policy is a
Haskell library on Hackage, the Haskell package archive. The library is
generic enough for anyone's config.

Reloading with mod+q must be as quick and as trusted as in xmonad. A
broken config must never cost the user their session or their open
windows.

The project owns its whole stack. Other compositors are references, never
dependencies. There is no `unsafe` Rust outside one small crate (section
3). Mechanical checks enforce the project's rules.

wmonad must first run well on the maintainer's daily machine:

- an RTX 4090 with NVIDIA's open modules
- login through a display manager
- suspend every day
- XWayland apps (Steam, games, urxvt). XWayland is the X server that runs
  older X11 apps inside a Wayland session.
- the Dina bitmap font wherever wmonad draws text

**Not in the MVP.**

- Nix is the build tool for development and CI only. Users install
  native packages: AUR (the Arch User Repository) first, then deb and
  rpm.
- The MVP draws a focus border only. Animations, blur, shadows and gaps
  are not a priority. Nothing in the design rules them out, and
  contributions are welcome.
- No tabbed window groups in the MVP. The design leaves room for them.
- No input methods (tools for typing languages such as Chinese or
  Japanese) or screen readers in the native prompt at first. An external
  launcher covers those users.
- HDR, drm-lease for the VR headset, and crisp Dina in XWayland apps at 2x
  are research tracks, not MVP promises. drm-lease hands a display
  directly to a program such as a VR runtime.

**Proposal: non-goals.**

- No config in a data language.
- No one-to-one port of xmonad's API or of its contrib library. Instead,
  wmonad's own features are fully supported, with a migration guide.
- No dynamic Rust plugins.

## 2. Process shape

### 2.1 One command, three programs

The user runs one command, `wmonad`, called the front door. It leads to
three programs:

| Program | Language | Lifetime | Job |
| --- | --- | --- | --- |
| `wmonad` front door | Haskell | Picks a generation (a stored config build, section 6), then `execve`s the compositor (same PID) | CLI, builds, generation store, login selection, `doctor`, `msg`, `log` |
| `wmonad-compositor` | Rust | The whole session | Display, input, outputs, XWayland, safety net, WM supervisor, control socket, log hub |
| WM child | Haskell (user's compiled config, or the stock WM) | Restartable | Policy: pure model, layouts, rules, keymap, status |

Of these jobs, the generation store and login selection are planned
(#69, M2), and so is `doctor` (#74, M2). XWayland comes with #55 (M1),
rules with #53, the keymap with #51 (both M1) and status with #79 (M3).

The compositor is the only long-lived process whose failure is fatal to
the session. It owns the app connections anyway. A config bug can crash
only the WM.

This answers a weakness of xmonad. There, a bad build can cost the
session, because xmonad re-executes itself in place and can lose its
state.

```mermaid
flowchart TD
    login["Display manager or TTY"] --> session["wmonad-session<br/>starts the user service"]
    session --> front["wmonad<br/>picks which config build to run"]
    front -- "becomes" --> comp["wmonad-compositor<br/>runs for the whole session"]
    comp -- "starts, watches, restarts" --> wm["Window manager<br/>your compiled config"]
    comp <--> clients["Apps, bars and scripts"]
```

What each part holds:

- **The compositor** draws through DRM/KMS (the Linux kernel's display
  interface) with libseat (which grants access to the devices), from M4a
  (#89, #90). When nested, it draws in a window on X11 instead, and
  today it runs only nested. It is to run XWayland too (#55, M1).
  Beyond that, it holds:
  - the safety net (section 2.4): reserved keys, deadlines, the fallback
    layout and the error banner, of which the fallback layout (#56) and
    the banner (#57) are planned for M1
  - the supervisor that builds and restarts the WM
  - the WM's saved state, and the latest status from M3 (#79)
  - the log hub and the flight recorder (section 4.6)
  - a control socket for `wmonad msg`, and for bars from M3 (#79)
- **The window manager** is pure update code with a small IO shell. It
  talks to the compositor over a socket pair, which it gets as its
  standard input, in CBOR frames. CBOR is a compact binary data format,
  similar in spirit to JSON. The WM is restarted on mod+q, a crash or a hang.
- **Apps, bars and scripts** speak Wayland to the compositor, or send JSON
  lines over its control socket.

### 2.2 Startup

1. A display manager, or a user at a TTY, runs `wmonad-session`. Any
   display manager that reads `wayland-sessions` works. `wmonad-session`
   imports the environment and starts `wmonad.service`, a systemd user
   service. This is the pattern of niri (another Wayland compositor),
   copied, not depended on. The compositor signals `READY=1` once its
   sockets exist. This step is planned (#90, M4a): today you run
   `wmonad --nested` yourself.
2. The front door picks a generation (section 6). It `execve`s the
   compositor with the WM binary and the fallback list. A stale config
   never blocks login: the best runnable generation starts, and the
   compositor rebuilds in the background. Generations, the fallback list
   and the background rebuild are planned (#69 and #70, M2). Today the
   front door builds the config first, then `execve`s the compositor
   with the WM that built. A failed build starts the last WM that built,
   and no config starts the stock WM. When a failed build starts the
   last WM that built, the front door hands the compositor the failed
   result, and the compositor raises its diagnostic from it. A failed
   check's result names the check's report, which lists each of its
   errors (section 6.2).
3. The compositor creates a `CLOEXEC` socketpair (a connected pair of
   sockets that programs it runs later do not inherit). It spawns the WM
   with one end as its standard input, and watches it via a pidfd. At the
   start of `main`, the WM moves the socket to a new close-on-exec fd and
   puts `/dev/null` on standard input. There is no death signal: the WM
   exits when its socket reports end of file, which happens when the
   compositor exits (ADR 0019). The WM's stdout and stderr are one pipe,
   which a thread of the compositor reads into the log hub, one
   `wm.stderr` record per line (ADR 0038).
4. The WM sends its `Hello`, and the compositor answers with `HelloAck`
   and `SessionStart` (section 4.1). Then the first manage cycle runs,
   and it is a full snapshot (section 4.4).

`wmonad --nested` runs the same compositor in a window on an X11 session.
Bare `wmonad` does the same when `DISPLAY` or `WAYLAND_DISPLAY` is set.
Milestones M0-M3 happen there. M4a moves to DRM.

Its output's refresh rate is fixed. It is the fastest rate the host
display server offers, read once at start. A nested session serves
dogfooding and demos, so the rate is not a config value. Exact
per-output pacing belongs to the hardware session (#60).

A nested session opens its window and starts its renderer first. That
can take seconds under Mesa's software renderer on a busy machine. Only
then does it make its Wayland and control sockets and start the WM,
just before its event loop runs. So a client or `wmonad msg` that finds
a socket gets its answer at once. The order is fixed, not a config
value: only the event loop answers the sockets (#694). A nested start
that hangs on its host has no socket yet.

While the window opens, `wmonad msg` cannot find the starting session,
since its control socket does not exist yet. With no other session
running, `wmonad msg` says that no running session was found and to
start one with `wmonad --nested`. With one other session running, it
talks to that session instead. Run `wmonad msg` once the window is
open.

### 2.3 What survives a mod+q

mod+q restarts only the WM process. Everything the compositor holds
stays:

- every Wayland and XWayland client
- window geometry
- the WM's saved state (section 4.4)
- the last status record, so bars keep their data, from M3 (#79)
- the log ring and the log filter, and the diagnostic ring (#50)
- the control socket and its clients
- every autostarted program, once autostart exists (#52, M1)

The new WM rebuilds its model from the first snapshot plus that state. So
planned reloads and crash restarts share one code path, and every mod+q
tests the crash path.

### 2.4 The safety net

Some things must work while the WM is broken. They live in Rust, in the
compositor.

**Reserved chords.** A chord is a key combination. The compositor matches
the reserved chords before it looks at the WM's bind table:

- VT switching (moving between the Linux virtual terminals), planned
  with the DRM session (#90, M4a)
- restart WM: the config chooses the chord, mod+q by default
- quit: the config chooses the chord, mod+shift+q by default
- revert generation: always `M-C-<Escape>`, planned (#654, M1)

Today mod+q and mod+shift+q are the chords, since a config chooses no
chord until the keymap exists (#51, M1).

Their mod is Super on a session that owns the keyboard. In a nested
window it is Super+Alt by default: the host's window manager may take
Super's chords before the window sees them, and plain Alt stays for the
clients inside (#599). `WMONAD_NESTED_MOD` names another, as modifier
names joined by `+`, such as `alt`. `just nested MOD` sets it.

The WM cannot bind these chords: a keymap that binds one fails to load
(section 5.5). Until the config chooses them (#51, M1), the load refuses
their `M-` forms, `M-q`, `M-S-q` and `M-C-<Escape>`, where `M-` is the
session's mod. A binding of the same chord through another modifier,
such as `M4-q` in a session whose mod is Super, loads. It never fires,
since the compositor matches the reserved chords first. Once the config
has chosen its chords, the WM cannot inhibit them either.

SIGINT, SIGTERM and SIGHUP end the session as the quit chord does:
the event loop stops, so a running build is killed, the log sinks
flush and the control socket is removed. Only SIGINT arms the forced
exit: a first SIGINT arms it, and a second SIGINT ends the process at
once with status 130. SIGTERM and SIGHUP never arm or force it,
however many arrive, so they always end the session through its
teardown when the loop runs. In a hung start, where the loop never
runs, no session signal ends the session through its teardown. Among
the three, only a second SIGINT ends a hung start at once. SIGKILL
ends it regardless. A SIGQUIT that is not ignored has no handler and
ends it by its default action. Under an ignored SIGINT, no session signal
ends a hung start at once. That forced exit skips the teardown: a
running build keeps running, and the Wayland and control socket
files stay. The rule is fixed, not a config value: each sender's
escalation is its own, a person repeats Ctrl-C, and systemd and
`timeout` escalate with SIGKILL.

The compositor catches them with handlers, not a mask. A signal that
the parent left ignored stays ignored, read from `SigIgn` in
`/proc/self/status`: it gets no handler, so the compositor and every
child keep ignoring it. A parent ignores a signal on purpose, as
`nohup` does with SIGHUP. Making the source clears a block the parent
left on the three signals, so a child starts with none of them
blocked. `exec` resets a handler to the default, so a child starts
with the default disposition for each signal that the compositor
handles.

Decided: rollback catches a config that crashes or fails to load. It does
not catch a config that loads fine but binds mod+q away or to nothing.
That is why one chord stays fixed. The config cannot change or remove
`M-C-<Escape>`, which reverts to the last good generation. Before
generations exist in M2, it restarts the WM with the stock config.

**Deadlines.** One manage cycle is in flight at a time. If the WM has not
answered after a **soft 100 ms**, the compositor handles that cycle
itself. Today it logs the soft miss and marks it in the flight recorder.
The steps below are planned with #56 (M1):

- It applies a built-in **fallback layout** for that cycle: keep
  geometry, tile new windows in a stock tall layout, focus the new window.
- It releases held input.
- It drops a late answer by its sequence number.
- The next `ManageStart` carries `CycleExpired{seq}`. So the WM keeps its
  pre-cycle model instead of believing its answer was applied.

No answer for a **hard 2 s**, or three soft misses in 10 s, means the WM
is hung. The compositor sends SIGTERM, then SIGKILL after 500 ms, and
starts the WM again at once.

The WM's `Hello` must arrive within the **hello deadline**, 2 s after
the spawn. ADR 0034 makes it a compositor setting of its own, 2 s by
default. Today every session uses 2 s, since nothing sets another yet.
How such a setting reaches the compositor is #663's to carry. A late or
undecodable hello is a failed start: the compositor ends the WM as it
ends a hung one, and starts it again at once. A refused WM first gets
500 ms to exit on its own, so that the reason it writes to its stderr is
not cut off. Then come SIGTERM and SIGKILL (ADR 0034).

The key that triggered a killed cycle is not replayed into the new WM.
So a hang that the same key always triggers cannot become a crash loop.
No key reaches the WM until bound keys exist (#51, M1).

The manage cycle was measured against these numbers, and they stay (ADR
0040). ADR 0040's tripwires reopen them.

**Fallback chain.** A failed WM starts again at once, with no backoff.
Three failures within 30 s step down this chain. The count and the
window are to be config values with those defaults, as the owner ruled
on #22. Until #663 carries them from the config, every session uses
those defaults. A failure is a failed start, a crash or a hung WM. A
failed build is none, and the old WM keeps running. A refused hello
steps down at once, since a retry would be refused again (section 4.2):

1. the new generation
2. the newest good generation the compositor would not refuse
3. the stock WM
4. compositor **safe mode**: the fallback layout plus emergency binds for
   terminal, rebuild, rollback and exit

The chain is planned (#70, M2). Today it has one link, the WM the front
door started, and the supervisor gives up after three failures and logs
it. The session never ends because of the WM.

**Error banner.** The banner is planned (#57, M1). It is to draw the
compositor's diagnostic ring (section 9). Today the ring holds the WM's
typed diagnostics and the compositor's own: a WM that did not start,
exited, or that the compositor stopped, a refused hello, and a failed
build on mod+q (section 6.2) or at the session's start (section 2.2).
Rollbacks join it with #69. So they show
even when the WM is dead. The next step of each of the compositor's own
names the session's restart chord, such as super+alt+q in a nested
window. A session with no restart chord to show gets the step to restart
the session instead. A refused hello's next step is the refusal's own
advice to the WM. The WM's diagnostics still say mod+q until the WM
learns the chords from the hello (#776, #51). A repeat within 30 s
bumps a counter, and the entry shows the repeat's text, the newest. Up to
three error notices show, each numbered against the total ("error 1 of
7"). One more notice counts the errors and warnings not shown and names
`wmonad msg errors`, which lists them all. Their place on screen is a
config value (ADR 0044).

### 2.5 Autostart, once per session

This section is planned. The autostart list, `StartReason` and spawning
through the supervisor come with #52 (M1), the owner's startup apps
with #85 (M3) and the systemd unit with #90 (M4a).

The config's autostart list (like xmonad's `spawnOnce`) runs once per
compositor session.

The WM's startup hook gets a `StartReason` that says why the WM started:
`ColdStart`, `Reload`, `Rollback`, `CrashRecovery`, `StockFallback` or
`SafeMode`. Autostart runs only on `ColdStart`, so a mod+q never starts a
second bar.

The compositor's supervisor spawns every process. The WM only asks: a
spawn request is an `Effect` (section 5.1). So children never belong to a
process that mod+q restarts.

XDG autostart (the desktop-standard autostart entries) comes from the
unit wanting `xdg-desktop-autostart.target`.

### 2.6 Commands

This is the one table of command names, and every other file uses these
names. An install holds two programs, `wmonad` and `wmonad-compositor`.
`wmonad-replay` is a developer tool built in the repository and not
packaged.

| Command | Answered by | Milestone |
| --- | --- | --- |
| `wmonad`, `wmonad --nested` | front door: builds the config, then `execve`s the compositor; with no config, the compositor runs the stock WM, `wmonad stock-wm`. Bare `wmonad` picks the backend from the environment: nested when `DISPLAY` or `WAYLAND_DISPLAY` is set; from a bare terminal it exits 1, saying the DRM start arrives in M4a | M0 |
| `wmonad --drm` | front door: a developer DRM start from a TTY, for the early 4090 smoke checklist. M4a makes DRM the normal start (Proposal) | M1 |
| `wmonad version` (alias `wmonad --version`) | front door: its own, library, GHC, compositor and protocol versions, without a running session | M0 |
| `wmonad msg <request>` | the running compositor, over the control socket. WM-level requests, the first in M3 (#79), are to be forwarded with request ids | M0 |
| `wmonad msg version` | the running session's versions, as agreed in the hello | M0 |
| `wmonad msg quit` | compositor: ends the session | M0 |
| `wmonad msg dump-state` | compositor: its outputs and windows, with their places and sizes, as JSON | M0 |
| `wmonad msg log-level [DIRECTIVES...] [--reset]` | compositor: prints, changes or resets the live log filter | M0 |
| `wmonad msg settled` | compositor: replies once nothing the WM decides is pending | M0 |
| `wmonad msg dump-trace` | compositor: writes the flight recorder's ring to a trace file and replies with its path | M1 |
| `wmonad msg errors` | compositor: lists the diagnostic ring, errors and warnings, newest last | M1 |
| `wmonad log [--follow] [--filter DIRECTIVES] [--json] [--last N] [--since SPAN] [--event N] [--since-event N] [--window N]` | front door: `execve`s `wmonad-compositor log`, which shows the running session's log through the control socket, or the last session's file. The journal comes with M4b | M0 |
| `wmonad build [--json]` | front door. The compositor runs it on mod+q | M0 (store M2) |
| `wmonad generations ...` | front door | M2 |
| `wmonad check` | front door | M2 |
| `wmonad doctor [--fix-pin]` | front door | M2 |
| `wmonad msg get ...`, `subscribe`, `action`, `barrier` | compositor | M3 |
| `wmonad preview`, `wmonad repl` | front door | M6 |
| `wmonad msg explain`, `wmonad msg pick` | compositor, forwarded to the WM | M6 |
| `wmonad init` | front door | M8 |
| `<wm binary> --probe` | each built WM binary: prints the version list its `Hello` sends, and exits. The front door calls it | M2 |
| `<wm binary> --check REPORT` | each built WM binary: loads the config's values and checks its keymap (section 5.5), writes each error as a diagnostic in the file REPORT without connecting, and exits 0 when the config loads and 1 when it does not. The report is a file of its own, so nothing the config prints spoils it. The rebuild runs it before switching (section 6.2) | M1 |
| `wmonad-compositor --nested`, `--headless N`, each with `--build PROGRAM`, `--build-failed JSON` and `--wm PROGRAM [ARG...]` | compositor flags that the front door and tests pass; `--wm` names the WM the supervisor starts, `--build` the front door whose `build --json` mod+q runs, and `--build-failed` the failed result of a build that failed at the session's start, which may name a check's report. Users run `wmonad --nested` | M0 |
| `wmonad-compositor --version` | the compositor: its version and the protocol version it speaks, as one line. `wmonad version` shows it | M0 |
| `wmonad-compositor log [FLAGS]` | the compositor: renders the session file for `wmonad log`, with the renderer its stderr uses | M0 |
| `wmonad-replay [--shrink]` | developer tool in the repository, not packaged | M1 |

The compositor learns the WM binary path from the front door as its
`--wm` flag, and the front door's own path as its `--build` flag. The
front door builds the config into that path as ADR 0035 says. An ADR is
an architecture decision record: a short document that records one
decision.

## 3. Repository layout

wmonad is one monorepo, public from the first commit. Rust and Haskell
never link each other. The only shared artifact is the protocol schema,
so one commit changes the schema, both sides and the docs together.

The tree below is the build's. A path marked planned does not exist yet,
and its name is a proposal:

```text
wmonad/
  flake.nix                 the flake's inputs; it imports nix/
  nix/                      the flake's Nix code, a file per concern: Rust
                            and Haskell builds, repository checks, hooks,
                            formatters, fourmolu among them with its
                            default settings, dev shells (dev and CI
                            only); and checks.json, the hooks the check
                            registry lists (ADR 0037)
  Cargo.toml rust-toolchain.toml clippy.toml deny.toml
  crates/
    wmonad-comp/            compositor policy, compat::smithay once a
                            Smithay gap needs it (safe)
    wmonad-compositor/      the binary; links comp and backend (safe)
    wmonad-backend/         the session's signal source; DRM/KMS, EGL and
                            libseat from M4a, #89 and #90 (unsafe allowed)
    wmonad-proto/           codecs generated from protocol/
    wmonad-text/            text drawing: bitmap fonts pixel-exact, outline fonts (from M1)
    wmonad-test-support/    the compositor tests' shared support (dev only)
    test-assert/            test assertions that depend on nothing of
                            wmonad's (dev only)
    xtask/                  code generators, repo checks, CI helper
                            tasks that are no checks
    check-engine/           runs xtask's registry of checks: lists their
                            files, reports, writes the hooks file; depends
                            on nothing of wmonad's (dev only, ADR 0037)
    check-engine-test-support/
                            the checks' shared test support (dev only)
  checks/                   the checks' data: ast-grep and hlint rules, the
                            unsafe-crates and c-bindings allow lists, the
                            banned-call locations, the test budgets, and
                            the scripts copies and test-checks
  cabal.project .hlint.yaml
  haskell/
    wmonad/                 Hackage package: library WMonad.*, private
                            sublibraries wmonad:core (pure),
                            wmonad:runtime (IO shell) and wmonad:cli
                            (command line), executable `wmonad`
                            (front door, stock WM, and the build store
                            from M2, #68),
                            wmonad:test-assert (test assertions that
                            depend on nothing of wmonad's),
                            generated WMonad/Protocol/Generated/ (committed)
    wmonad-status/          stopgap bar feeder (planned, M3, #81)
  protocol/  *.proto (the schema: a file per family, one for options),
             vectors/ (CBOR corpus), versions.lock (ADR 0012)
  examples/                 example configs: minimal/, the smallest one
  changelog.d/              changelog fragments, one file per change
  resources/ wmonad.desktop, wmonad-session, wmonad.service (planned,
             M4a, #90)
  packaging/ in-repo PKGBUILD (planned, M4a, #93); deb and rpm later
  test/traces/              shrunk synthetic traces kept as regression
                            tests (planned, M1, #62)
  docs/                     this file, ADRs, docs/agents/, snippets/; the
                            mdBook site (planned, M8, #133)
```

**Split by safety.** Code that needs `unsafe` lives in its own small
crate, `wmonad-backend`. That code is to cover FFI (calls into C
libraries) and EGL and DRM setup, from M4a (#89, #90). Today the crate
holds the session's source for SIGINT, SIGTERM and SIGHUP. Each
`unsafe` block carries a safety comment. Every other crate has
`#![forbid(unsafe_code)]`. Child processes start
through std's safe API (ADR 0019, ADR 0022).

The policy crate `wmonad-comp` never imports the unsafe crate. The
`wmonad-compositor` binary crate links it.

**Wayland protocols.** Each protocol the compositor serves is one
adapter, `wmonad-comp/src/protocols/<name>.rs`, the only module that
names its Smithay types (ADR 0043). The adapter declares the protocol's
row. A row holds the interface and version, and whether the session has
one global or each output has one. It also says where the protocol is
published, its phase, its privilege class, who serves it and the
backends that offer it. `protocols/mod.rs` holds the
one list of rows, and the globals test checks it against what a client
sees. The window registry, the one map between Smithay's windows and
window ids, lives there too. The rest of the compositor names a window
by its id and an output by its name. A protocol that needs a renderer,
such as linux-dmabuf, is offered only by a backend that draws. That
backend gives the adapter its renderer's formats, its render node
lookup and its import. The check `ast-grep-smithay-boundary`
refuses Smithay's protocol paths outside `protocols/`, the backends with
their shared session setup and `state.rs`, which keeps Smithay's state
structs.

Third-party crates that hide `unsafe` behind a safe API come from an
allow list in `checks/unsafe-crates.toml`, which names each one and what
it is for.

**`compat::smithay`.** A Smithay bug or gap gets a tested wrapper in our
own crate, linked to the upstream issue. No gap has needed a wrapper
yet, so the module does not exist: the first one starts it. A
workaround for one protocol lives in that protocol's adapter. The
wrapper goes in the backend crate if it needs FFI. Coding agents may
draft upstream fixes, but nothing waits on them.

Known Smithay gaps:

- no X11 role accessor
- `_NET_ACTIVE_WINDOW` source dropped
- no tearing control
- no color management
- no internal input-method path

Smithay is pinned by git revision. Only the compositor crates may use git
dependencies, and a cargo-deny rule enforces that.

**Generated code.** `just gen` writes Rust into `wmonad-proto` and
Haskell into `wmonad:runtime`, as `WMonad.Protocol.Generated`, one module
per family on the hand-written `WMonad.Protocol.Wire`. A fixture schema
that uses every construct the generator writes gets codecs on both sides
too, for the tests only. Both sides' tests hold one of its values to the
same bytes. `just gen` also writes the keysym names of a config's keys
from libxkbcommon's header into `wmonad:core`, as `WMonad.Core.Keysyms`
(section 5.5). It writes the lower case form of each keysym that has one
there too, as `WMonad.Core.KeysymCase`. The output is committed, so a
Hackage build never needs Rust. The flake check `wmonad-gen` regenerates
the code with the same formatters and fails on any difference.

**Haskell tiers.** `wmonad:core` is the pure model. It depends on no
`process`, `network`, `unix` or `stm`.

The IO shell lives in a second private sublibrary, `wmonad:runtime`,
which depends on `wmonad:core`. The shell holds the socket reader and
writer threads, the framing and the bounded log queue. Its effects are
effectful effects, each with a pure test double (ADR 0021). The public library
depends on both sublibraries. Its root module, `WMonad`, holds a config's
entry: `main = wmonad defaultConfig` runs the WM with the default settings.

A third private sublibrary, `wmonad:cli`, holds the `wmonad` command
line: its parser, the config's build and the `wmonad msg` client. It
prints to the terminal, so the public library does not depend on it, and
no config links it.
The executable's `Main` is one line that calls into it.

A fourth private sublibrary, `wmonad:test-assert`, holds the assertions
the tests share: each takes a value apart or checks a property of it,
and fails with a hint, the value it got, what it expected and the test's
line. It depends on nothing of wmonad's
and has a README and a test suite of its own in `test-assert/`, so it can
become a package of its own later. Only test suites depend on it.

Modules are named `WMonad.*`, like xmonad's `XMonad.*`. Three rules apply
to them:

- Stable `WMonad.*` follows the PVP, the Haskell Package Versioning
  Policy.
- `WMonad.Unstable.*` is to sit behind a warning category. Neither
  exists yet, and both are not scheduled.
- Configs never import `Internal` modules.

Later packages (proposal):

- `wmonad-batteries`: official extras, released in lockstep (not
  scheduled)
- `wmonad-test`: helpers for testing a config (#119, M6)

**Naming.** The Rust policy crate is `wmonad-comp`, so it is never
confused with the Haskell sublibrary `wmonad:core`.

**Install.** An install holds two programs, `wmonad-compositor` and
`wmonad`. `wmonad` contains the stock WM. GHC is needed only to build a
custom config.

**Toolchains.** The Nix flake drives development and CI. GHC comes from
its nixpkgs. The Rust toolchain comes from `rust-toolchain.toml`, which
names one exact release, the newest stable. `Cargo.lock` and `flake.lock`
are committed. CI's blocking lane builds only from these.

A weekly CI job is to bump the Rust toolchain to the newest stable, in a
pull request that merges when CI is green (#205, M5).

Report-only CI lanes also build against the latest Stack LTS and Stack
Nightly. These are the GHCs users are likely
to have. When these lanes start to block is decided later.

The front door builds a config with Stack when its folder has a
`stack.yaml` (ADR 0035). Publishing the library to Hackage comes
later (#131, M8). Distro GHCs are older, so native packages will ship
Haskell binaries built in CI (#132, M8). `wmonad init` will
scaffold a config project (#135, M8). Until the library is on Hackage
(M8), a config gets it from git or Nix (section 6.4).

## 4. The protocol

### 4.1 Cycles

wmonad speaks its own protocol between the compositor and the WM. It is
modeled on the window-management transactions of river, another Wayland
compositor. Unlike river, it sends one framed message per step.

A manage cycle is one round of these messages:

- `ManageStart{seq, now, events}` (compositor to WM) carries every event
  since the last cycle. Events include windows opened, closed or changed,
  requests such as fullscreen, bound keys, outputs and timers. Today they
  are windows, output connections, the clock record, and each window the
  user moves the pointer into or clicks. Requests come with #48, bound
  keys with #51 (both M1) and timers with #404. A `ManageStart` also says
  where the pointer is.
- `ManageFinish{seq, commands}` (WM to compositor) carries every
  decision: configure sizes, focus, close, the bind table, the saved state
  and the status record. Today it carries sizes, borders, raises, the
  keyboard focus, pointer warps and the saved state. Close comes with #52
  and the bind table with #51 (both M1), and the status record with #79
  (M3). The cycle's
  log records, when there are any, follow it in up to four `LogBatch`
  frames. The WM's loop never waits
  to queue a batch: one that finds no slot left free for the next answer
  stays in its log queue for a later cycle.
- `RenderStart{seq, dimensions}` and `RenderFinish{seq, placements}` let
  the WM place windows after clients acknowledge their sizes. For
  example, the WM can center a urxvt that chose a size in whole character
  cells. This render phase is planned (#596, M1).

The compositor then applies the cycle atomically, in one frame, once
issue #596 builds it. xmonad, by contrast, re-renders after every operation.

```mermaid
sequenceDiagram
    participant C as Compositor
    participant W as Window manager
    C->>W: ManageStart: what happened (new window, key, output...)
    alt the WM answers within 100 ms
        W->>C: ManageFinish: sizes, focus, key bindings, status
        C->>W: RenderStart: the sizes apps agreed to
        W->>C: RenderFinish: where each window goes
        Note over C,W: the compositor shows the whole change in one frame
    else no answer in 100 ms
        Note over C,W: the compositor lays windows out with its fallback
        Note over C,W: still no answer after 2 s: restart the WM
    end
```

Only decisions that change what windows are told wait for the WM. These
never touch the socket:

- popups
- layer-shell surfaces (bars and overlays that clients draw), from M3
  (#78), and lock surfaces, from M7 (#122)
- pointer drags, which are a compositor grab that the WM starts and hears
  the end of, from M1 (#48)
- ordinary typing

The compositor is to match keys against the WM's bind table (#51, M1),
so the WM never sees what the user types.

Commands are absolute ("geometry is X"). So they are idempotent: applying
one twice has the same result as applying it once. A pointer warp is the
one exception, so an answer carries one warp at most, and only when its
cycle moved the focus. The compositor drops a warp that comes during a
drag, as xmonad-contrib's `updatePointer` skips one.

The WM owns the keyboard focus. Each answer's `Focus` command names the
window that gets the keyboard, or none. The compositor tells the WM of
each window the user moves the pointer into and each window the user
clicks. From minor 4 it also tells the WM when the user moves the
pointer from elsewhere onto an output's empty part, and when the user
clicks there. An output's empty part is a part where no window is. A
move within the same output's empty part is no new enter. A warp is no
enter. Neither is a window that a layout moves or opens under a still
pointer, or one that its program draws at a new size there. A window
that closes or moves away from under a still pointer is no enter of the
part it leaves either. A move with a button held is no enter either, also when the
click that started it only focused. The release that ends a drag gives
the pointer to the window now under it, with no enter, so the next
click reaches that window's program. This is fixed: the WM hears only
what the user did. So a WM that warps the pointer never hears its own
warp as an enter. In the same way, xmonad's `clearEvents
enterWindowMask` drops the enters that its own layout makes. A click on
a window that does not have the keyboard reaches its program, unless the
last `Focus` says that a click only focuses. Then its release stays from
the program too, even when a new WM joins while the button is held. The
compositor decides that as the click comes, since it cannot wait for the
WM. With no WM joined, or one whose version lacks the command, the
compositor keeps its own rule: a new window and a clicked window take
the keyboard, and a click raises its window.

The transport is a `SOCK_STREAM` socketpair (ADR 0034):

- Each side starts its stream once with the magic `wmnd`, which never
  changes.
- Then come frames: a 4-byte length in network byte order, then a CBOR
  array of the message's type number and its map.
- The first frame each way is the hello frame, which holds at most 1 MiB,
  frozen. Types 1 to 3 are `Hello`, `HelloAck` and `HelloRefused`, and a
  first frame of another type is a failed start. Every later frame's
  framing and cap belong to the agreed protocol major: 16 MiB in the
  first, set in the schema.

Each language hides the transport behind one small framing module, so an
in-process transport stays possible.

### 4.2 Versioning

The hello is frozen (ADR 0034). Every key of `Hello`, `HelloAck` and
`HelloRefused` keeps its meaning forever, so any build can read any
peer's hello. A new key is optional and takes a number up to 23.

The protocol has one version, `major.minor`. The WM's `Hello` lists the
versions it speaks, and the compositor's `HelloAck` names the one they
agree on. Messages are grouped into families by subject:
**windows, outputs, input, status, session, log, diagnostics**. A family
is a namespace in the schema. It has no version of its own. The schema
holds windows, outputs, input, session, log and diagnostics today. Input
holds the keyboard focus and the pointer, and the bound keys of #51 (M1)
join it. Status
comes with #79 (M3).

A minor version adds optional fields, messages, enum values or oneof
variants. Every element records the minor it arrived in, its `since`.
Within a major version, readers skip keys they do not know. They refuse an
enum value or variant the schema lacks, so a sender checks the agreed
version before it sends one. A breaking change bumps the major version.

Nobody writes the version down: the generator derives it from the schema.
The major is the `N` that ends every family's package,
`wmonad.<family>.vN`, and the minor is the highest `since` of any element.
`just gen` writes both, as `wmonad_proto::generated::version` and
`WMonad.Protocol.Generated.Version`.

The version follows every schema change, before the first release too:
an addition takes the next minor in its `since`, a break the next major.
`just gen` keeps `protocol/versions.lock`, one line per version with a
fingerprint of its schema. It refuses a schema that changed while its
version did not, and `xtask check versions-lock` refuses a branch that
edits or removes a line (ADR 0012).

The hello records the agreed version, and so does a trace file's header,
so streams and replay files describe themselves.

On a major mismatch the compositor refuses the WM. The fallback chain
then takes the newest good generation it would not refuse, else the
stock WM, which ships with the compositor and always matches. The banner
shows the mismatch notice. Today the refusal is built: the chain comes
with #70 and the notice with #72 (both M2). Adapters would let
an older WM keep running across a major change. They would be generated
from the schema diff, for the messages that changed. They wait for the
first public release, because until then the stock WM and the owner's
build always match. The first package update in daily use that leaves a
mismatched compositor and WM reopens this.

A library call that needs a newer minor than the one agreed returns a
typed "unsupported" result and logs once. No library call needs it yet.
The focus and warp commands of minor 3 are no library call's result: the
core derives them from the model each cycle. So the runtime leaves out
of its answer each command the agreed minor lacks, and logs that once.
A diagnostic whose code is newer than the agreed minor is left out the
same way, since a reader refuses an enum value its schema lacks: the
generator gives each enum value its minor in both languages (#702).
The model still moves as if the command applied, and an older compositor
gives the keyboard to each new and clicked window itself. The typed
result comes with the first library call whose effect only a newer minor
can carry.

**Releases and versions.** Until the first Hackage upload, the major
version is `0.0`, which marks a build as not ready for others. Each
milestone close is an annotated git tag in this repository, and nothing
else is published. M0 is `0.0.0.1`, M1 `0.0.0.2`, and so on to the MVP at
the end of M4b, `0.0.0.6`. Rust crates use the semver equivalent, `0.0.N`.
No milestone is tagged yet, and the packages still say `0.0.0.0` and
`0.0.0`: releases are the owner's.

The first Hackage upload is `0.1.0.0`. From then on, versions follow the
Haskell PVP (`A.B.C.D`) strictly.

The protocol version is its own number and never follows package
versions.

`buf breaking` is to check the schema against the last of these
releases (#490, M2). Until the first release exists, it checks against
`master`.

Runtime facts are typed fields of `SessionStart`, which follows the Ack.
Its `Facts` holds `nested` and `xwayland` today. Facts for drm-lease and
HDR are planned with their research tracks (#138, R2, and #137, R1).

Fields for accessibility, input-method preedit and commit, and HDR hints
are not reserved in the schema. Each comes in a minor version with the
feature that needs it, since a new field is a minor version anyway.
Preedit is the text an input method shows while the user is still
composing it.

### 4.3 Schema and code generation

The schema under `protocol/` is the single source of truth (ADR 0007). It
is written in the Protocol Buffers IDL (proto3, the language of
`.proto` files): one file per message
family, in the package `wmonad.<family>.v1`, and one file for wmonad's
options. Only the IDL is used. The wire is CBOR, and each field's number
is its CBOR key. A Rust `xtask` generator (a build helper program kept in
the repository) reads the schema with protox, a `.proto` compiler in pure
Rust. From the schema it writes five things, and that is all it does
today:

- Rust types with cbor4ii codecs
- Haskell records with `cborg` codecs
- for the tests, a proptest strategy and a hedgehog generator for every
  message and enum, with a round-trip property for every message in each
  language
- the shared test vectors
- `protocol/versions.lock`, the fingerprint of each version's schema
  (section 4.2)

The CDDL (a schema language for CBOR) and the Markdown reference page
come in M2. The control socket's JSON is hand-written, not generated.

CBOR maps use integer keys. Generic derive encodings (serde, `serialise`)
are avoided, because the two sides would disagree on the wire.

Checks:

- `buf lint`, and `buf breaking` with its `PACKAGE` rules (`buf` is a
  schema linter and compatibility checker), which refuse
  a change that keeps protobuf's encoding but changes CBOR's (planned,
  #490, M2)
- golden bytes for the hello (saved expected output to compare against)
- the shared vectors, which the generator writes once and both sides
  decode (ADR 0007)
- fuzzing of the Rust decoder (planned, #77, M2)
- round-trip properties of every message in both languages, over the
  generated generators
- a cross-version CI matrix (planned, #136, M8)

### 4.4 Snapshot, who owns which facts, the saved state

The compositor owns facts: windows, outputs, seats, geometry and lock
state. The WM owns policy: tags, layouts and focus history.

The compositor sends each change as it happens, so it sends only the
differences. A new WM first gets every output and window, as the same
events. So its first `ManageStart` is a full snapshot, sent through the
same code.

The WM saves one state with the compositor: its model's tags, orders,
focus, views, per-tag layouts and floats, as opaque bytes the compositor
never reads. It sends the state with a `ManageFinish` when the state changes.
The compositor keeps the newest one and hands it to the next WM in its
first `ManageStart`, after the snapshot's events. So state survives
mod+q and crashes with no state file. A window whose output is gone
lands again as a new window does. A float among them floats on the
output it lands on, placed as a float moved to another output is
(section 5.2). There are no per-window states: the WM
drops a closed window from its own state.

The state is at most the schema's state cap, a per-major option beside
the frame cap: 4 MiB, a quarter of the frame cap, so the state and the
window snapshot share the next WM's first frame. The WM does not send a
state over the cap, and the compositor refuses one, keeping the one
before it. Each side logs a warning past half the cap, which the next look
at the cap reads. The state's first value is its version. A WM that cannot
read it rebuilds its model from the windows, with a warning.

Unknown windows are adopted and run through the rules with
`adopted = true`, once rules exist (#53, M1). Today the first snapshot's
windows open in the new WM as new windows do.

### 4.5 The `log` family

Log messages form the `log` family. It has two messages:

- `LogFilterSet` (compositor to WM), sent after the hello, on every
  change, and when the flood guard lowers or restores it. Each one sent
  gets the next generation.
- `LogBatch{records, dropped, filter_generation}` (WM to compositor)

See section 9.

### 4.6 Replay inputs and recording

The Haskell core never reads the clock or a random source. Instead it
gets them as inputs:

- one monotonic `now` per `ManageStart`
- a clock record and `rng_seed` in `SessionStart`
- a `ClockChanged` event, which carries a fresh clock record when the last
  one went stale
- timers as `SetTimer` and `TimerFired`
- a wmonad-owned SplitMix64 generator with named streams

File reads and command output are to come back as events too. These
inputs come as one design, because adding one later breaks every config
that reads it through `IO`. The build has part of it:

- The `now`, `rng_seed` and the SplitMix64 streams are built.
- The compositor sends the clock record, but the WM reads only its
  monotonic time, as the time of the session's first event. Reading the
  record's wall clock, so that a config has the time of day, comes with
  #405 (M4a), which builds it first or files it as its blocker.
- `ClockChanged` is in the schema, and the WM's runtime decodes it, but
  only a test sends it. The compositor sends it from M4a (#405).
- Timers, file reads and command output have no message yet (#404).

Recording happens in the compositor's tap, the one point every byte
between the compositor and its WMs passes. Both directions go through
it, the magic and the hello frames included. The tap outlives every WM,
so the recorder hears a WM's exit and the next WM. Each run of bytes
comes with the spawn number of its WM, the one its `SessionStart` sends
it: how many WMs the compositor started before it, counting one that
spawned and then failed to start. Each WM's bytes so frame in a stream
of their own. A WM's last bytes can still be read after the compositor
marks its exit, and a part of a frame it left never garbles the next
WM's. The WM's stdout and stderr are not recorded: the log hub has them.

The flight recorder is on in every session, from its start, with no
switch: a trace must already hold the cycles before a bug that nobody
saw coming. It is a ring with two byte budgets, fixed pilot values the
owner set on #61:

- 16 MiB of frames to and from the WM, the magic included
- 4 MiB of the WM's `LogBatch` frames, under their own budget, so a
  log flood cannot push the cycles out

Within each budget the oldest entries go first. Each entry counts its
bytes and the ring's bookkeeping for it, so many small frames hold no
more memory than the budget. `LogFilterSet` is an input and counts with
the frames. A frame bigger than its budget keeps no bytes: a note names
its type number and its length, since a cut frame cannot be replayed.
Bytes that do not frame, such as a bad magic or a length over the cap,
end the WM's session. The recorder keeps their first 4 KiB and nothing
more of that stream. Every entry carries its time on the compositor's
clock, the one that times the cycles' `now`. Markers record what the
compositor knows that is not bytes on the socket: a WM's spawn and exit,
a fallback step and a deadline miss. Notes and markers hold no bytes.
They count against the frames' budget at the size of their bookkeeping,
so they cover the same span as the frames around them. These values, and
the five traces below, are fixed, not config values: the recorder runs
from the session's start, before a WM and its config are there to set
them. A dump that no longer holds what went wrong raises the budgets, or
adds debug environment variables for them and the traces kept (the
tripwire below).

A trace holds window titles and the WM's log records, so it stays on
your machine. The request `wmonad msg dump-trace` writes the ring to a
`.wmtrace` file in `$XDG_STATE_HOME/wmonad/traces/`, beside the session
logs, and under `$HOME/.local/state` when `XDG_STATE_HOME` is unset or
relative, as the logs are. The folder and each trace are readable by you
alone. It replies with the file's path. It works with no WM joined: an
empty ring writes the header alone. The dump takes a snapshot on the
event loop, which shares the ring's bytes, and writes it on a thread. So
recording never stops for a dump, and the event loop never waits on the
file. The snapshot ends with the start of each frame that has not all
come, up to 4 KiB of it, timed by its first byte. A WM that hangs
part-way through a frame leaves one. One dump writes at a time. A
request while one writes waits for it, and the waiting requests take
their turns in the order they came. Each takes its own snapshot when its
turn comes. The file is written under a `.part` name that holds the
compositor's process id, and linked to its name when whole. So a failed
write leaves no trace, and two compositors that share the folder never
overwrite each other's, on a file system with hard links. One with none
takes a free name by a rename, which two dumps in the same millisecond
could race for. A failure replies with a refusal that says what to do.
The folder, the names and one dump at a time are fixed as well. The
protocol carries no setting of the compositor's own yet, so the folder
and its newest five stand as the owner ruled them. The names sort by
when each snapshot was taken, and dumps one at a time never prune each
other's files.

The file is named `trace-MS.wmtrace`, MS being when the snapshot was
taken, in milliseconds since the Unix epoch. The folder keeps the
newest five of the traces the compositor named, as the owner ruled on
issue #61. A trace you rename stays, and a part that a stopped compositor
left is removed. Only a request dumps for now: a dump on a crash, a
deadline miss or an invariant failure, and a full record mode, are not
built yet (#711).

A trace file is a CBOR sequence. Its first item is the header, a map:

| Key | Value |
| --- | --- |
| `format` | the trace format version, 1 |
| `source` | `recorded` for a dump, `synthetic` for a trace a test or tool made (`docs/agents/testing.md`) |
| `compositor` | the compositor's build |
| `protocol` | the protocol version the compositor speaks, `major.minor` |
| `agreed` | the version agreed with the joined WM, or null with none |
| `taken` | when the snapshot was taken, in milliseconds since the Unix epoch |

The config hash, GHC and RTS flags are not in the header: the WM sends
none of them yet (#711). The `rng_seed` and the outputs come in each
WM's `SessionStart` and first `ManageStart`, which the ring holds until
its budget drops them. A long session's trace so starts part-way, and
how a replay starts from one is #62's to decide. Each item after the header
is an entry, an array of its kind, its time in milliseconds on the
compositor's clock, then what the kind carries:

| Entry | Its items |
| --- | --- |
| `magic`, `frame`, `unframed`, `partial` | the spawn number, `to-wm` or `from-wm`, the bytes verbatim |
| `oversized` | the spawn number, the direction, the type number, the body's length |
| `spawned`, `exited` | the spawn number |
| `fallback` | nothing more |
| `deadline-miss` | the spawn number, the cycle's number, `soft` or `hard` |

Verbatim bytes keep old traces readable with the codec of their
recorded version.

Tripwire (#146): if, by the M3 close, no bug was diagnosed from a
recorded trace, stop extending the recorder. Tripwire for the budgets: a
dumped trace that no longer holds the cycle that went wrong raises them.
It may instead add debug environment variables for the ring's budgets
and the traces kept, beside the compositor's other `WMONAD_*` variables.

### 4.7 Backpressure

Every queue is bounded, and nothing blocks the compositor's event loop.
No log source gets a share of the ring or of a sink's queue: a source
that obeys a filter is bounded where it listens, and any other only by
the caps below (ADR 0038). The flight recorder's log budget is the
owner's ruling on #61, not a share of the log ring: ADR 0038's rule is
about the log ring, and the recorder keeps log frames apart so a log
flood cannot push the cycles out.

| Where | Bound | On overflow |
| --- | --- | --- |
| Cycles in flight | 1 | events coalesce into the next `ManageStart` |
| Bound keys during a cycle (planned, #51 and #56, M1) | 64-entry inbox | input held until the cycle ends, released at the soft deadline |
| Compositor to WM buffer | 32 MiB, two frames at the 16 MiB cap | WM treated as hung |
| WM log output | 16 KiB per batch, 64 KiB per cycle, 4096-record queue | drop oldest, count in `dropped`; a record bigger than a batch is cut to fit, its longest texts first, each marked by a `NAME_bytes` field; one that cannot fit even cut is dropped and counted |
| Log hub ring | 10000 records or 4 MiB | drop oldest |
| Each log record's message | 16 KiB | cut at a character boundary, `message_bytes` gives its length |
| Each log sink's queue, one thread per sink | 8192 records or 4 MiB | drop oldest, then a `comp.log` warning with the count |
| Control socket clients | per-client buffer | drop the client |
| Log followers | per-follower queue that holds the whole ring | drop oldest, then a `{"log":"dropped","count":N}` line |
| Flight recorder frames | 16 MiB | drop oldest frame or note |
| Flight recorder log frames (`LogBatch`) | 4 MiB | drop oldest log frame |
| Flight recorder notes, markers and oversized frames | the frames' 16 MiB, each at the size of its bookkeeping | drop oldest frame or note |
| Trace dumps writing | one, then a queue of at most one waiting dump per control client | the dump waits its turn, then snapshots the ring as it stands |
| Flight recorder frames being reassembled | one frame per direction for each of the two newest WMs, each at most the frame cap | the oldest WM's stream is forgotten |

## 5. The Haskell model

### 5.1 The pure core

Every event goes through one update function:

```haskell
-- The update function every event goes through (a proposal).
update :: Config -> Event -> Model -> LogW (Model, [Effect])
```

- `Event` is what the compositor reports. The internal events timer
  fired and task finished are planned with timers and `runIO`, whose
  design #404 decides. A new log filter is no event: the runtime keeps
  the filter beside the model and runs each step under it.
- `Model` is abstract. It stores each fact once, so it has no invariant
  that an operation could break and no check to run (ADR 0027,
  ADR 0028). A later shape that could be invalid argues for its check in
  its own ADR.
- `Effect` is data. Today it holds the compositor commands that place a
  window, draw its border and raise it. Spawn requests come with #52,
  status with #79, and timers and `RunIO` tasks with #404.
- `LogW` is the pure writer of log records: a step's records come back
  beside its effects, made under the session's log filter, which never
  changes the model or the effects.

User actions run in `Act`. `Act` is a pure state monad over the model, an
effect queue and a trace, with no `IO` and no `MonadIO`. It reads the
config the WM runs, so an action names no copy of a config value (ADR
0042). The library is to give `spawn`-style constructors and a command
EDSL (embedded domain-specific language: a small language built from
Haskell values), and bindings that run actions (#52 and #51, M1).

A binding that truly needs IO is to use `runIO`, which is planned. The
design of IO results as events in #404 decides it. It is to run off the
loop with a timeout and return its result as an event. IO needed to
build the config runs once, before the loop. No effect library appears
in public types.

This replaces xmonad's `X` monad, where any code can do any IO. It also
replaces xmonad's blocking nested loops.

Around the core sits a small IO shell. It works like this:

1. A reader thread fills a queue.
2. The loop folds one batch through `update`.
3. A guard forces each step under `try` and under the config's step
   budget, `configStepBudget`, 50 ms by default. When a step fails in
   config code, the code of a layout or named choice (see below), the
   guard tries the step again. Stock code is what replaces config code
   then: the stock `tall` layout for a layout, and the default config's
   choice of the same kind for a choice. The guard takes one of two ways,
   by how the code failed:

   - After a throw, the step runs again with stock code in the place of
     the code that threw, and of no other code. When that attempt throws
     in the code of another layout or choice, the throw blames and counts
     that code, and the step runs again with that code replaced too. Each
     code is replaced once, so a step runs at most once more for each code
     that throws in it.
   - After the first time the step runs past its budget, wherever it
     runs past it, the step runs once more with the stock config: stock
     code in the place of each layout, on each tag, and of each choice.
     Only config code that ran past the budget counts the failure. Code
     replaced without a failure of its own counts nothing, and neither
     does a run past the budget outside config code. When the slow code
     was a layout, or a choice that has stock code, that attempt runs only
     the library's code. Then the step stays near one budget, under the
     compositor's soft deadline of 100 ms (section 2.4). When the slow
     code was outside config code, or a choice with no stock code, the
     attempt can run past its budget again. Then the step takes two
     budgets before it is dropped.

   So a window whose opening failed still opens and tiles. The error
   diagnostic names the code, where the config made it, and what ran in
   its place, as the next paragraphs say. Its subject names the code and
   where it runs, a layout's place and tag, so that the ring of section 9
   keeps the diagnostics of each place apart. Each attempt at a step gets
   a step budget of its own. So does the forcing of the text of the error
   that an attempt throws. So an attempt that throws can take twice the
   budget, and a step can take its number of attempts times twice the
   budget. A step that throws outside config code, or in stock code, is
   discarded instead of half-applied, with an error diagnostic that names
   the step in the cycle's answer. So is a step whose attempt with the
   stock config fails. Neither failure blames config code. A choice that
   a command takes, such as a `RatioEdge`, has no stock code yet, since
   no step runs a command before the bindings (#51). The WM runs it as it
   is, in the attempt with the stock config too. Its throw drops the
   step, and none of its failures counts.

   The config's fault budget, `configFaultBudget`, counts the failures of
   config code by where the code runs, 10 in 60 s by default, throws and
   runs past the budget apart. For a layout, that is the layout at its
   place in the config's list of layouts on one tag. For a choice, it is
   the config's choice of one kind. The core records a layout's place
   where it runs the layout, so two layouts that share a name never share
   a budget. The failure that spends a budget sends one warning and
   quarantines that code where it runs. The warning's subject names the
   kind of failure, the code and where it runs, so the ring keeps the two
   kinds of quarantine of one code apart. Each step after that failure
   runs the stock code in its place, and never runs the quarantined code.
   A quarantine for throws ends when the
   WM restarts, since pure code throws again on the same input. It is also
   to end when the user picks that layout on that tag again: the guard's
   `layoutPicked` ends it, and the layout bindings (#51) are to call it. A
   quarantine for runs past the budget, which load can cause, also ends
   when the window ends, 60 s after the first of them. A throw that blames
   no config code drops its step alone. A run past the budget outside
   config code tries the step once more with the stock config. Neither is
   ever counted. Both budgets are config
   values: ADR 0044 picked the defaults, unmeasured. The step budget
   stops a step only where it allocates or yields, so the front door
   builds configs with `-fno-omit-yields` (section 6.1). A loop built
   without it that does not allocate, such as one in a dependency built
   with optimization,
   passes its budget unseen: the WM stops answering until the
   compositor's hard deadline restarts it (section 2.4).
4. One writer thread sends `ManageFinish` ahead of log batches.

Effects reach the compositor only as that cycle's commands.

Config code is what a config gives the WM to run: where a layout places
its windows, and what a named choice picks. The library holds it in
`ConfigCode`, an internal type of `wmonad:core` that users never see.
Only the constructors of layouts and named choices make it, such as
`layout` and `borders`. Each takes a name and a plain function, and
records where the config called it through `HasCallStack`. The name
stays in the layout or choice alone, never in the code. So a layout that
`named` renames is blamed by its new name.

Pure code runs config code with `call`, which takes the code's subject
from the layout or choice and forces the result under `mapException`.
A synchronous exception there comes out blamed on the
code: its subject and its place. When config code calls other config
code, as `mirror` calls the layout it turns, the innermost code keeps
the blame. The step budget's timer throws the step an exception of its
own, `StepTimeout`, asynchronous as a timeout is, and `call` blames it
as it blames a throw. So a loop in config code is past its budget and
names its layout or choice, and it counts toward the fault budget of the
code where it runs. Any other asynchronous exception, such as a stack overflow,
passes through unblamed. The timer knows its step's exception by the
step's number it carries, blamed or not, and the guard reads the blame
of a throw with `blame`.

A value whose forcing the budget stopped inside `call` keeps the
blamed exception. When a later step forces it again, it throws it as a
plain exception. That step's timer sees another step's number and
lets it through. So the guard drops the step as a throw that blames no
config code, never counted, and the WM goes on.

The step timer, the `StepTimer` effect, is the WM's one clock: the WM's
times come from the compositor. Its IO interpreter is the one place the
WM waits on real time. A test of the guard runs every step as a step of a
number it knows, and throws that step's `StepTimeout` itself, so it
waits on no clock. Another double gives each step in turn the outcome
that a test's script says, so a test can stop the attempt with the stock
config too, whose code never loops. One run test, `timerStopsLoop`, runs
the real timer: its WM loops in a layout that nothing else can end, so
the timer firing is
the one thing that can answer, and the test's deadline bounds the wait.
The run tests' other WMs have a step budget of an hour, so a stall of a
busy machine drops none of their steps. That the exception stops a loop
that does not allocate, in code built with `-fno-omit-yields`, is GHC's
behavior, which a spike showed and no test repeats.

The log guard forces each text of a log record under the step budget
too, when the record's turn to be sent comes. A text that throws becomes
`<log message threw>`, as logging.md says. A record whose text runs past
the budget is dropped whole and counted with the other dropped records.
A warning record and a warning diagnostic, `WMONAD-0014`, come in the
next answer. Each
text gets a budget of its own.

A subject is a layout or a named choice, by its name, and a choice also
by its kind, since two kinds may share a name. It is a closed sum type,
which bindings and rules join with #51 and #52. A type-level rule,
`NoRawFunctions`, walks `Config`'s `Generic` shape and refuses a raw
function anywhere in the config's types, with a compile error that names
the field. So no config code runs without its blame.

### 5.2 Windows and tags

Only the window says where it is (ADR 0027). A placed window stores its
home output and, for each of its tags, a spot: its rank on the tag and
when it last got the tag's focus. "When" is a sequence number, not a
time: each new one is above every other, so the highest is the most
recent. A tag's order is read from its windows, lowest rank first, and
its focus is the window that got it last. The windows live in an
`IndexedMap`, a map that keeps an index of its values, so a tag's order
is read with no pass over every window. The index is the only second
copy of a stored fact, and one module alone builds it.

A window that opens while no output shows a tag is not placed but waits
(ADR 0033). It stores the order it opened in, and it lands as a new
window does once an output connects. So no window is lost, and once the
unplug policy (#91) handles outputs going away, a KVM switch that takes
every output away loses none either. A window that a restart finds no
output for waits too. One that floated also stores where it floats, so
it floats again on the output it lands on (section 4.4).

```haskell
-- The stored shape, private to the core.
data TagId = TagId {tagOutput :: !OutputId, tagName :: !TagName}
data Window = Window
    { windowProps :: !WindowProps
    , windowPlacement :: !Placement
    }
data Placement
    = Placed !Home
    | Waiting !Integer !(Maybe FloatPlace) -- no output yet; the lowest opened first
data Home = Home
    { homeOutput :: !OutputId -- the home output of all its tags
    , homeSpots :: !Spots -- a Spot per TagName, never empty
    , homeFloat :: !(Maybe FloatPlace) -- Nothing while its layout places it
    }
data FloatPlace = FloatPlace
    { floatRect :: !FloatRect -- its middle as a part of its output, its size
    , floatRaisedAt :: !Integer -- the highest of all floats lies on top
    }
data Spot = Spot
    { spotRank :: !Integer -- lower comes first on the tag
    , spotFocusedAt :: !Integer -- the highest has the tag's focus
    }
data Output = Output
    { outputRect :: !Rect
    , outputFocusedAt :: !Integer -- the highest has the focus
    , outputViews :: !Views -- a rank per TagName it shows, one pointed
    }

```

An output stores the same two kinds of fact (ADR 0028). It stores when
it last got the focus, and the focused output is the connected one that
got it last. So the focus always names a connected output. A new output
takes the focus only if the config's `configConnection` says so, or if
it is the primary output, the first that `configOutputOrder` lists. It
shows the tag its `OutputStart` picks: a named choice (ADR 0015) given
the config's tag names and the output. The defaults, the first tag and
no focus, are what xmonad and awesome do. It stores a rank for each tag
it shows, in a map that is never empty, so it shows a tag at most once.

One of the tags an output shows is its pointed tag, the one that holds
its focus (ADR 0028). The map marks it, and its module's exports cannot
leave the mark on a tag the output does not show. The output's focused
window is the pointed tag's own focus, so the model stores no window and
no history for it. When the pointed tag holds no window, the output's
focused window is the focus of the first shown tag in `configViewOrder`
that has one. So an output that shows a window always has a focused
window. This is fixed: it is what an output's focus means. Viewing a tag
alone points at it, and a tag that joins the view leaves the pointer
where it is. A window the user focused keeps the focus while it is
shown. When the pointed tag holds no window, a tag that joins or leaves,
or a window that arrives without the focus, can change the tag that
gives the output's focus. If that tag holds the focused window, the
pointer stays and the window takes that tag's focus. Else the output
points at the first shown tag in `configViewOrder` that holds it. A
window that takes the focus points its output at its tag: the pointed
tag if that holds the window, else the first shown tag in
`configViewOrder` that does.

One rule covers the focused window leaving the screen. While another
shown tag holds the window, it keeps the focus. Else another shown window
takes it, picked by the cause (#47). A window action removes one window,
and the rest keep their order: a close, a close on one tag, a move to a
hidden tag or a toggle of its shown tag. So `configDeparture`
picks among the shown windows in the order the output shows them, below.
A tag action, a shown tag leaving the view, removes a group and reflows
the layout, so position decides: `configRefocus`, a named choice
(ADR 0015), picks. Its pick is given where
the focused window was, every window the output still shows, where
each is now, and which of them lie over others. The default,
`refocusUnder`, takes the window now under the middle of where the
focused one was, the one on top there, so the focus stays where the user
looks. `refocusNearest` takes the window whose middle is nearest that
point. When the pointed tag leaves and no window is shown, the output
points at its first shown tag.
A config cannot set `configRefocus`, `configLanding` or
`configViewOrder` yet: the library exports the config without its
fields until the config actions can reach them (#52).
A focus step on an output goes through the windows it shows, in the
order it shows them, from its focused window. The order is
`configViewOrder`'s, and the `Stepping` the binding passes says whether
a step wraps. The rest is fixed, because a cycling step goes
through the windows as the output shows them (#47 comment 8240214175).

Directional focus, `focusToward`, moves the focus to the nearest window
in a heading. It starts from the output's focused window, even one only
a second shown tag holds, which is fixed (#47 comment 8103454809).
Which window is nearest is the `Nearness` the binding passes, a named
choice (ADR 0015) with three built-ins, each following its strategy in xmonad-contrib's
`Navigation2D`: `byLine`, that module's default and the owner's,
`byCenter` and `bySide`. No key can run it until the key bindings exist
(#51). The stock config is then to leave it unbound and cycle instead,
as xmonad's defaults do (#47 comment 8085519107). The candidates are the
windows every output shows, the outputs in `configOutputOrder` and each
one's windows in the order it shows them. These rules are fixed:

- A stacked output offers only its top tiled window and its floats,
  because the others cannot be seen.
- The focus never goes on from one edge of the screens to the other,
  as in `Navigation2D`.
- With no focused window, the focus steps to the output in the heading,
  as `Navigation2D` steps between screens, so an empty output can be
  left by the same keys.
- When the nearness picks nothing, nothing changes, so a key pressed at
  an edge does no harm.

The pointer moves the focus as `configFocusStyle` says, a named choice
(ADR 0015) given what the user did, an enter or a click, and what
was under the pointer: a window, with what its program reports, or an
output's empty part. The default, `focusOnEnter`, focuses the
window the pointer enters and a clicked one, as xmonad's
`focusFollowsMouse = True` does (#47 comment 8085581390).
`focusOnClick` focuses only a clicked window. The window takes the focus
as `focusShown` gives it: its output takes the output focus and points
at a shown tag that holds it. The pointer's enter or click on an
output's empty part gives that output the focus, as `focusOutput` does,
when it does not have it, under the same style: `focusOnEnter` takes
both, and `focusOnClick` only the click. The keyboard then goes to that
output's focused window, or to none, and no output's own focused window
changes. xmonad does the same for an enter or a click on its root
window, by viewing the screen under the pointer. Whether the click that
focuses a window reaches its program is `configFocusClick`. The
default, `ClickPasses`, passes it, as KDE's KWin does, and
`ClickJustFocuses` keeps it, as xmonad's default does.

Where the pointer goes when the focus moves without it is `configWarp`,
a named choice (ADR 0015). It is given where the pointer is and the
focused window's rectangle, or the output's when it shows none. It is
also told whether the focus moved to another output. The default,
`noWarp`, never moves it, as xmonad's and awesome's defaults do.
`warpInto` leaves a pointer that is already in the rectangle, its edges
included. Else it moves the pointer into a box around a point of the
rectangle, as xmonad-contrib's `updatePointer` does. Its two pairs of
fractions, the point and the box's reach, are each a `Fractions` record
of one across and one down. `onOutputChange` keeps a warp for a move to
another output. `followOutputFocus` moves the pointer to the middle of
the newly focused window when the focus moves to another output, and
leaves a pointer that is already in that window.
Each answer decides the warp once, from where the focus was when its
cycle started to where it is at its end. So a step that moves the focus
to another output is never undone by a later step on that output. A
pointer enter or click that moves the focus starts that measure again,
since the pointer is where the user put it. A restored state, the
session's start and a joining WM's first cycle, which replays the
outputs and windows the compositor holds, never warp. This is fixed, so
that a warp can never start a loop of enters and a restart never moves
the pointer. A config cannot set `configFocusStyle`, `configFocusClick`
or `configWarp` yet (#52).

Config code reads the model through `WMonad.Model`, which exports no
lens and no constructor of a stored record (ADR 0028). A tag exists when
the model's set of tags names it, an output shows it, or a window is on
it. Three shapes join
these types when their issues build them: the `Borrow` of a pulled window
(#83), the host of a missing output's tags (#91), and places that are not
tags, for scratchpads and sticky windows (#112).

- A window can carry several tags, in the style of awesome and
  tyrannical. Each tag has its own ranks and its own focus. So order, focus and
  master are per tag. Swapping a shared window into master on one tag
  leaves its other tags alone.
- Floating, fullscreen, maximized and minimized are states of the window,
  because a Wayland window has one size and state. Floating is built
  (#48). Fullscreen is planned with #48 (M1), maximize with #104 (M4b)
  and minimize with #126 (M7).
- A floating window, a float for short, stores its place once: where its
  middle is, as a part of its home output's width and height, and its
  size. It also
  stores when it was last raised, as a sequence number. It keeps its tags
  and its place in each tag's order, so a window list can show it there,
  and it sinks back to that place (#48 comment 8291003647). Sinking a
  float leaves the focus where it is, which is fixed: the window stays
  shown, so the focus rule has no reason to move it. Its layout
  leaves it out. So each output's float layer is a derived view: the
  floats it shows.
- The focus actions come in two sets, as the owner ruled on #48. One
  goes through every window an output shows, tiled and floating, each
  float at its place in the order. The stock bindings are to use it
  (#51). The other set goes through one layer alone: the tiled windows,
  or the floats. A step through one layer goes from the focused window's
  place in the shown order, also from a window of the other layer. It
  lands where a step through every shown window would land after it skips
  the other layer's windows. This is fixed, because a cycling step goes
  through the windows as the output shows them (#47 comment 8240214175).
  Directional focus reaches a float by the rectangle it shows in.
- A move or a swap trades places across a tag's whole order, floats
  included, because a window list shows that order. The owner ruled so
  on #48: "doesn't a move or swap change the position in window list,
  which users can see?" (comment 8294229668). So a tiled window can
  trade places with a float beside it.
- Floating a window gives it the focus and puts it above every other
  float, as the owner ruled on #48: "yes, new floats appearing behind
  existing floats can be problematic UX, esp stuff like dialogs for a
  floating window". Floating a hidden window raises it without the
  focus, which is fixed: the focus is only on shown windows. Once its tag
  shows, it lies above the floats raised before it, but under the
  focused float, which stays on top by default (section 5.3).
- The rectangle that a tiled window takes when it floats is a named
  choice (ADR 0015), as #48 states. Its default is the size the window's
  program last asked for, and its other choice keeps the window's tiled
  place and size. Only the tiled rectangle is built until #596 keeps the
  requested size.
- Where a float shows is worked out from its stored place and its
  output's rectangle. So a move to another output, or an output that
  changes its size, never leaves it off the screen. On each axis along
  which it fits, its middle goes to the same part of the output, and then
  it moves the least distance that shows all of it. So a float in the
  middle of one output is in the middle of any other, as the owner ruled
  on #48: "proportional prob makes most sense, so centered is still
  centered no matter the target output size?", then "yeah if easy"
  (comment 8294229668). Along an axis where it is longer than its output, it
  keeps its size, because a program with a minimum or a fixed size can
  break when it shrinks. There `configFloatOversize` says where it goes.
  The default, `OversizeFromMiddle`, puts its near edge at the output's
  middle, so it does not cover the whole tiled layer.
  `OversizeFromEdge` puts it at the output's near edge.
- A tag belongs to an output (ADR 0025). Its identity is its home output
  (one monitor) plus its name. So `www` on the left output and `www` on
  the right output are two tags.
- All of a placed window's tags share one home output. The window stores
  that output once, so its tags cannot be on two outputs. A window that
  waits for an output has no tags and no home output (ADR 0033).
- Tags are dynamic, in tyrannical's style. They are created at run time
  from specs. Volatile tags vanish when empty. Rules can create tags.
  Dynamic tags are planned (#82, M3), and rules with #53 (M1). Today the
  config's tags are a list of names.
- A tag in the config's spec exists on every output, unless the spec
  narrows its list of outputs, which comes with the specs of #82. This
  is the default, `PerOutput`, of the config's tag scope (`TagScope`, a
  proposed name). Its other case, `Global`, gives one set of tags that
  moves between outputs, as in plain xmonad (issue #273).
- The config names each output once, and rules and keys use the names.
  Under a name, an output's identity is its EDID make, model and serial.
  EDID is the identity data a monitor reports. An output's tags outlive
  its connection (section 10). One pure `reconcile` handles start,
  hotplug, resume and restart. Output names and `reconcile` are planned
  (#91, M4a).

**Cross-output pull** is the acceptance test for multiple tags. It is
planned (#83, M3), and so are the rules below that name `Borrow`. Toggling a
tag that lives on another output "pulls" the window. The window records
the tags and ranks it left in `Borrow`. It moves to the target
output. Toggling again puts it back.

Explicit moves clear `Borrow`. `Borrow` is persisted, so a mod+q between
pull and return still works.

The test: GIMP on the left output's `gfx` is pulled into the right
output's `proj`. It is swapped into master there without touching the
order of `gfx`. Then it is toggled back to its old place.

Three more rules cover the edge cases:

- A `Borrow` counts as listing its home tags. So a volatile home tag is
  not destroyed while one of its windows is pulled away.
- With two tags viewed on one output, the config's `configViewOrder`
  says whose order comes first, and so whose master is the output's
  master: a named choice (ADR 0015) that compares the viewed tags. The
  default, `byShownOrder`, takes them as the output shows them, so a tag
  that joins comes last. `byLastViewed` puts the tag viewed last first.
  A window on several viewed tags shows once, at its place on the first:
  this is fixed, because an output gives each window one rectangle. The
  other reads of an output's tags, such as a new window's landing and a
  step between tags, keep the order the output shows them in.
- `toggleTag "proj"`, the number keys and the bar act on the focused
  output's copy of a tag. The actions come with #52, the keys with #51
  (both M1) and the bar with #81 (M3).

Each of these rules has one property in the M1 or M3 tests.

**Tag operations.** Each operation takes a `TagId`. A key or an action
names a tag of the focused output and passes that tag's id. An operation
that cannot apply changes nothing and returns an error of its own type,
so its caller can report why.

- Viewing a tag makes its output show that tag alone. Toggling a view
  adds the tag after the tags its output shows, or takes it away. An
  output always shows a tag, so its last view cannot be toggled off.
  Either moves the output's pointed tag as section 5.2 says above.
- Moving a window puts it on one tag and takes it off every other. The
  tag may be on another connected output. The window's home output then
  changes. A tag of an output that is not connected is refused, because
  no output would show the window there. Issue #91 lifts this when it
  gives such a tag a host.
- Toggling a tag on a window adds or removes a tag of the window's home
  output. A window keeps its last tag, so that toggle is refused. A tag
  on another output is refused until the pull exists (#83).
- Closing a window on one tag takes it off that tag. On its last tag,
  the window itself closes.
- Where a window lands on a tag it comes to is a config value: an
  `Arrival`, a place in the tag's order and whether the window takes the
  tag's focus. The place is a named choice (ADR 0015). Its pick is given
  the tag's windows split at the focus, and what each window and the
  arriving one report. It names the window to land just before, or none
  to land last. The library's places are `atMaster`, the master place,
  `aboveFocus` and `belowFocus`, just above or just below the focused
  window, and `atEnd`. The default is the master place with the
  focus. `configArrival` sets it for a new window. The move and
  toggle operations each take one from their caller. The actions that
  call them read theirs from the config, and come with issue #52.
- Which tags a new window opens on, when no rule names them, is a config
  value, `configLanding`: a named choice (ADR 0015). Its pick is given
  the tags the focused output shows, in the order it shows them, and the
  pointed one. Its type lets it return only some of them. The default,
  `landPointed`, picks the pointed tag, as xmonad puts a new window on
  the current workspace. `landFirstViewed` picks the first shown tag.
  `landAllViewed` picks them all, as awesome puts a new client on its
  screen's selected tags. A new window whose arrival takes the focus
  takes the output's focus, and the output points at its tag. So does a
  window that a move or a toggle brings to a shown tag. On a tag the
  output does not show, such a window takes the tag's focus, so viewing
  the tag focuses it. An output's focused window that moves keeps the
  focus where it lands, on another output too. A landing
  picks only viewed tags of the focused output because it is the default
  for a window that no rule places: a rule (#53) names any tag, on any
  output.
- Which window gets a tag's focus when the focused window leaves it is a
  config value, `configDeparture`: a named choice (ADR 0015). Its pick is
  given the windows that stay, in the tag's order and by recent focus,
  and its type lets it return only one of them. The default,
  `focusNeighbor`, picks the next window in the tag's order, or else the
  one before, as xmonad does. `focusRecent` picks the window that had the
  focus most recently, as awesome does. When an
  output's focused window closes, the same choice passes that focus. It
  picks as if one tag held every window the output shows, in their order
  and by when each last had the focus on any of its shown tags.
  The window it picks takes the focus, and the output points at its tag.
  This is the window action's pick of the one rule for a focused window
  that is no longer shown (section 5.2, above): a close, a close on one
  tag, a move or a toggle. While another shown tag holds the window, it
  keeps the focus, and the output points there.

The actions that step through outputs, or pick one by its place, go in
one order: `configOutputOrder`, a named choice (ADR 0015) that compares
two outputs by their ids and rectangles. `byPosition` sorts by the top
edge, then the left edge, as xmonad-contrib's `PhysicalScreens` does.
`byLeftEdge` sorts by the left edge first, so a row of outputs of
different heights still goes from left to right. `byListed` puts the
outputs a config lists first, in its order, and the others after them by
position. The first output a config lists is the primary output, and it
takes the focus when it connects. The default lists none, so it is by
position, with no primary. Once a config
names its outputs by their EDID identity (ADR 0025), its own order holds
whichever ports they are in. A step from one output to the next takes a
`Stepping`, as a step between tags does. So it can wrap, stop at the
ends or pass over outputs that show no window.

The number keys, which come with #51 (M1), count an output's tags in one
order: the tags of the
config's spec first, in the spec's order, then the output's other tags
by name. Cycling steps through the same order, as a `Stepping` says: a
named choice (ADR 0015). Its pick is given the output's other tags,
those ahead of the shown one and those past the far end, and whether
each has a window. It returns one of them or none, so a step never lands
on the tag it starts from. The caller gives the stepping, as it gives a
move its `Arrival`. `stepWrapping` goes on from the end to the other end
and visits empty tags, as xmonad's `moveTo` and awesome's `viewnext` do.
`stepStopping` does not step past the end. `stepNonEmpty` passes over
the tags with no window, and wraps.

The model stores when each tag was last viewed, as a sequence number
(ADR 0028). The "previous tag" of an output is the tag it viewed last
among those it does not show now. An empty tag outside the spec exists
only while an output shows it. So it is gone once its output views
another tag, and it is no output's previous tag.

### 5.3 Layouts and commands

A layout is a pure record with five parts:

- a stable `LayoutName`
- explicit state
- a pure `arrange` from the usable rectangle and the tag's resolved tiles
  to rectangles in integer physical pixels
- a command handler
- a versioned state codec

Composition is plain functions (`mirror`, `ifWider`, `named`,
`noBorders`), and the config's list of layouts is the cycle (ADR 0042).
They replace xmonad's type-level `Choose` and its `LayoutModifier` class.

A config imports the layouts from `WMonad.Layout`, one module for all
of them (ADR 0031). A layout gets a module of its own once it has state,
commands or options to fill one, and `WMonad.Layout` keeps exporting it.
The list type in the example is `NonEmpty`, from `Data.List.NonEmpty`
of `base`.

```haskell
-- A config's layouts, from WMonad.Layout. A tag starts with the first.
layouts :: NonEmpty Layout
layouts = ifWider 1050 tall (mirror tall) :| [mirror tall, noBorders full]
```

Two of the five parts are built: the name and `arrange`. The three
shipped layouts keep no state of their own, and answer no command of
their own. A layout's own state and its codec come with the locked
codecs (#71, M2). A layout's own command handler is not scheduled: it
comes with the first layout that needs one.

The master ratio and the master count are the tiling parameters. They
belong to the tag and not to a layout, so a change of layout keeps them.
The config gives the values of every tag that no layout command changed,
in `configTiling`. The defaults are 66% of the screen for one master.

The layout commands change one tag (ADR 0042). A tag's layout is its
place in the config's list, which a `Stepping` steps through, as it
steps through tags: `stepWrapping` goes on from the end to the start, as
xmonad's `NextLayout` does, and the first layout is one command. A
master ratio step takes its size and an edge choice, a named choice
(ADR 0015). `stayPut`, the choice the stock bindings are to take once
keys can be bound (#51), does not move a ratio that would reach or pass
0 or 1. So stepping back always returns to the ratio a tag started from.
`clampWithin` stops at the edge of a
range, as xmonad's `Tall` does, and `clampAndReturn` stops there too
but steps back to the ratio from before the clamp. A master count step
takes an edge choice too, for a step below 0: `countStaysPut`, the one
the stock bindings are to take, does not move the count, and
`countClampsAtZero` lands on 0, as xmonad's `IncMasterN` does. The model
stores only what a command changed: a tag with no ratio or count of its own takes
the config's. An output that shows several tags tiles with the layout and
tiling of its first viewed tag in the config's view order. The other
tags lend it their windows, and the commands act on the focused output's
first viewed tag. This is fixed, as the meaning of a view of several
tags. The view order is the config value that picks the first.

Every layout keeps four rules, and the tests hold each shipped layout to
them. It gives each window one rectangle. Every rectangle is inside the
usable rectangle. Together the rectangles cover it. A layout that tiles
lets no two rectangles overlap. A layout says whether it tiles or
stacks: Full stacks, because every window fills the screen. In a layout
that stacks, the output's focused window is on top: `update` returns a
raise command for it after it places the output's windows. This is
fixed. With any other window on top, the focus would be on a window that
cannot be seen. An output that shows a window always has a focused
window, so a stacked output always has one on top. While a float has
the focus, the tiled window on top is the one that had the focus last
on any tag the output shows. So the focus numbers of one output's tags
compare. A window that takes a tag's focus because the focused one left
the tag takes the number of the one that left, since the user did not
focus it.

A layout places only the tiled windows. The floats always lie above
them, as the owner ruled on #48: "yes floats always display above the
tiling layer". They stack by when each was last raised, as #48 states,
the one raised last on top.

A float that takes an output's focus goes above every other float by
default, for the stacking rule above: with another float on top, the
focus would be on a window that cannot be seen. That holds for a focus
step, directional focus, the pointer and any other action, and for a
float that arrives with the focus from another output. It holds too
when the focus moves to another output whose focused window stays the
same. An example is the pointer going from one output's float to a
float that reaches onto that output from its own. A float that takes
the focus of an output the focus is not on goes up too, under the
focused float. A change that moves no focus can still let another float
lie above the focused one: another output's float raised, or a float
that a view toggle shows. The focused float then goes back on top. A
change that neither moves the focus nor lets another float cover it
raises nothing, so the saved state stays as it was. A restart through
the state the last WM saved keeps the floats as they lay before mod+q,
except that a focused float another float covers goes back on top. The
restart can change which window has the focus, as when a window closed
while no WM ran, and a float it lands on another output keeps its old
raise. The WM applies
the raise after each event and each change an action makes. Whether it
does is `configFocusRaise`, a config value (ADR 0015). The default is
`RaiseOnFocus`. `KeepStacking` leaves the floats as they lie, because
the owner "can see some workflows not wanting this, like floating gimp
canvas w/ floating toolbars on top" (#48). A config cannot set it yet
(#52).

The compositor keeps one stack for all outputs, and a raise puts a
window above the windows of every output. So after every output's
geometries, `update` returns the raises of all outputs in one order,
from the pure function `stackRaises`. Each output's tiled window on top
in a layout that stacks comes first. Then come the floats of every
output, the one raised longest ago first. A float that reaches onto
another output so lies above that output's tiled windows too. Every
answer holds the raises, because commands are absolute. So a window that
the compositor maps on top as it opens goes back under the floats in the
same answer.

What the shipped layouts and their functions do is fixed, because it is
the meaning of their names. Another shape is another layout, and a
config can write its own once issue #361 makes that public.

- `tall` puts the masters in a column on the left and the other windows
  in a column on the right. The master ratio is the left column's share
  of the width. With no window on one side, the other side takes the
  whole width. A column shares its height evenly.
- `mirror` swaps each rectangle's x with its y and its width with its
  height, so `mirror tall` has its masters on top. The mirrored layout
  gets the name of the layout with `mirror` before it, as in
  `mirror tall`.
- `ifWider` compares the output's width in physical pixels, and takes its
  first layout only on an output wider than the number. A threshold in
  logical pixels waits for the output config of issue #91, which brings
  the scale.
- `named` gives its name to a layout, and to every branch of an
  `ifWider`, so a tag shows one name at any width. Across mod+q, a tag
  finds its layout again by name (#49). Two entries of the list may
  share a name, and a tag then keeps its place if its name still
  matches.

Two more things are fixed for reasons of their own. Rectangles are in
whole pixels and must cover the screen, so one rounding rule decides the
spare pixels: the master column's width rounds down, and the first
windows of a column take one more pixel each until the height is used.
The tiling parameters have bounds. A ratio is above 0 and below 1,
because 0 or 1 leaves one column no width whenever both sides have
windows. A master count is 0 or more, because a count below 0 names no
number of masters. The `masterRatio` and `masterCount` functions refuse
other values.

Maximize is a post-pass, run after the layout (#104, M4b). Two things decide a
window's border (ADR 0030), and the layout step applies them as it
places the windows:

- The config's border choice, `configBorders`, a named choice (ADR
  0015). For each placed window it is given whether the window is alone
  on its output, how many outputs are connected and whether the window
  is fullscreen. `smartBorders` is the default: no border on a
  fullscreen window, nor on a window alone on the only connected
  output. `noBorderWhenAlone` drops the border of a window alone on any
  number of outputs, and of a fullscreen one. `alwaysBorders` gives
  every window a border. A config can write its own choice. Issue #48
  builds the fullscreen state.
- `noBorders` on a layout in the config's list: none of its windows has
  a border, whatever the choice.

A window is alone when it is the only window its output shows, tiled or
floating. In a layout that stacks, the top tiled window counts as the
only tiled one, because only it shows. This meaning is fixed: a choice
that wants another sees the number of outputs and the fullscreen state
beside it, and `noBorders` turns borders off for a layout.

A float's border follows the config's choice too, as the owner ruled
on #48: "yes they are subject to the config same border rules". A float
counts for "alone" too. So a tiled window under a float keeps its
border, as the
owner ruled on #48: "wouldn't a border here help so you could tell if
the floating or sole tiled window was focused?", then "sure" (comment
8294229668). `noBorders` on a layout turns off the borders of the
windows that layout places, not a float's, because it is a modifier of
the layout (ADR 0030).

`update` returns a border command, on or off, after each placed
window's geometry. The compositor draws no border until issue #58,
which also brings the width and the colors.

Struts (space kept free for bars) come from layer-shell exclusive zones
(#78, M3).

A layout's own commands are to be a closed `StdCmd` plus named `Custom`
commands it declares. They are not scheduled, as its command handler is
not. The layout commands above change the tag, not its layout, so no
layout handles them. Handlers are to return `Handled` or `Unhandled
reason`, and an unhandled command is to be logged and linted, never
silently dropped.

Layout state is to be saved per name and version, with the locked codecs
(#71, M2). So a config edit resets only the layout that no longer
decodes.

MVP layouts: Tall, Mirror, Full with `ifWider` conditions.

### 5.4 Rules EDSL

This section is planned. Rules, with which rule set each field, come
with #53 (M1), and the lint with #73 (M2). `explain` comes with #117 and
the hit counts with #118 (both M6).

Rules are a deep embedding: a rule is a data value that code can inspect,
not an opaque function. Rules are named and ordered. They are built from
predicates (`className ==? "Gimp"`, `&&?`, `||?`) and actions (tags,
float, output).

Several interpreters read the same value:

- the evaluator
- the lint
- `explain`
- hidden bookkeeping (which rule set each field, hit counts)

Each rule has a stable id from its name or its `HasCallStack` location.

A rule's target is an output selector plus a tag (ADR 0025). The selector
is a sum type:

- the focused output, which a rule that names no output uses
- the window's own output
- a named output
- the first output the tag's spec allows

So `className ==? "mpv" --> toTag "media"` puts mpv on the focused
output's `media`. A rule may target a tag on another output, and it
creates the tag there if the tag is volatile. A rule that names an output
that is not connected still works. Its tag lives as a guest, a tag shown
on an output that is not its home (section 10).
Guests come with issue #91. Until then the move operation refuses a tag
of an output that is not connected, so such a rule waits for that issue.

Focus follows a window that a rule moves, as xmonad's `shiftAndView`
does. This is the default, and each rule can turn it off. Issue #53 names
that field. It also decides whether focus follows only a window that the
user launched.

Rules return a list of targets. Style fields are recomputed when properties
change. Placement is decided at the first configure, and redone only
while it is still provisional. In xmonad, by contrast, the manage hook
runs only once.

Opaque Haskell predicates stay possible as a named escape hatch. The lint
reports them as "cannot check".

The lint's MVP checks:

- rules that never match
- shadowed rules
- one match sending a window to tags on two outputs (two tags on one
  output are legal)
- a rule that targets a tag on an output that the tag's spec leaves out

### 5.5 Keymap

The `Key` type, its forms and the keymap's load checks exist (#51). The
rest of this section is planned. The bind table, its dispatch and the
compositor's warnings come with #51's second part (M1), and the bindings
a config writes with #52 (M1). `wmonad check` comes with #73 (M2), and
modes and submaps with #127 (M7).

Keys are a typed `Key` value: a set of modifiers plus an xkb keysym (the
number of a key's symbol). They are checked at compile time wherever
possible. There are three ways to write one:

- The combinators, `modKey .|. shift # xK_h`. `modKey` is the
  session's mod, `mod1` to `mod5` are Mod1 to Mod5, and `ctrl`,
  `shift` and `alt` (Mod1) are the rest. Modifiers join with `.|.` or
  `<>`, and `#` joins them to a keysym. A key with no modifier takes
  `noModifiers`, which is also `mempty`. Each keysym has an `xK_`
  name, so an unknown keysym name does not compile.
- A plain call, `key "M-S-h"` or `key "M-S-<Return>"`. GHC checks the
  string while it builds the config, so a typo is a compile error at the
  call (ADR 0032). The call needs no language extension in the config.
- A plain string through the `IsString` instance (`"M-S-h"`), with
  `OverloadedStrings`. This is a convenience, parsed when the config
  loads, not while GHC builds it. A string that is no key makes a key
  that throws `KeyNotParsed` when it is forced (ADR 0032). The load then
  reports the string and the file and line of its binding. The
  rebuild's `--check` run catches it before the new WM replaces the old
  one, so it never reaches the running session.

The string reads as in xmonad's EZConfig: modifiers, then one
character or a keysym name in angle brackets. `M-` is the session's mod,
`M1-` to `M5-` are Mod1 to Mod5, `C-` is Control and `S-` is Shift. A
character is one of `!` to `~` or a Latin-1 character from U+00A0 to
U+00FF, as in EZConfig. `parseKey` reads the same syntax from text at
run time, and `keyErrorMessage` says why text is no key.

A key keeps `M-` as a modifier of its own, `modKey`. The mod is Super on a session
that owns the keyboard and Super+Alt in a nested window (section 2.4).
A config does not know which session it runs in when it loads. So a
binding on `M-` follows the session's mod, as the reserved chords do.

wmonad differs from EZConfig on purpose in one way: the names in angle
brackets are xkbcommon's, as Wayland's keymaps are, so a config writes
`<space>`, `<BackSpace>`, `<Escape>` and `<Scroll_Lock>` where EZConfig
has `<Space>`, `<Backspace>`, `<Esc>` and `<Scroll_lock>`. A name of
one character is refused, and a config writes the character itself.
EZConfig reads `<L>`, `<U>`, `<R>` and `<D>` as the arrow keys, but
xkbcommon's `L`, `U`, `R` and `D` are capital letters, so a config
writes `<Left>`, `<Up>`, `<Right>` and `<Down>`.

The keysym names come from libxkbcommon's `xkbcommon-keysyms.h`, which
`just gen` turns into `WMonad.Core.Keysyms`. The plain call's check,
the `xK_` names and `parseKey` all take them from that one module, and a
test runs the plain call and `parseKey` on every name.

The docs and examples use `key` and the combinators. Strings are for
quick edits.

The keymap is a validated opaque value. A config makes each binding
with `bind`, which records the place the config called it, and the WM
checks the bindings when it loads the config (`WMonad.Core.Keymap`).
These fail to load:

- duplicates after xkbcommon normalizing
- prefix clashes, once submaps exist (M7)
- a plain string that is no key, or names a keysym xkbcommon lacks
- reserved chords (section 2.4)

Normalizing is case, as xkbcommon's `xkb_keysym_to_lower` gives it: a
keysym with a lower case form becomes that form with Shift. So `M-A`,
`M-S-A` and `M-S-a` are one key, as the compositor sees them, since it
matches the keysym a key types with no modifier and the modifiers held.
`just gen` writes the case pairs from the pinned libxkbcommon's
keysym header, since the core has no xkbcommon. A shifted symbol loads
as written: `M-:` and `M-S-;` are one key only on a layout that types
`:` with Shift, which the WM does not know when it loads. When the WM
pushes its bind table, the compositor is to warn of a binding that no
key of the live layout types. It is to warn of two bindings that the
live layout makes one key too (planned, #51).

The load forces the config's values first, each under the config's step
budget: the config, its tags, its layouts and their names, and each
binding's key, description and group. A value that throws, or runs past
the budget, fails to load too, and the two have codes of their own. The
load reports every error in one pass, each as a diagnostic that names
the binding or the value and its place. So a binding whose description,
group or action fails still has its key checked. A key has one error of
each kind at most, at the place of its first binding. A key bound more
than once is one error, and its text names the place of every other
binding of it, since a diagnostic has one place. A reserved chord is one
error too. So a config that binds `M-q` twice gets two errors: the
reserved chord, and the key bound more than once. A config that fails to
load is a failed start: the WM joins, answers its first cycle with the
diagnostics and no other command, and exits with 1, and the fallback
chain of section 2.4 follows. No stock keymap stands in.

So a bad keymap blocks the new generation: the rebuild's `--check` run
fails, and the old WM keeps running (section 6.2). xmonad instead
silently lets the later entry win.

The WM pushes the keymap to the compositor as a table with bind ids and
flags: repeat, on release, allowed when locked. Modes and submaps come
later, as state the compositor holds.

## 6. Reload and generations

### 6.1 Build and store

The front door owns builds. It is to keep GHC's build folder and binary
between builds, so GHC's own recompilation check decides what to
rebuild (ADR 0041, #591, M2). Today each build starts from a fresh
folder.

The ghc and stack routes build with `-threaded` and `-fno-omit-yields`
(ADR 0035, ADR 0044). The first lets the compositor end a WM while config
code runs. The second keeps GHC's yield points in loops that do not
allocate, so the step guard's time budget can stop them (section 5.1). A
build script's own flags are its own.

The flag covers only the config's own modules, the ones that `ghc --make`
compiles. The wmonad library, local packages that stack builds, and other
dependencies are built without it. A loop that does not allocate in such
a package built with optimization can still pass its budget unseen. So
can one in a config that a build script builds with optimization and
without the flag. The WM then stops answering, and the compositor's
hard deadline restarts it (section 2.4). That deadline is the backstop for
every loop the step guard cannot stop.

A build whose step fails, or whose steps leave no WM binary, keeps its log
at a fixed path,
`$XDG_STATE_HOME/wmonad/logs/build-error.log`, beside the session logs,
as xmonad keeps `xmonad.errors`. The front door moves the log there from
the fresh folder, so the next build, which empties that folder, leaves
it. The next build that succeeds removes it. A failed build is no
generation, so its log has no slot of its own.

A log that cannot move there stays in the fresh folder, and the build's
failure names that path. A build that succeeds but cannot remove the
kept log still gives its WM. A folder at the kept log's path is left as
it is, since a person or a script made it. A build that succeeds says
to move it. So does one whose step fails or whose steps leave no WM
binary. Each
case is a warning of the build, and the build's own result stands.

The rest of this section is planned: generations with #69 and the build
store with #68 (both M2). Today one slot, `generations/1`, holds the WM
that built last.

A successful build becomes an immutable numbered **generation** in
`$XDG_STATE_HOME/wmonad/generations/N/`. A generation holds:

- the binary
- `meta.json`: status, tries left, git revision and dirty flag, protocol
  range, state codec version, parent
- the build log
- a source snapshot

`current` and `last-good` are symlinks, flipped atomically. A binary
whose hash equals the current generation's reuses that generation. The
last good binary is never deleted.

Each new binary is probed with `--probe`, which prints the version list
its `Hello` sends, without starting it.

### 6.2 mod+q: build, switch, probation

1. The compositor runs `wmonad build --json` as its own child. The old WM
   keeps running. A compile or lint failure, or a new WM whose
   `--check` run finds its config fails to load, keeps the old WM and
   puts its errors on the banner.
2. On success, the compositor checks the new generation's probed
   version list. With no shared major it does not switch: the old WM
   keeps running, the banner shows the restart notice of section 6.4, and
   the new generation stays `current` for the next login. Otherwise the
   compositor keeps the WM's saved state and sends the old WM
   `Bye`. It starts generation N with `StartReason = Reload` and marks N
   `trial`.
3. **No prompt.** The switch is immediate. Probation follows: a trial
   period in which a failure rolls back. A crash, failed hello or hard
   deadline miss during probation rolls back to the previous good
   generation and restores the snapshot. The banner names both
   generations. After probation, N becomes `good`.

```mermaid
sequenceDiagram
    actor You
    participant C as Compositor
    participant Old as Running WM
    participant New as New WM
    You->>C: mod+q
    Note over C,New: build your config while the old WM keeps running
    alt the build fails
        C-->>You: banner with the errors
    else the build works
        C->>Old: stop
        C->>New: start, with the saved state
        alt the new WM crashes or hangs during probation
            Note over C,Old: roll back to the last good build
            C-->>You: banner naming both builds
        else it runs through probation
            Note over C,New: the new build is marked good
        end
    end
```

Probation is not built yet (#69, M2). Its length is to be a config
value, 10 s by default. Like the restart count of section 2.4, it judges
the WM, so the WM cannot send it, and #663 picks how it reaches the
compositor. M2 measurements may suggest a better default.

**What M0 builds.** mod+q runs step 1, then restarts the WM that built.
`wmonad build --json` prints one JSON object per line: each step of the
build as `{"event":…,"message":…}`, where the event is `notice`,
`success`, `warning` or `failure`, then the result. The result is
`built` with the WM's command line, or `no-config` with a message and
the stock WM's command line. It is `failed` with the failure's kind,
such as `step-failed`, and a message. A build whose step failed, or
whose steps left no WM binary, also names its kept log (section 6.1).

Before a new WM binary replaces the slot's, the front door runs it in
the config folder, as a stage of the build. It runs it with `--check`
and a report file in the fresh build folder. The check's stdout and
stderr go in the build log. The front door reads the report, one
diagnostic in hexadecimal a line, then removes it. A check that fails
keeps the WM that built before in the slot, on mod+q and at the
session's start alike. Its kind says how it failed. The kind
`check-found-errors` is a config that fails to load. The check lists
each diagnostic on a line of its own before the result:
`{"diagnostic":…}`, with its CBOR in hexadecimal. The result counts
them. So a check with many errors stays under the compositor's cap on a
line, the log hub's cap on a message of section 4.7. The compositor puts
each in its ring as the WM made it. At the session's start the front
door hands the compositor the result as one argument, which Linux caps
at 128 KiB, so many errors do not fit in it. The result names a report
instead: `logs/check-report` in the state folder, one diagnostic in
hexadecimal a line, as the WM's check writes it. The compositor reads it
on its reader thread, with the kept log, and puts each diagnostic in its
ring, as on mod+q. Lines that do not match the count,
or do not read, get the compositor's own diagnostic instead, which says
it could not read them. The kind `check-unreadable` is a report that the
front door cannot read, such as one from another wmonad version. The
kind `check-gave-no-report` is a check that ended without a report: it
crashed, was killed, could not start or wrote none. For these two the
compositor raises its own diagnostic, which says which it was and names
the kept log. A check that exits 0 passes only with its report, which is
empty for a config that loads. A report that lists errors fails the
check, whatever its exit code. The kind `check-timed-out` is a check
that did not finish within 10 s, the front door's time limit: the front
door kills it.
Otherwise a config value that never ends, or a `main` that waits before
it calls `wmonad`, would hang the rebuild and the session's start. No
step budget stops a loop that never yields. The compositor raises a
diagnostic with a code of its own, which names what to look for. The
limit is fixed, not a config value: at the session's start no config
has loaded yet, and on mod+q the config under check would set its own
guard. The front door reports each check's time as an event, and a
check that runs past half the limit gets a warning that names its time
and the limit. Tripwire for the limit: a real config's check past half
of it reopens the number. It may instead add a debug environment
variable for the limit, as section 4.6 does for the recorder's budgets.
The compositor logs each step. On `built` it ends the old WM and
starts the new one, and on `no-config` it starts the stock WM with a
notice that says how to start a config.

On `failed` the compositor keeps the old WM. Its reader thread reads a
kept log of up to 2 MiB whole. Of a longer one it reads the first MiB up
to its last whole line, and the last MiB from its first whole line. So
the event loop never waits on the file.
It raises an error diagnostic whose code names the kind:
a step that failed, steps that left no WM binary, a missing tool, or a folder
the build cannot write. Its output is an excerpt of the log. The excerpt
starts at GHC's
first error line (`FILE:LINE:COL: error:`) and keeps as many whole
lines as fit the ring's cut, so the first error stays whole where it
fits. The first error is looked for in the first MiB, then in the last.
The excerpt of a log with no GHC error keeps its last lines, and a last
line too long for the cut keeps its end. Blank lines at the end do not
count. An excerpt that stops where a read of the log stops is marked as
cut, as one cut to fit is. The diagnostic
takes its place from that first error, and its next step names the
kept log and the session's restart chord. The compositor logs the
failure as a warning with the same excerpt
and the kept log's path, since the log holds the whole output. A build
that ends without a result, and one that cannot start,
raise diagnostics of their own. The banner for these comes with #57, and
the version check, the saved state, `Bye` and probation come in M2.
Without `--build`, mod+q starts the same WM
again.

**A restart while a build runs.** The restart action takes a busy
policy, a named choice: `Queue` builds once more after the running
build, `Abort` ends the running build and builds again, and `Ignore`
does nothing. mod+q uses `Queue`. A config will bind other chords to
the other choices once chords are configurable (#51). An aborted build
gets SIGTERM with its process group, then SIGKILL after the 500 ms grace
period. A build that still runs when the session's teardown runs is
killed, so it never writes a WM where the next session builds. A
second SIGINT skips the teardown, and then the build keeps running
(#723). A planned restart is no
failure of the fallback chain, and it starts a WM again after the
supervisor gave up.

### 6.3 Login and crash loops

This section is planned: the login choice with #69 and the tries
with #180 (both M2).

At login the front door chooses a generation in this order:

1. `current`, if it is not bad and has tries left
2. else the newest good generation
3. else the stock WM

The front door decrements the chosen generation's tries before starting
it. This is systemd-boot's rule: a failure that kills the session still
counts.

In a session, a run of failures within a short time walks the fallback
chain of section 2.4.

### 6.4 Version mismatch and `wmonad doctor`

This section is planned: the mismatch notices with #72, `wmonad doctor`
with #74 and the library from git or Nix with #76 (all M2).

The usual mismatch is a package update while logged in. The running
compositor is then older than the library a mod+q rebuild uses.

The WM then runs at the highest shared versions. Otherwise the
compositor falls back to the last compatible good generation or the stock
WM. Either way it shows a **notice, never a prompt**: "wmonad was updated.
Restart your session to use the new compositor." It shows once per
mismatch.

A config pinned to an old Stack snapshot rebuilds to the same old
protocol, so the notice names the pin. A WM that needs a newer compositor
gets the stock WM and an upgrade notice.

`wmonad doctor` reports by default: it prints the `stack.yaml` change as
a diff and exits non-zero. `--fix-pin` edits only the `snapshot:` or
`resolver:` line. It keeps comments, saves a backup and prints the diff.
Login never edits files.

**The library before Hackage.** Until M8 a config gets the `wmonad`
library from git or Nix, in one of three ways:

- a `stack.yaml` `extra-deps` entry with a git URL, a commit and
  `subdirs: [haskell/wmonad]`
- a git submodule used as a path dependency
- a Nix flake input

This works from M2, the first milestone where a real config outside the
repository runs (#76).

The built WM binary reports the library commit it was built from. After
each build, the front door compares it with the compositor's build
commit. When they differ, it shows the mismatch notice. `wmonad doctor`
reports both commits and how to align them.

Proposal: `--fix-pin` also rewrites the `extra-deps` commit line. For a
submodule or a flake input, `doctor` prints the command instead.

Other checks (proposal):

- `XDG_RUNTIME_DIR` private
- GHC in the supported set
- last build log
- NVIDIA suspend settings
- XWayland
- portals
- protocol versions
- log locations

### 6.5 Later (M6)

These are wanted, and placed after the MVP:

- `wmonad preview`: a nested compositor running generation N against
  stand-in windows from a snapshot, with spawns stubbed
- a one-shot shadow plan: the new binary runs headless on the snapshot
  and prints binding, tag, migration and placement diffs
- a REPL attached to the running WM
- `wmonad msg explain`: answers "why is this window here", from the
  per-window manage trace plus a traced re-run of the pure layout

Rule ids and the manage trace exist from M1, so these stay cheap.

## 7. Status and bar

This section is planned. The status record and its feed come with #79
and the stopgap bar with #81 (both M3). The built-in bar comes with #110
(M5) and Waybar's protocols with #124 (M7), as the table below shows.

After each transaction (one manage cycle, section 4.1) the WM publishes a
typed `Status` record. It holds:

- tags per output, with state (visible, focused, urgent, occupied)
- the layout name
- every window title per tag, in order, with flags and an "also on"
  marker for shared windows

Publishing is an STM write of the latest record to a `TVar`. STM is
Haskell's software transactional memory, and a `TVar` is one of its
shared variables. This write cannot raise on a dead reader or wait on a
slow one.

Queue-style consumers get a bounded drop-oldest `TBQueue`. In-process
consumers run as supervised threads, whose exceptions become
diagnostics.

So no bar can block or kill the WM. In xmonad, crashes of the pipe to
xmobar are a known failure.

The record also goes to the compositor (status family). The compositor
caches it and serves JSON lines on the control socket: a snapshot, then
deltas with sequence numbers. The compositor outlives mod+q, so bars stay
connected.

Clicks come back as typed ids routed to the WM, never as markup in a
title. So a title cannot inject a click action.

| Stage | Milestone | Bar |
| --- | --- | --- |
| Stopgap | M3 (MVP) | i3bar-river on layer-shell, running `wmonad-status`. It merges WM blocks (tags, layout, one clickable block per title on the tag, focused one highlighted) with `xmobar -TSwaybar` blocks. Clicks call `wmonad msg` |
| Built-in | M5 | Compositor-drawn bar in the configured font, from styled spans via `wmonad-text`; per-output templates, i3bar-JSON input, outline fallback |
| Generic | M7 | ext-workspace and foreign-toplevel for Waybar. The SNI tray stays an external layer-shell client |

i3bar-river is an outside program. So it is a temporary dependency, and
neither the protocol nor the `Status` record relies on it.

## 8. Text rendering

This section is planned. The `wmonad-text` crate holds no code yet. Its
bitmap core comes with the banner (#57, M1), as "What each milestone
needs" below says. Fonts and styles come with #80 and the prompt with
issue #84 (both M3). The outline fallback comes with #109 and the
built-in bar with #110 (both M5).

Every piece of text wmonad draws itself (the bar, the prompt, the error
banner, popups) goes through one safe-Rust crate, `wmonad-text`. It has no
GL or Smithay dependency. It lays out runs of text in integer physical
pixels and rasterizes them.

**Fonts are a config value.** A font is a sum type:

- a bitmap font at a whole-number scale, drawn pixel for pixel from one
  strike (the bitmap set for one pixel size)
- an outline font (TrueType or OpenType) at a size

Configurable: which font each surface uses. Default: `monospace`, which
fontconfig (the font-lookup library) resolves to whatever the system has.
wmonad bundles no font for this. The owner's config sets Dina, a bitmap
font.

**Each surface takes its own style.** The bar, the prompt, the error
banner, the error log and popups each take a font, colors and padding
from the theme. Configurable: every part of every surface's style.
Default: one palette shared by all surfaces, and by the borders and the
bar's tray area.

**Bitmap fonts stay pixel-exact.** This is fixed, because it is the reason
bitmap fonts exist:

- a bitmap strike is drawn only at whole-number multiples: k = 1 at scale
  1, k = 2 at scale 2
- nothing is resampled by a non-integer factor
- the compositor draws each texture 1:1 on whole physical pixels, with a
  custom render element, because Smithay's stock element resamples at
  fractional scales

So a 4K panel at scale 2 needs no resampling. Fractional scaling is not
urgent, but nothing may block a 4K monitor.

`wmonad-text` reads bitmap fonts in three forms:

- PCF, the common form for bitmap fonts on Linux, gzipped or not, with an
  in-house parser
- BDF, with an in-house parser, because the existing BDF crate is EPL-2.0
- OTB, through skrifa

So a user's installed bitmap font works as it is, with no conversion.
It draws outline fonts through cosmic-text (a text layout library) and
swash (a glyph rasterizer). Glyphs a bitmap font lacks fall back to an
outline font, snapped to the bitmap line height, so titles never become
boxes. General GUI toolkits were checked: egui, iced and Slint cannot draw
a bitmap strike pixel-exact, and Dear ImGui can only through C++ FFI.

Tests:

- ASCII-art goldens
- properties on advances and positions
- a GL readback test proving nothing is filtered

**The error banner's font is fixed.** The banner embeds a small, openly
licensed bitmap font, so it works even when no font is installed and
while the user's config is broken. Its text colors follow the theme when
the theme loads.

**What each milestone needs.** M1 starts `wmonad-text` with its bitmap
core: the embedded banner font, ASCII, integer k, and one line with an
ellipsis. M3 adds what the basic prompt needs: configured fonts, runs and
the shared palette. Later milestones add the built-in bar, the outline
fallback and the rest.

**The prompt.** A basic native prompt arrives in M3: themeable, with tab
completion from `$PATH` and up and down for history. The compositor draws
it, and the WM drives it. Configurable: the prompt backend, native or an
external launcher such as `fuzzel --dmenu`. Default: native.

Research and side tracks for text:

- R3 studies an IME path (input method editor) and AccessKit (an
  accessibility library) for the native prompt.
- R4 studies crisp Dina in XWayland apps at 2x. XWayland clients are
  drawn at 1x and upscaled unless given a scale-1 space.
- S1 expands Dina's character set after a license check.

## 9. Logging and diagnostics

**One merged stream, owned by the compositor.** A custom `tracing` layer
turns Rust events into `LogRecord`s for a record hub. WM batches enter the
hub directly.

A target names where a record comes from. Targets are dotted (`comp.*`,
`smithay.*`, `wm.*`, `user.*`, `wm.stderr`). Rust targets come from module
paths: a wmonad crate's go under `comp.*`, and Smithay's and those of the
crates beneath it go under `smithay.*`.

Each record carries:

- a session-unique sequence number
- monotonic time
- level, target and process
- the message
- the event id: the cycle's `seq`, unique across WM restarts
- window ids
- the generation, from M2 (#75)
- the source location

A record holds no wall time. Each sink adds its own: the local time of
day on stderr, and UTC in the session file.

**Filter before encoding.** The compositor pushes the level table as
`LogFilterSet`. The WM's runtime keeps it beside the model and makes each
step's records under it. It is no event of `update`, and it never
changes the model. It is a frame to the WM, so the flight recorder
captures it, and a replay sees the same filter. A disabled `logDebug`
never builds or forces its message.

**Haskell API.** The API is `WMonad.Log`, with no third-party logging
dependency. It offers:

- `logError` to `logTrace`, and `logWith`, as pure `Act` actions with
  `HasCallStack` locations
- `LogW`, a pure writer of log records, for pure code outside `Act`.
  The core's `update` and its layout commands log through it today. A
  layout itself makes no records yet, and rules come with #53.

The runtime makes most of its own records through `LogW` too. The
warning for a record that throws is a `LogRecord` it builds directly.
No IO logger exists: `WMonad.Runtime.LogQueue` queues the records for
sending, as pure data, and they go out after each cycle's answer
(section 4.7).

A message that throws becomes a marker plus a warning. It never drops the
event.

**Priority writer and caps.** Log batches share the socketpair but go
after `ManageFinish`. A batch holds at most 16 KiB, and a cycle at most
64 KiB. The queue drops the oldest records and counts the drops. No
measurement backs these caps yet. Tripwire (#146): a WM batch whose
`dropped` count is above zero in normal nested use reopens them. A
flooding WM gets its filter lowered to `info`. Its records count, those
its queue dropped included. When its records within 5 s of the first
reach 2000 a second, the compositor sends it the live filter with every
level above `info` lowered to `info`. It logs one `comp.log.flood`
warning. One cycle's burst floods as a steady stream does. A WM whose
levels are at `info` or quieter is not lowered, since that would change
nothing. `wmonad msg log-level` still shows the live filter. After a 5 s
window the WM gets the live filter back, with one `comp.log.flood`
record. A flood within the next window lowers the filter again for twice
as long, up to 60 s, so the live filter comes back at least once a
minute. A change to the live filter ends a lowering at once and starts
the guard over. A WM that joins starts on the live filter with a guard
of its own. These numbers are fixed, not config values. They bound what
the log costs inside the compositor, a detail of how it is built and
nothing a user tunes, as the owner ruled on #651.

**CLI.** `wmonad log [--follow] [--json] [--event N] [--filter …]` reads
the live session, or the last session's file, or the journal from M4b
(#102). Today it has
`--follow`, `--filter`, `--json`, `--last N`, `--since SPAN`, and the
id filters: `--event N` for one cycle, `--since-event N` for every
record from that cycle on, and `--window N` for one window. The front door
`execve`s `wmonad-compositor log`, which renders each record with the
stderr sink's renderer, so both escape a record the same way. A line that
is not a record, such as the half-written last line of a crash, is left
out, and stderr says how many were.

Every command that talks to the control socket finds the session the
same way. The lookup is fixed, not a config value. It runs in the
command line before any config is loaded, so no config value can
change it. `WAYLAND_DISPLAY` names its socket, at
`$XDG_RUNTIME_DIR/wmonad/<display>.sock`. An empty, path or dot
`WAYLAND_DISPLAY` counts as unset. With it unset, or with that socket
refusing a connection or missing, the session is the only socket in
`$XDG_RUNTIME_DIR/wmonad` that accepts a connection. Any other failure
to connect to a socket, named or found by the scan, is an error naming
that socket. A terminal outside a nested session finds it too. A socket
that refuses a connection does not count, such as one left by a session
that crashed. With no socket that accepts a connection, the command
names the folder it searched and says to start one with
`wmonad --nested`. With several, it names the displays of the live
sessions found and says to set `WAYLAND_DISPLAY` to one of them.
`wmonad log` is the exception. It shows the last session's file
instead, with a warning when several run. When `WAYLAND_DISPLAY` is
unset or its socket refuses a connection or is missing, and the control
folder cannot be listed, `wmonad msg` reports the folder and the
reason. `wmonad log` treats that as no session and shows the last
session's file. With a running session,
`wmonad log` shows the records its ring holds. With none, it shows the
last session's file, `latest.jsonl`, and with two or more and no match,
the file and how to pick one. `--last` and `--since` cut either.

`--follow` then shows each new record. With no session running, it waits
for one to start. When the session ends, it says so on stderr and waits
for the next one, as `tail -F` does for a file, until it is stopped.
mod+q is no end: the compositor and its socket stay. A follower too slow
to read loses its oldest records, and stderr says how many.

`--filter DIRECTIVES` shows only the records that the directives let
through, such as `--filter wm.layout=trace`. The directives read as
`wmonad msg log-level`'s, and a target they do not name is not shown, so
`--filter info,wm.layout=trace` shows what the session keeps and the
layout's trace. Without `--follow`, it narrows the ring or the file,
which hold only what the session's filter let through. With `--follow`,
the session also makes the new records the directives let through, while
the follower is connected. The compositor then makes what the session's
filter or any follower's lets through. The WM gets that union as a new
filter generation each time a follower with a filter connects or hangs
up. A WM whose filter is lowered for a flood stays lowered through such
a change. A follower with a filter may not see the flood guard's own
records. So stderr says when a lowering starts and ends, and that one
lasts as the follower connects. The ring, the file and stderr keep only
what the session's filter lets through, and no other follower gets the
raised records. The 256 targets a filter keeps count the session's and
the followers' together, and a follower whose filter would pass them is
refused.

`wmonad msg log-level <target>=<level>...` changes filters live. Alone, it
prints the live filter, and with `--reset` it restores the filter the
session started with. The changes
survive mod+q, not logout. A filter, live or in `WMONAD_LOG`, is a list of
directives such as `info,comp.input=debug`. A directive with a target
names a dotted target (`logging.md`, "Targets") and matches it and the
targets below it by whole segments. The most specific directive wins.
`tracing`'s span, field and pattern directives are refused with an error,
never ignored. So are Rust module paths such as `wmonad_comp::input`
and numeric levels. A target must start with a root of the targets
(`comp`, `smithay`, `wm` or `user`), or it would match nothing. A
`WMONAD_LOG` with any such directive is refused whole, and the compositor
starts at the built-in default with a warning that says why. An empty
directive, as after a trailing comma, is skipped. A follower's filter
counts only while it is connected.

Live changes are for debugging a config or collecting logs for a bug
report. So there is no saved level file.

**Default level.** The level a session starts with is configurable in two
places:

- `WMONAD_LOG` in the service's environment, for example in a
  `systemctl --user edit wmonad.service` drop-in
- a config option, planned (#75, M2)

Precedence, lowest first:

1. built-in default
2. config option
3. `WMONAD_LOG`
4. live `wmonad msg log-level`

The WM is to send the config option's directives in its first message
after the hello (log family), and the compositor to merge them (#75).

**Sinks.** A sink is a place records are written to.

- M0-M3: colored stderr, a per-session JSONL file (`latest.jsonl`) and an
  in-memory ring
- M4b: journald, with `WMONAD_*` fields and a rate cap
- M6: `explain` prints and accepts event ids

Each sink writes on its own thread, from its own bounded queue (section
4.7). So a stderr pipe nobody reads never stalls the file or the event
loop. Sink threads never log through `tracing`. They leave notes, and the
hub turns them into `comp.log` records. On a panic, the hub adds a
`comp.panic` record and waits up to 2 s for every sink to write what it
was given. So the file keeps the lines that led to the panic.

The session file lives in `$XDG_STATE_HOME/wmonad/logs`, private to the
user. Each nested run writes a new `wmonad-N.jsonl`, starts another at
20 MiB and keeps five. `latest.jsonl` links to the newest. A run's live
file is locked, so another run never prunes it. A new file is linked and
old ones pruned only after its first line is written, so a full disk
never prunes the history. Headless runs write no file.

**Where config log lines go.** Lines a config logs (`user.*`) go to
wmonad's own store by default: the ring and the JSONL file, read with
`wmonad log`. This is the default because `wmonad log` is easier to find
than `journalctl`.

A config option, or `WMONAD_USER_LOG` in the service's environment, is to
send them to journald as well, or to journald only (#102, M4b). The
config option names are proposals. `comp.*` and `wm.*` records go to
journald from M4b as planned.

**Log viewer.** A viewer in the overlay is a later improvement, after the
feature work (not scheduled). The overlay is the compositor-drawn layer
that shows the banner and, from M3, the native prompt.

**Replay diffing.** The core's records are a function of its inputs, so
`wmonad-replay` is to regenerate them (#64, M1). A difference reveals
nondeterminism.

**Bans.**

- hlint bans `Debug.Trace` everywhere, and `print`, `putStr*`,
  `hPutStr*` and the other printing functions outside a module named
  `Console`, such as the CLI's `WMonad.Cli.Console`.
- clippy denies `println!`, `eprintln!` and `dbg!`, and disallows
  `std::io::stdout` and `std::io::stderr`. Only a program's `console.rs`
  and the log hub's stderr sink may make an exception to that ban.
- clippy disallows reading real time: `Instant::now` and `Instant::elapsed`,
  `SystemTime::now` and `SystemTime::elapsed`, jiff's `Timestamp::now`
  and `ZonedDateTime::now`, rustix's and libc's `clock_gettime`, and
  Smithay's `InputTime::now` and `Clock::now`, which both read
  `CLOCK_MONOTONIC`. Code reads time only through the `Clock` it is
  handed. The real read happens in `crates/wmonad-comp/src/clock.rs`,
  which also makes the real-time deadlines that waits only real time
  can end take. The one exception is xtask's budget timer in
  `crates/xtask/src/checks/budget.rs`, which does not depend on
  `wmonad-comp`. Until #56, `crates/wmonad-comp/src/headless.rs`,
  `nested.rs` and `protocols/seat.rs` read Smithay's `InputTime::now`,
  `protocols/presentation.rs` reads Smithay's `Clock::now`, and
  `crates/wmonad-compositor/tests/frames.rs` reads `CLOCK_MONOTONIC`
  to compare with Smithay's presentation times. It disallows
  `std::thread::sleep` everywhere.
- An exception to any of these bans is an `#[expect]` of the
  disallowed-methods lint whose reason starts with the ban's name.
  `xtask check banned-call-locations` checks that each exception is
  in a file `checks/banned-call-locations.toml` lists for that ban,
  and that `clippy.toml` and the data file name the same bans.

Diagnostics are a separate, stronger channel (ADR 0044). Each one is a
typed value with a stable code from the schema's
`wmonad.diagnostics.v1.Code`, shown as `WMONAD-` and four digits. It
says what went wrong and what to do next. The WM sends its own in a
cycle's answer, when the agreed minor has them. The step guard of
section 5.1 raises an error for a step that throws or passes its budget.
It raises a warning for a fault budget it spends, which quarantines the
code of a layout on a tag, or of a choice. The log guard raises a
warning for a log record that throws when the WM forces it, or runs past
the step budget, at the record's place in the source. That record goes
out after its cycle's answer, so its warning rides in the next answer.
The WM's load raises an error for each error it finds in the config
(section 5.5). The errors are a key that is no key, a keysym name
xkbcommon lacks, a key bound twice and a reserved chord. A value that
throws when the load forces it is one too, and a value that runs past
the step budget is one with a code of its own. A WM whose config fails
to load sends them in its first answer. The rebuild's check sends them
in the build's result, and the compositor keeps each in its ring. The
compositor raises its own for a hello it refuses, and for a WM that does
not start or exits by itself while it runs. It raises one for a build on
mod+q that fails, ends without a result or cannot start (section 6.2).
It raises one for a build that fails at the session's start (section
2.2). It raises one for a new WM whose check ended without a report or
wrote one that does not read, too. A check that did not finish in time
gets one with a code of its own. It raises one too when it stops a WM
for a fault in its session, or after the WM's connection closed while it
still ran. Such a stop says what the WM did in plain words, and the log
record of the session's end keeps the detail. When the connection closes
or fails, the compositor first waits the 500 ms an ended WM gets to
exit, on its own clock. A WM that exits within that time exited by
itself.

The compositor keeps every diagnostic in one ring of 256, beside the log
ring, and drops the oldest when it is full, counting each drop. It cuts
each text of a diagnostic to the length that lets a full ring's `errors`
reply fit the control socket's 1 MiB backlog, ending a cut text in `...`. Two
diagnostics are the same when their code, place and subject agree. A
repeat within 30 s of the first one bumps that one's count instead of
adding another. The entry keeps its place and its first time, and shows
the repeat's texts, the newest: what went wrong, what to do next and the
tool's output. The ring survives WM restarts, and `wmonad msg errors`
lists it, newest last. Each diagnostic also writes one log record at its
severity, with the code in its `code` field. The banner of #57 is to
show the severe ones. Logs never raise banners.

## 10. Session, input and outputs

Of this section, the build has the nested session and the neutral
window properties with their X11 branch. The rest is planned:

- login, the seat, VT switching, `SessionPaused` and `SessionResumed`,
  and the pointer settings (#90, M4a)
- suspend on the 4090, and `doctor`'s NVIDIA checks (#92, M4a)
- the `dm-tool lock` lock key (#94, M4a), and ext-session-lock with its
  invariants (#122, M7)
- output names, output config, the unplug policy, `reconcile`, idle
  blanking and VRR on resume (#91, M4a), and more VRR controls (#129, M7)
- dropping `non-desktop` connectors (#724, M4a)
- the keyboard settings (#617, M3)
- notifications (#86, M3), screenshots (#99), night light (#100) and
  auto-type (#101), all M4b
- XWayland and its clipboard bridge (#55, M1), its modes (#85, M3), and
  keys for push-to-talk (#130, M7)

**Login.** wmonad ships a standard `wayland-sessions` entry
(`Exec=wmonad-session`) plus the unit in section 2.2. Any display manager
that reads `wayland-sessions` lists it, and `wmonad-session` also runs
from a TTY. Nothing in wmonad depends on LightDM.

LightDM is the MVP's acceptance check. An old LightDM bug made Wayland
sessions exit after a failed `VT_WAITACTIVE`. That bug is **unverified**
on current LightDM. M4a tests it first, with greetd as the fallback.

**Seat and VT switch.** wmonad uses Smithay's libseat session, with the
logind backend. VT switching is a compositor binding, so it works with
the WM hung. Pause and resume follow niri's sequence, with a debug option
to force-disable connectors on resume. The WM gets `SessionPaused` and
`SessionResumed` to drop held-key state.

**Suspend on the 4090** is an MVP gate: outputs, tags and VRR (variable
refresh rate) must come back. `wmonad doctor` checks the NVIDIA settings:

- `NVreg_UseKernelSuspendNotifiers` for the open modules
- the sleep services
- the systemd freeze drop-in

VRR is re-applied per output after resume, behind a flag, for NVIDIA's
known black-screen case.

**Locking.** The MVP lock key runs `dm-tool lock`. It hands the screen to
LightDM's greeter on another VT. It should work once VT switching does
**(inferred**, not tested under Wayland**)**.

It is the MVP lock, the same one the maintainer uses under X11. The MVP
has no locker work.

It has one caveat. An open LightDM bug
(<https://bugs.launchpad.net/bugs/1806961>, status Confirmed, read
2026-12-20) can show the session unlocked when someone switches back to
the session's own VT. Another VT still asks for a login. wmonad sees only
a VT pause and resume, so it cannot know a lock happened.

After the MVP (M7), ext-session-lock (the Wayland screen-lock protocol)
lets the lock key run any external locker (swaylock and others), or a
native one.

The WM protocol never has an unlock request. The other lock invariants
come with ext-session-lock in M7:

- While locked, the WM gets no input beyond a pre-registered allowlist.
- A WM crash or reload while locked changes nothing on screen.
- New outputs come up blanked.

**Outputs.** The config names each output once, and rules and keys use
the names. Under a name, an output's stable identity is its EDID. Every
tag belongs to an output (section 5.2), and it survives hotplug and
resume.

Connectors with the DRM `non-desktop` property never reach the WM as
outputs. A VR headset such as the Bigscreen Beyond 2e is one.

Output config (mode, refresh rate, position, transform, scale, VRR) sits
in the config entry that names the output. Issue #91 decides how an entry
matches a monitor.

Unplug policy (M4a):

- The tags of a lost output become guests on the focused output and keep
  their home. A guest is a tag shown on an output that is not its home. A
  local tag is a tag on its home output.
- Guests stay separate from local tags of the same name. The number keys
  act on local tags, and the bar shows guests after them. This is fixed
  for now, because merged tags could not go home in their old order. A
  config value that merges them stays possible.
- Guests go home when their output returns, with their window order.
- An unplug moves no window. A window that was pulled to a tag of the
  lost output stays on that tag. So an unplug and a replug put every
  window back where it was.
- A spec tag whose only outputs are missing stays hidden until a rule or
  an action targets it. Then it appears as a guest. This is fixed: an
  empty guest tag would only fill the bar.

A KVM switch (one keyboard, monitor and mouse set shared by several
computers) makes this a daily event. Every monitor detaches and
re-attaches, often in another order and sometimes flapping. Windows and
tags must end up where they were. `reconcile` debounces a burst of output
events into one pass.

Idle blanking turns outputs off after a configured time. It wakes on
input and honors idle inhibitors.

**Input settings.** These come from the config, and the compositor
applies them:

- keyboard repeat, and XKB rules, model, layout and options (#617, M3)
- libinput pointer settings, and the cursor theme and size (M4a)

**Daily desktop tools (MVP).** The MVP covers these everyday tools.

*Notifications* come from an external layer-shell daemon (mako or dunst)
started from autostart. Its dismiss keys are bound to its own command
(M3).

*Screenshots* use a screencopy protocol that grim and slurp support. The
config binds full-screen, region, and region-then-open-in-an-editor
variants (M4b). Portals and screen sharing stay M7.

*Night light.* A night light (gammastep or wlsunset) works through
wlr-gamma-control on the DRM outputs (M4b).

*Password auto-type* (keepassxc, M4b) needs a way for one client to type
into another. Wayland does not give that by default.

keepassxc 2.8 (October 2026) does Wayland auto-type through XDG desktop
portals. That this is the RemoteDesktop portal with libei input is
**(inferred)** and **unverified**. libei is a library for emulated input,
and EIS is its server side.

Proposal: wmonad offers an EIS endpoint (the pure-Rust `reis` crate)
behind a minimal RemoteDesktop portal backend. It injects the typed keys
into the focused window, Wayland or X11 alike.

Until that works, two paths remain. keepassxc run as an X11 client can
type into X11 windows through XWayland's XTEST **(inferred)**. And
keepassxc's browser extension fills Firefox with nothing from the
compositor.

The global auto-type key is a wmonad binding that asks keepassxc to
start. How keepassxc takes that request (a command, D-Bus or the
GlobalShortcuts portal) is **unverified**.

**XWayland.** XWayland support is a config value with one constructor
per mode:

- no XWayland at all
- started on demand, when the first X11 app opens
- started with the session

Each mode that runs XWayland takes setup commands, run every time
XWayland starts, such as `xrdb -merge ~/.Xresources` or `xset +fp` for a
bitmap font path. Default: started on demand, with no setup commands.

wmonad runs one XWayland instance, using Smithay's own X11 WM. It does not
use xwayland-satellite, which drops the X11 instance name that some window
rules match on.

Clipboard and primary selection are bridged both ways between X11 and
Wayland clients.

Properties reach the model as one neutral record with an X11 branch, so
X11 never leaks into core types. In xmonad, by contrast, the core types
are X11 types.

Keys go to XWayland only when an X11 window has focus. An opt-in mode
covers push-to-talk.

**Research tracks.**

- R1: HDR and color management. Smithay has none, KWin is the reference,
  and fields are reserved.
- R2: drm-lease for the headset. It is in scope but not mission critical.
  VR uses another session until then.

VRR controls beyond restore-on-resume come in M7.

## 11. Testing hooks

**Deterministic core.** `update` is pure and total, with time and
randomness as inputs. Properties run on the model, and state-machine
tests are planned (#65, M1). They cover:

- the output focus: a connected output has it, and connecting one moves
  it only to a new output whose connection takes it, or to the primary
  output
- the tag independence property: an operation on one tag never changes
  another tag's order
- the outputs show each window at most once
- toggling a tag on a window twice restores the window's tags
- only opening and closing a window change which windows the model
  holds
- stepping through an output's tags visits each once, and the previous
  tag is the one viewed before
- codec round trips

**Replay.** Replay is planned (#62, M1). A flight-recorder trace that
holds the WM's session from its start replays into the WM alone,
exactly. How a trace that starts
part-way replays is #62's to decide. A replay reports the first point
where it diverges. A shrinker turns a
failing trace into a regression test under `test/traces/`.

Committed traces come from synthetic or scripted sessions only. Traces,
logs and screenshots from a real user session never enter the repository.

**Headless compositor.** Real Wayland clients and a fake WM run in one
test process, asserting text snapshots. Fake WM binaries exercise every
fallback path, as the chain grows (#70, M2). Pixel goldens, which come
with the border (#58, M1), are to use the CPU pixman renderer.

**Protocol corpus.** Both languages read every vector. The vectors of an
older protocol version stay, and must still decode.

**Nested, session fakes, hardware.** Daily development uses the nested
backend. There are no VM tests. The session side (logind and libseat,
sleep inhibitor, display-manager launch, journald) is to be faked in
CI, and wmonad's calls to it asserted (#90, M4a). Anything needing the
4090, VR, real login, lock or suspend is a manual checklist.

Test rules for contributors are in `docs/agents/testing.md`.

## 12. Extensibility and contrib

Users extend wmonad in Haskell without forking it.

This section is planned. Rules come with #53, event handlers with #343,
the extension point with #52 and extension state with #179 (all M1), and
a config's own layouts with #361 (M8). Named commands, `onCommit`, the
`Extension` record with `extend`, and the tiers are not scheduled.

**Narrow, typed hook points.** The hook points are:

- rules
- layouts
- named commands
- `onCommit`: a read-only snapshot after each transaction, replacing
  xmonad's `logHook`
- event handlers: pure `Act` code that runs after the core has handled
  an event, such as a window closing (#343). The effects they return run
  async and time-limited.

**An `Extension` record** (proposal) doubles as a manifest. It lists the
name, version, required compositor capabilities, state keys, rules,
commands and documented options.

`extend` applies an extension once by name and records what it claims.
So `wmonad check` rejects two extensions binding the same key or state.

**Extension state** uses namespaced keys with a lifetime (volatile,
reload, durable) and a versioned codec. xmonad instead keys extension
state by type name.

**Tiers** (proposal):

- core `wmonad`
- `wmonad-batteries`, in the same repository, with an owner and tests per
  module
- community `wmonad-ext-*` packages in their authors' repositories,
  GPL-compatible

**Capabilities come only from the core protocol.** Community packages
combine capabilities but cannot add them, so they stay pure Haskell. New
Rust features are in-tree crates behind cargo features. There are no
dynamic plugins.

**Room for effects, without shipping them.** The core has no compositor
effects (decided), but nothing may rule them out. Per-window opacity,
such as xmonad's `FadeInactive`, must stay possible. It could come as a
small configurable feature, or as an extension example that proves the
hook points can carry it (not scheduled).

Opacity never applies to a fullscreen window, so direct scanout stays
possible. Direct scanout shows a window's buffer on screen without the
compositor redrawing it.

**Room for tabbed groups.** Layouts see resolved tiles, not the stored
windows. So a group can later look like one tile to a layout, as contrib
or native. How a group is stored is a question for its own issue, in a
new codec version (ADR 0027).

## 13. Security and robustness

**Threat model.** As in niri, unsandboxed programs of the same user are
trusted, since they can already read the user's files. Protections target
sandboxed clients, other users and accidents. A buggy config or WM crash
must never unlock the session or expose anything.

**WM socketpair.**

- It has no path on disk.
- It is `CLOEXEC`, and only the WM's end is inherited.
- Spawned processes never inherit it.
- `SO_PEERCRED` cannot identify the WM, because a socket pair reports the
  credentials of the process that made it. The points above protect it
  instead.
- The fd number is never put in an inherited environment variable.

**Control socket.** It lives at
`$XDG_RUNTIME_DIR/wmonad/$WAYLAND_DISPLAY.sock`:

- in a 0700 directory, with the socket at 0600
- at its path only once it accepts: it is made under a staged name and
  renamed into place, so a client that sees the path can connect
- made only after the backend's slow setup, such as the nested window,
  just before the event loop that answers it runs
- peer uid checked
- no `/tmp` fallback
- non-blocking, with per-client limits

It speaks JSON lines, one request or reply per line. The JSON is
hand-written, not generated (section 4.3).

A request names itself in its `request` field, and nothing else is
allowed in the object yet:

| Request | Reply |
| --- | --- |
| `{"request":"version"}` | `{"reply":"version","compositor":"0.0.0","wm":{"protocol":"1.2","build":null}}`: the joined WM's protocol version, as its hello agreed, and its build, as its hello named it; `wm` is `null` while no WM is joined |
| `{"request":"quit"}` | `{"reply":"quit"}`, then the session ends |
| `{"request":"dump-state"}` | `{"reply":"dump-state","outputs":[...],"windows":[...]}` |
| `{"request":"log-level"}`, with `"set":"comp.input=debug"` or `"reset":true` | `{"reply":"log-level","directives":"info,comp.input=debug"}`, the live filter after the change |
| `{"request":"settled"}` | `{"reply":"settled"}`, once nothing the WM decides is pending |
| `{"request":"dump-trace"}` | `{"reply":"dump-trace","path":"$XDG_STATE_HOME/wmonad/traces/trace-….wmtrace"}`, once the flight recorder's ring is written to that file, after any dump that writes before it |
| `{"request":"errors"}` | `{"reply":"errors","diagnostics":[{"code":"WMONAD-0001","severity":"error","count":2,"what":...,"next":...}],"dropped":0}`: each diagnostic the ring keeps, newest last, with `file` and `line`, `subject` and another tool's `output` when it has them, then how many the ring dropped |
| `{"request":"log"}`, with `"follow":true`, and `"filter":"wm.layout=trace"` | each record the log ring holds, as the line `latest.jsonl` has; then the connection closes, or, with `follow`, `{"log":"caught-up"}` and each new record; with `filter`, only the records it lets through |

Nothing the WM decides is pending when the joined WM has answered every
manage cycle and no event waits for the next one. It is not pending
either when no WM is joined and none is due. A WM is due while its
supervisor starts it, and not once the supervisor gives up. A restart is
pending while its build runs, and from the end of the old WM until the
new one joins or the supervisor gives up. Until then
the `settled` reply waits, and the requests after it on the same
connection wait behind it, so the replies keep the order of the
requests. Tests wait on it instead of sleeping.

A `log` request hands the connection to a log follower: a thread and a
queue of its own, which holds the whole ring, so a reader that stops
reading holds back only itself. It writes the replies still queued
first, and the lines after the request get no reply. Past its queue it
drops the oldest records, and the line `{"log":"dropped","count":N}`
comes before the next one. A notice about the log, such as that the WM's
filter is lowered for a flood, comes as
`{"log":"notice","message":...}`. A follower that follows ends when its
client hangs up, which the event loop watches for, even if it has
nothing to write. A client that only shuts down its writing still
follows. One that only reads the ring ends at its first write after its
client goes. Either ends when the session ends, and holds the client's
place among the 128 until then. A `filter` narrows what the request gets
to what it lets through, the ring's records included. Directives that do
not parse, or that would pass the 256 targets, get `directive`. A
compositor with no log ring refuses the request with `no-log`.

Each output has a `name` and a `geometry` (`x`, `y`, `width`, `height`).
Each window has an `app_id`, a `title` and a `geometry`. The app id and
the title are `null` until the client sets them.

A line the compositor cannot answer gets `{"error":KIND,"message":...}`.
KIND is one of these:

- `malformed`: the line is not a JSON object with only a string `request`
  field.
- `unknown-request`: the compositor does not know the request. The reply
  names it and lists the known ones.
- `too-long`: the line has more than 16 KiB. The compositor then closes
  the connection.
- `busy`: 128 clients are connected already, the most the compositor
  serves at once. It sends this reply to the next client that connects,
  then closes that connection.
- `directive`: a `log-level` directive does not parse, or the change
  would leave the live filter more than 256 targets. The filter stays as
  it was.
- `no-log-filter`: the compositor did not start the process's logging, so
  it has no live filter. Only a test builds one so.
- `no-log`: a `log` request reached a compositor that keeps no log ring.
  Only a test builds one so.
- `follower`: a `log` request's follower could not start, because the
  connection could not be shared with it or its thread did not start.
- `dump-trace`: no state folder was found, the traces folder could not
  be made, the trace file could not be written, or the dump's writer
  stopped. The reply says what to do. A dump asked for while another
  writes is no refusal: it waits for its turn.

Blank lines get no reply. A client with more than 1 MiB of unread
replies has stopped reading, and the compositor drops it. It also drops
a client that sends more than 1 MiB behind a waiting `settled` or
`dump-trace`, and one that hangs up for good while either waits. A dump
that has started still writes its trace then. One that waits for another
dump is dropped with its client. The replies to the lines after a
waiting request wait too, so they keep the order of the requests.

`wmonad msg <request>` is the command-line client. It finds the session
as section 9 describes, sends one request, and prints the reply as one
JSON line. `wmonad msg` exits with one of these codes:

- 0: the compositor answered.
- 1: the compositor refused the request.
- 2: the command line is wrong.
- 3: the session could not be found, or no reply came within five
  seconds, for example, for `settled`, because the WM has not answered yet.

It has two roles. `observer` covers queries and events, for bars.
`controller` covers commands. M0 has only the controller role, for
`wmonad msg`. The observer role arrives with the M3 status feed.

There is no generic `exec`. Spawning goes through the config's named
actions, once they exist (#52, M1).

The compositor answers its own queries while the WM is hung, and is to
forward WM-level ones with request ids, from the first of them (#79,
M3).

**Text on stderr.** In the errors and messages it writes on stderr
itself, `wmonad` shows a control character other than a newline or a tab, and a
character stderr cannot encode, as `\u{XXXX}`. A build log,
with the lines that frame it, prints byte for byte. The line the WM
writes to say why it exits shows the same escape for a character stderr
cannot encode, and a space for each control character. This escaping is
fixed, not a config value, so that a character in foreign text never
stops a line from printing.

**Privileged Wayland protocols.**

- They are allowed for unsandboxed clients.
- They are denied to `security-context-v1` (Flatpak) clients unless their
  engine is allowlisted.
- `xwayland_shell_v1` is only for XWayland.
- Direct screen capture is denied to sandboxed clients.

One filter function decides from each protocol's privilege class, which
its row declares (section 3), with a unit test per row. The rows declare
their class today, and every protocol served is open to every client.
The filter is planned (#98, M4b), and XWayland's protocol with #55
(M1). A global is a
protocol interface the compositor advertises to clients.

**Untrusted strings.** Titles and app ids never reach a shell. Processes
get argv vectors. Status clicks are to be typed ids (#81, M3).

**Robustness.**

- No `unwrap`, `expect` or blocking calls on the Rust event loop.
- No partial functions in Haskell, plus the step guard (section 5.1).
- Every queue is bounded (section 4.7).
- Every persisted format is to carry its version, because version tags
  cannot be added after the first release. The protocol's versions are
  locked in `protocol/versions.lock` (section 4.2), and the saved state
  and trace files start with their version. The session log's JSONL
  lines carry none yet. Locked codecs for the saved state, with a
  `codecs.lock` check and migrations, are planned (#71, M2).
