//! `wl_shm`: buffers in memory a client shares with the compositor.

use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::shm::{ShmHandler, ShmState};

use super::{Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `wl_shm`'s row.
pub(crate) const ROW: Row =
    Row::smithay_for_every_client("wl_shm", 2, Scope::Session, Origin::Wayland, Phase::Stable);

/// Advertise the global on `display`, with the formats every compositor
/// supports.
pub(crate) fn global(display: &DisplayHandle) -> ShmState {
    ShmState::new::<Comp>(display, vec![])
}

impl BufferHandler for Comp {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for Comp {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}
