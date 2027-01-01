//! The Wayland protocols the compositor serves, one adapter each (ADR
//! 0043).
//!
//! An adapter is the one module that names its protocol's Smithay types.
//! It checks what a client sent, then calls the compositor's own code with
//! wmonad's types: a window id, an output name, a rectangle. It also holds
//! the protocol's constructor, which creates the global and returns the
//! state struct `state.rs` keeps, and it declares the protocol's [`Row`].
//! [`ROWS`] is the one list of them, which the globals test checks against
//! what a client sees.
//!
//! The window registry, the one map between Smithay's windows and wmonad's
//! window ids, lives here too, in [`windows`].

pub(crate) mod compositor;
pub(crate) mod data_device;
pub(crate) mod linux_dmabuf;
pub(crate) mod output;
pub(crate) mod presentation;
pub(crate) mod primary_selection;
pub(crate) mod seat;
pub(crate) mod shm;
pub(crate) mod viewporter;
pub(crate) mod windows;
pub(crate) mod xdg_output;
pub(crate) mod xdg_shell;

use crate::state::Comp;

/// The facts about one protocol the compositor serves, which its adapter
/// declares beside its code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The interface of the protocol's global, such as `wl_seat`.
    pub interface: &'static str,
    /// The newest version the compositor advertises, typed out as a
    /// pin: a Smithay bump that changes it fails a test. A backend
    /// that cannot give what a version needs, such as linux-dmabuf's
    /// default feedback, offers the newest version it can give, as
    /// its adapter decides. For linux-dmabuf that version is 3.
    pub version: u32,
    /// Whether the session has one global, or each output one.
    pub scope: Scope,
    /// Where the protocol is published.
    pub origin: Origin,
    /// The protocol's phase in wayland-protocols, or stable for the core.
    pub phase: Phase,
    /// Which clients may bind the global (`docs/architecture.md`, section
    /// 13).
    pub privilege: Privilege,
    /// Whose code serves the protocol.
    pub served_by: ServedBy,
    /// The backends that offer the global.
    pub backends: Backends,
}

impl Row {
    /// The row of a protocol that Smithay serves to every client on every
    /// backend, as every protocol the compositor serves today is.
    pub(crate) const fn smithay_for_every_client(
        interface: &'static str,
        version: u32,
        scope: Scope,
        origin: Origin,
        phase: Phase,
    ) -> Self {
        Self {
            interface,
            version,
            scope,
            origin,
            phase,
            privilege: Privilege::Every,
            served_by: ServedBy::Smithay,
            backends: Backends::Every,
        }
    }

    /// This row, offered only by `backends`.
    pub(crate) const fn offered_by(self, backends: Backends) -> Self {
        Self { backends, ..self }
    }
}

/// How many globals of a protocol exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// One for the session.
    Session,
    /// One for each output.
    EachOutput,
}

/// Where a protocol is published.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The core protocol, `wayland.xml`.
    Wayland,
    /// The wayland-protocols repository.
    WaylandProtocols,
}

/// A protocol's phase in wayland-protocols.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Stable, as the core protocol is.
    Stable,
    /// The older unstable phase, whose interface names start with `z`.
    Unstable,
}

/// Which clients may bind a global.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privilege {
    /// Every client, sandboxed or not.
    Every,
}

/// Whose code serves a protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServedBy {
    /// Smithay's implementation, behind the adapter.
    Smithay,
}

/// The backends that offer a global.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backends {
    /// Every backend: the headless one and the nested one.
    Every,
    /// The backends that draw, which have a renderer: the nested one, not
    /// the headless one.
    Rendering,
}

/// Every protocol the compositor serves, in the order of the adapters'
/// names.
pub const ROWS: [Row; 12] = [
    compositor::COMPOSITOR,
    compositor::SUBCOMPOSITOR,
    data_device::ROW,
    linux_dmabuf::ROW,
    output::ROW,
    presentation::ROW,
    primary_selection::ROW,
    seat::ROW,
    shm::ROW,
    viewporter::ROW,
    xdg_output::ROW,
    xdg_shell::ROW,
];

smithay::delegate_dispatch2!(Comp);
