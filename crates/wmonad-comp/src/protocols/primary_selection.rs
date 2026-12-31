//! `zwp_primary_selection_device_manager_v1`: the selection a middle click
//! pastes.

use smithay::reexports::wayland_server::DisplayHandle;
use smithay::wayland::selection::primary_selection::{
    PrimarySelectionHandler, PrimarySelectionState,
};

use super::{Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `zwp_primary_selection_device_manager_v1`'s row.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "zwp_primary_selection_device_manager_v1",
    1,
    Scope::Session,
    Origin::WaylandProtocols,
    Phase::Unstable,
);

/// Advertise the global on `display`.
pub(crate) fn global(display: &DisplayHandle) -> PrimarySelectionState {
    PrimarySelectionState::new::<Comp>(display)
}

impl PrimarySelectionHandler for Comp {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.primary_selection_state
    }
}
