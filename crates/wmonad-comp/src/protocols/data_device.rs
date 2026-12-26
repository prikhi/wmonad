//! `wl_data_device_manager`: the clipboard, and drag and drop.

use smithay::input::dnd::DndGrabHandler;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::wayland::selection::SelectionHandler;
use smithay::wayland::selection::data_device::{
    DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler,
};

use super::{Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `wl_data_device_manager`'s row.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "wl_data_device_manager",
    3,
    Scope::Session,
    Origin::Wayland,
    Phase::Stable,
);

/// Advertise the global on `display`.
pub(crate) fn global(display: &DisplayHandle) -> DataDeviceState {
    DataDeviceState::new::<Comp>(display)
}

impl SelectionHandler for Comp {
    type SelectionUserData = ();
}

impl DataDeviceHandler for Comp {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.data_device_state
    }
}

impl DndGrabHandler for Comp {}
impl WaylandDndGrabHandler for Comp {}
