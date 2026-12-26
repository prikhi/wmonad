//! `wp_viewporter`: a client shows its buffer cropped and scaled to a size
//! it picks.

use smithay::reexports::wayland_server::DisplayHandle;
use smithay::wayland::viewporter::ViewporterState;

use super::{Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `wp_viewporter`'s row.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "wp_viewporter",
    1,
    Scope::Session,
    Origin::WaylandProtocols,
    Phase::Stable,
);

/// Advertise the global on `display`. The state is only kept alive.
pub(crate) fn global(display: &DisplayHandle) -> ViewporterState {
    ViewporterState::new::<Comp>(display)
}
