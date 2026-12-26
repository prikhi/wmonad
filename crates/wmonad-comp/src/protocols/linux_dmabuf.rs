//! `zwp_linux_dmabuf_v1`: buffers in GPU memory that a client shares with
//! the compositor. Only a backend that draws offers it, since a buffer is
//! imported into that backend's renderer: the backend gives its renderer's
//! formats and its import to [`Comp::offer_dmabuf`].

use smithay::backend::allocator::Format;
use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::wayland::dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier};
use tracing::{debug, warn};

use super::{Backends, Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `zwp_linux_dmabuf_v1`'s row: version 3, the one Smithay makes when it
/// gets formats and no default feedback.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "zwp_linux_dmabuf_v1",
    3,
    Scope::Session,
    Origin::WaylandProtocols,
    Phase::Stable,
)
.offered_by(Backends::Rendering);

/// Import a client's buffer into a backend's renderer: true when it took
/// it.
pub(crate) type Import = Box<dyn FnMut(&Dmabuf) -> bool>;

/// The global a backend that draws offers, with its import.
pub(crate) struct DmabufOffer {
    /// Kept alive for the global.
    _global: DmabufGlobal,
    import: Import,
}

/// The state every compositor keeps for the protocol, which makes no
/// global until a backend that draws offers one.
pub(crate) fn state() -> DmabufState {
    DmabufState::new()
}

impl Comp {
    /// Advertise the global with `formats`, and import each client buffer
    /// through `import`: a backend that draws gives its renderer's.
    pub(crate) fn offer_dmabuf(
        &mut self,
        formats: impl IntoIterator<Item = Format>,
        import: Import,
    ) {
        let global = self
            .dmabuf_state
            .create_global::<Self>(&self.display_handle, formats);
        self.dmabuf = Some(DmabufOffer {
            _global: global,
            import,
        });
    }
}

impl DmabufHandler for Comp {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let imported = self
            .dmabuf
            .as_mut()
            .is_some_and(|offer| (offer.import)(&dmabuf));
        if !imported {
            debug!("refused a client's dmabuf, which the renderer could not import");
            notifier.failed();
        } else if let Err(err) = notifier.successful::<Self>() {
            warn!(%err, "could not make the buffer of an imported dmabuf");
        }
    }
}
