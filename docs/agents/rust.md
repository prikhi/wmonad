# Rust

Read this before you edit anything under `crates/`. Crate names and paths here
are the design. Where the code differs, the code is the truth.

## Crates

Code that needs `unsafe` lives in its own small crate, `wmonad-backend`.
Every other crate is fully safe.

| Crate               | Holds                                                         | `unsafe`         |
| ------------------- | ------------------------------------------------------------- | ---------------- |
| `wmonad-comp`       | compositor policy: transactions, deadlines, fallback layout, Smithay workarounds | forbidden |
| `wmonad-compositor` | the binary: wires the crates together, nothing else           | forbidden        |
| `wmonad-backend`    | DRM/KMS, EGL and libseat setup, anything FFI                  | allowed, audited |
| `wmonad-proto`      | codecs generated from `protocol/`                             | forbidden        |
| `wmonad-text`       | text drawing: bitmap fonts pixel-exact, outline fonts         | forbidden        |
| `wmonad-test-support` | the compositor tests' shared support, a dev-dependency only | forbidden        |
| `test-assert`       | the tests' assertions, which depend on no wmonad crate        | forbidden        |
| `xtask`             | the schema code generator and repository checks               | forbidden        |
| `check-engine`      | runs xtask's registry of checks: lists their files, reports, writes the hooks file; depends on no wmonad crate | forbidden |
| `check-engine-test-support` | the checks' shared test support, a dev-dependency only | forbidden |

Prefer a crate the workspace already uses, and the defaults in
`docs/adr/0029-default-libraries-with-json-for-tools.md`. A new dependency's pull
request reports its health (`commits-and-prs.md`).

## Third-party crates with `unsafe`

A shipped crate depends directly only on third-party crates that contain
no `unsafe`, or on a crate in this table. A listed crate brings its own
dependencies with it. Dev-dependencies do not ship, so they need no row.
To add a crate, add its row in the pull request that adds the dependency.
`xtask check unsafe-crates` checks it with cargo-geiger when a manifest, the
lock file or this list changes.

| Crate                           | Used for                                                                  |
| ------------------------------- | ------------------------------------------------------------------------- |
| `smithay`                       | the compositor toolkit and its stack, in `wmonad-comp` only (`deny.toml`) |
| `rustix`                        | safe system calls: sockets, peer credentials, processes, file locks        |
| `serde_json`                    | the control socket's JSON                                                 |
| `tracing`, `tracing-subscriber`, `tracing-log` | logging                                                   |
| `jiff`                          | the log sinks' wall time: local on stderr, UTC in the session file        |
| `serde`                         | reading the session file back for `wmonad log` (ADR 0029)                 |

## Rules

- Every `unsafe` block has a `// SAFETY:` comment saying why it is sound.
  Ask before you add one. Its issue gets the `R-unsafe` label.
- Only `wmonad-backend` depends on `libc` or calls FFI.
- Log instead of printing. Only a console module prints (`logging.md`,
  "Printing").
- Never block the calloop event loop: no `std::thread::sleep`, no
  blocking file or socket IO, no waiting on the WM. Use calloop timers
  and sources.
- In the compositor, only the supervisor starts a process: the `wm`
  module, which starts, watches and restarts the WM (`Wm::spawn`) and runs
  the rebuild on mod+q (`wm/rebuild.rs`). No other compositor code calls
  `std::process::Command::new`.
- A test that starts a child that keeps running holds it in
  `wmonad-test-support`'s `Running`, which kills and reaps it. A test
  that waits for its child, with `output` or `status`, uses `Command`
  directly. Tools such as `xtask` use `Command` too.
- Never depend at runtime on another compositor's executable.
- Document every public item.
- Each operation that can fail has its own error type.
- A repository check is an entry of xtask's registry
  (`crates/xtask/src/checks/mod.rs`, ADR 0037), never a task of its own.
  It runs as `xtask check NAME`, and `xtask check --write-hooks` writes
  its hook into `nix/checks.json`.
- An outside tool joins the registry when its files would otherwise be
  named twice, in a hook's pattern and in a recipe's arguments. A tool
  that picks its files from its own config stays out, and so does one
  that runs over the whole project with no hook.
- Reuse before you write. Search for a function of the same shape before
  you add one. A shape that appears a second time moves to one shared
  module, and both callers use it (`commits-and-prs.md`).

## Toolchain

`rust-toolchain.toml` names one exact Rust release, and the Nix flake
supplies it. Commit `Cargo.lock` and build with `--locked`. The toolchain
moves to the newest stable release, and the lock file moves, only in a
pull request of its own. Never change the toolchain or run `cargo update`
inside a feature pull request.

The `Latest` workflow runs every Monday and by hand. It builds and tests the
crates after `cargo update`, and runs `cargo deny check advisories`. These
lanes only report: a red lane blocks nothing, and opens or comments on one
`A-ci` issue named `Latest Lane Red: <lane>`. Fix the cause in its own pull
request.

## Smithay

Smithay is pinned to a git revision in `Cargo.toml`. A bump is its own issue.
Work around a Smithay bug in `wmonad-comp` first, with a test and a comment
linking the upstream issue. Fork only if no workaround can do it, and ask first.
The owner writes every upstream pull request and reply.
