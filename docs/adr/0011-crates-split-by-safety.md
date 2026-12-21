# 11. Crates split by safety

## Status

Superseded by 0022

## Context

A compositor has to call C libraries for DRM, EGL and the seat, and it
spawns children with extra file descriptors. Both need `unsafe` Rust.
Everything else, from compositor policy to text drawing, does not. An
`unsafe` mistake can corrupt memory anywhere in the process.

Not contentious: `docs/agents/rust.md` and issue #12 settle it. ADR 0019 removes
the WM's need for `wmonad-spawn`, and the split by safety still holds.

## Decision

`unsafe` code lives only in two small crates: `wmonad-backend` (DRM/KMS,
EGL, libseat and any other FFI) and `wmonad-spawn` (spawning children
with extra file descriptors). Every other crate root starts with
`#![forbid(unsafe_code)]`. The policy crate `wmonad-comp` never depends on
the two unsafe crates. Only the `wmonad-compositor` binary links them
(`docs/agents/rust.md`).

## Evidence

- `forbid` is the lint level that a module cannot relax: "unlike the
  'deny' level, the 'forbid' level can not be overridden".
  <https://doc.rust-lang.org/rustc/lints/levels.html>, read 2026-12-20.
  So a crate root with `#![forbid(unsafe_code)]` holds no `unsafe` at
  all, and no inner attribute can open a hole.
- Spawning with extra file descriptors needs `pre_exec`, which the
  standard library marks `unsafe fn pre_exec`.
  <https://doc.rust-lang.org/std/os/unix/process/trait.CommandExt.html>,
  read 2026-12-20.
- The workspace added for #11 has this shape, and its build in `nix flake
  check` confirms that the two crates link only into the binary.

## Alternatives

**One crate with `deny(unsafe_code)` and audited `allow` modules.** It
has fewer crates and no cross-crate API. It loses because `deny` can be
overridden by any module with an `allow`, so the boundary rests on review
alone. With separate crates the compiler enforces it.

**A third-party crate that hides `pre_exec` behind a safe API.** It would
leave one unsafe crate instead of two. It stays open: if such a crate is
found and fits, `wmonad-spawn` can shrink to a wrapper, and this ADR is
superseded.

## Consequences

- A review of `unsafe` reads two small crates, not the whole tree.
- Each `unsafe` block carries a `// SAFETY:` comment, and adding one is
  an "ask first" change.
- The unsafe crates expose safe APIs, which adds a layer of types between
  them and the binary.
