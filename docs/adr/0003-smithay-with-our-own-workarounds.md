# 3. Smithay, with our own workarounds for its bugs

## Status

Accepted

## Context

The compositor needs a Wayland server, the protocol implementations that
apps expect, DRM/KMS output, input and XWayland. wmonad's compositor is
written in Rust (ADR 0002, ADR 0022).

Not contentious: settled in issue #147 ("why would we fork anything?") and
listed in issue #12. Nothing contests it.

## Decision

The compositor is built on Smithay, a Rust library for writing Wayland
compositors. Smithay is pinned to a git revision, and a bump is its own
issue. A Smithay bug or gap gets a tested workaround in wmonad's own
code, linked to the upstream issue, so nothing waits on an upstream fix
(`docs/agents/rust.md`, "Smithay").

## Evidence

- Smithay is current and widely used. Version 0.7.1 was released on
  2026-12-16, after 0.7.0 on 2025-06-24, under the MIT license, with
  about 243,000 downloads in the last 90 days.
  <https://crates.io/api/v1/crates/smithay>, read 2026-12-20.
- The 18 months between those two releases is the reason to pin a git
  revision rather than wait for releases.
- Smithay already has the explicit sync protocol module,
  `linux-drm-syncobj-v1`, so it can be wired up rather than written. The
  reading for #147 found it on Smithay's master branch, read 2026-12-20.
  <https://github.com/prikhi/wmonad/issues/147#issuecomment-7884775794>

## Alternatives

**wlroots, the C library under sway and many other compositors.** It is
the most used compositor library. It loses because every call would cross
an FFI boundary, so `unsafe` Rust would spread far past the one crate
that may hold it (ADR 0022).

**Write the Wayland server from scratch.** It would have no outside bugs.
It loses because the protocol work alone is larger than the window
manager, and Smithay already holds it.

**Wait for upstream fixes.** It keeps wmonad's code smaller. It loses
because a release can take a year and a half, and a daily driver cannot
wait that long.

## Consequences

- wmonad keeps a `compat::smithay` layer of workarounds, each with a test
  and a link to the upstream issue.
- A Smithay bump is a planned piece of work, never a side effect.
- The owner writes any upstream pull request or reply.

## Amendments

- 2026-12-22: cited ADR 0022, which superseded ADR 0011, for the
  crates that may hold `unsafe` (#340).
