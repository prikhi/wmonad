//! `wl_compositor` and `wl_subcompositor`: surfaces and their commits.
//! Smithay's one constructor makes both globals, so this adapter declares
//! two rows.

use smithay::backend::renderer::utils::on_commit_buffer_handler;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, DisplayHandle};
use smithay::wayland::compositor::{
    CompositorClientState, CompositorHandler, CompositorState, get_parent, is_sync_subsurface,
};

use super::{Origin, Phase, Row, Scope};
use crate::state::{ClientState, Comp};

/// `wl_compositor`'s row.
pub(crate) const COMPOSITOR: Row = Row::smithay_for_every_client(
    "wl_compositor",
    5,
    Scope::Session,
    Origin::Wayland,
    Phase::Stable,
);

/// `wl_subcompositor`'s row.
pub(crate) const SUBCOMPOSITOR: Row = Row::smithay_for_every_client(
    "wl_subcompositor",
    1,
    Scope::Session,
    Origin::Wayland,
    Phase::Stable,
);

/// Client state for a client inserted without `ClientState`, which never
/// happens: every insert in this crate passes one.
static NO_CLIENT_STATE: std::sync::LazyLock<CompositorClientState> =
    std::sync::LazyLock::new(CompositorClientState::default);

/// Advertise both globals on `display`.
pub(crate) fn global(display: &DisplayHandle) -> CompositorState {
    CompositorState::new::<Comp>(display)
}

impl CompositorHandler for Comp {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        match client.get_data::<ClientState>() {
            Some(data) => &data.compositor_state,
            None => &NO_CLIENT_STATE,
        }
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            self.toplevel_committed(&root);
        }
        self.popups.commit(surface);
        self.send_initial_configure(surface);
    }
}
