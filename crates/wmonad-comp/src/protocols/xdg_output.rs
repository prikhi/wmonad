//! `zxdg_output_manager_v1`: each output's place and name in the global
//! space, for clients such as bars. Smithay creates it with the output
//! manager, so its constructor is [`super::output::global`].

use super::{Origin, Phase, Row, Scope};

/// `zxdg_output_manager_v1`'s row.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "zxdg_output_manager_v1",
    3,
    Scope::Session,
    Origin::WaylandProtocols,
    Phase::Unstable,
);
