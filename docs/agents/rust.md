# Rust

Read this before you edit anything under `crates/`. Crate names and paths here
are the design. Where the code differs, the code is the truth.

## Crates

Code that needs `unsafe` lives in its own small crates. Every other crate is
fully safe.

| Crate               | Holds                                                         | `unsafe`         |
| ------------------- | ------------------------------------------------------------- | ---------------- |
| `wmonad-comp`       | compositor policy: transactions, deadlines, fallback layout, Smithay workarounds | forbidden |
| `wmonad-compositor` | the binary: wires the crates together, nothing else           | forbidden        |
| `wmonad-backend`    | DRM/KMS, EGL and libseat setup, anything FFI                  | allowed, audited |
| `wmonad-spawn`      | spawning children with extra file descriptors                 | allowed, audited |
| `wmonad-proto`      | codecs generated from `protocol/`                             | forbidden        |
| `wmonad-text`       | text drawing: bitmap fonts pixel-exact, outline fonts         | forbidden        |
| `xtask`             | the schema code generator and repository checks               | forbidden        |

Prefer a crate the workspace already uses. A new dependency's pull
request reports its health (`commits-and-prs.md`).

## Rules

- Every crate root except the two unsafe crates starts with
  `#![forbid(unsafe_code)]`.
- Every `unsafe` block has a `// SAFETY:` comment saying why it is sound.
  Ask before you add one. Its issue gets the `R-unsafe` label.
- Only the unsafe crates depend on `libc` or call FFI. `wmonad-comp` never
  imports `wmonad-backend` or `wmonad-spawn`. Only the binary links them.
- No `unwrap`, `expect`, `todo!` or `unimplemented!` outside tests:
  return errors. Log instead of printing (`logging.md`).
- Keep clippy's pedantic group on for the workspace. Silence a lint only
  with `#[expect(lint, reason = "...")]`, never a bare `allow`.
- Never block the calloop event loop: no `std::thread::sleep`, no
  blocking file or socket IO, no waiting on the WM. Use calloop timers
  and sources.
- Spawn processes only through the supervisor (the part of the
  compositor that starts, watches and restarts child processes), never
  `std::process::Command::new` directly. Never depend at runtime on
  another compositor's executable.
- Document every public item.
- Each operation that can fail has its own error type.

## Toolchain

`rust-toolchain.toml` names one exact Rust release, the newest stable, and
the Nix flake supplies it. Commit `Cargo.lock` and build with `--locked`.
The toolchain moves only in the weekly bump pull request. A CI job opens it when
a newer stable exists, and it merges when CI passes. Never change the toolchain
or run `cargo update` inside a feature pull request.

## Smithay

Smithay is pinned to a git revision in `Cargo.toml`. A bump is its own issue.
Work around a Smithay bug in `wmonad-comp` first, with a test and a comment
linking the upstream issue. Fork only if no workaround can do it, and ask first.
The owner writes every upstream pull request and reply.
