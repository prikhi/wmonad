//! The compositor's state, shared by every backend.

use std::sync::Arc;

use crate::log::{Hub, LiveFilter};
use smithay::desktop::{PopupManager, Space, Window};
use smithay::input::keyboard::Keycode;
use smithay::input::{Seat, SeatState};
use smithay::reexports::calloop::LoopSignal;
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::{Display, DisplayHandle};
use smithay::utils::{Clock, Monotonic};
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::dmabuf::DmabufState;
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::presentation::PresentationState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::selection::primary_selection::PrimarySelectionState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::viewporter::ViewporterState;
use tracing::{debug, warn};

use crate::chords::ReservedChords;
use crate::control::Settling;
use crate::diag::DiagnosticRing;
use crate::focus::Focusing;
use crate::protocols::linux_dmabuf::DmabufOffer;
use crate::protocols::output::VirtualOutput;
use crate::protocols::windows::Windows;
use crate::protocols::{
    compositor, data_device, linux_dmabuf, output, presentation, primary_selection, seat, shm,
    viewporter, xdg_shell,
};
use crate::wm::link::WmLink;

/// The compositor state that Wayland requests and input act on.
pub(crate) struct Comp {
    pub(crate) display_handle: DisplayHandle,
    pub(crate) loop_signal: LoopSignal,
    /// The swappable clock, for the frame start and its readers. Smithay's
    /// presentation clock is `clock`, on its own base, and moves with #56.
    pub(crate) time_clock: Arc<dyn crate::clock::Clock>,
    pub(crate) space: Space<Window>,
    pub(crate) popups: PopupManager,
    pub(crate) compositor_state: CompositorState,
    pub(crate) xdg_shell_state: XdgShellState,
    pub(crate) shm_state: ShmState,
    pub(crate) seat_state: SeatState<Self>,
    pub(crate) data_device_state: DataDeviceState,
    pub(crate) primary_selection_state: PrimarySelectionState,
    pub(crate) seat: Seat<Self>,
    pub(crate) chords: ReservedChords,
    /// Keys whose press a reserved chord took, so their release is not
    /// sent to a client that never saw the press.
    pub(crate) suppressed: Vec<Keycode>,
    pub(crate) outputs: Vec<VirtualOutput>,
    /// The process's live log filter, which the control socket's
    /// `log-level` request changes. None in a compositor whose logging the
    /// binary did not start, as in tests.
    pub(crate) log_filter: Option<LiveFilter>,
    /// The process's log hub, which the WM's records join. None in a
    /// compositor whose logging the binary did not start, as in tests.
    pub(crate) log_hub: Option<Arc<Hub>>,
    /// The diagnostics the WM sent and the compositor raised, kept beside
    /// the log ring and across WM restarts.
    pub(crate) diagnostics: DiagnosticRing,
    /// Every open window that has an id, by its id.
    pub(crate) windows: Windows,
    /// What the WM said of the keyboard focus, and where the pointer is.
    pub(crate) focusing: Focusing,
    /// The WM's session and what keeps a WM running.
    pub(crate) wm: WmLink,
    /// Where `dump-trace` writes, and whether a dump is writing.
    pub(crate) trace: crate::control::trace::Traces,
    /// The control clients waiting for the compositor to settle.
    pub(crate) settling: Settling,
    /// Kept alive for the `wl_output` and `xdg_output` globals.
    _output_manager_state: OutputManagerState,
    /// Kept alive for the `wp_viewporter` global, which lets a client show
    /// its buffer cropped and scaled to a size it picks.
    _viewporter_state: ViewporterState,
    /// Kept alive for the `wp_presentation` global, which tells a client
    /// when its frame was shown, on `clock`.
    _presentation_state: PresentationState,
    /// The monotonic clock that presentation times are read from.
    pub(crate) clock: Clock<Monotonic>,
    /// The `zwp_linux_dmabuf_v1` state, with no global until a backend
    /// that draws offers one.
    pub(crate) dmabuf_state: DmabufState,
    /// The global a backend that draws offers, with its import.
    pub(crate) dmabuf: Option<DmabufOffer>,
}

impl Comp {
    /// The state for a new session on `display`, with every protocol's
    /// global and one seat that has a keyboard and a pointer, matching the
    /// reserved chords of `chords`.
    pub(crate) fn new(
        display: &Display<Self>,
        loop_signal: LoopSignal,
        chords: ReservedChords,
        clock: Arc<dyn crate::clock::Clock>,
    ) -> Result<Self, smithay::input::keyboard::Error> {
        let dh = display.handle();
        let (seat_state, seat) = seat::global(&dh)?;
        Ok(Self {
            compositor_state: compositor::global(&dh),
            xdg_shell_state: xdg_shell::global(&dh),
            shm_state: shm::global(&dh),
            data_device_state: data_device::global(&dh),
            primary_selection_state: primary_selection::global(&dh),
            _output_manager_state: output::global(&dh),
            _viewporter_state: viewporter::global(&dh),
            _presentation_state: presentation::global(&dh),
            clock: Clock::new(),
            dmabuf_state: linux_dmabuf::state(),
            dmabuf: None,
            display_handle: dh,
            loop_signal,
            space: Space::default(),
            popups: PopupManager::default(),
            seat_state,
            seat,
            chords,
            suppressed: Vec::new(),
            outputs: Vec::new(),
            log_filter: None,
            log_hub: None,
            time_clock: Arc::clone(&clock),
            diagnostics: DiagnosticRing::new(Arc::clone(&clock)),
            windows: Windows::default(),
            focusing: Focusing::default(),
            wm: WmLink::new(clock),
            trace: crate::control::trace::Traces::default(),
            settling: Settling::default(),
        })
    }
}

/// What the event loop owns: the display, kept beside the state so that
/// dispatching clients needs no `unsafe`.
pub(crate) struct Session {
    pub(crate) display: Display<Comp>,
    pub(crate) comp: Comp,
}

impl Session {
    /// End a turn of the event loop: answer the control clients that wait
    /// for the compositor to settle, then send the Wayland clients what is
    /// queued for them.
    ///
    /// It also looks at the cycle deadlines, as `check_deadlines` says: a
    /// clock that moved without a timer fires them on this turn.
    pub(crate) fn turn_ended(&mut self) {
        if let Some(wm) = self.comp.wm.joined_session() {
            wm.check_deadlines(self);
        }
        crate::control::wake_settled(self);
        if let Err(err) = self.display.flush_clients() {
            tracing::warn!(%err, "could not flush clients");
        }
    }

    /// Run every pending client request, then send what is queued.
    pub(crate) fn dispatch_clients(&mut self) -> std::io::Result<()> {
        self.display.dispatch_clients(&mut self.comp)?;
        self.comp.space.refresh();
        self.comp.popups.cleanup();
        self.display.flush_clients()
    }
}

/// Data the compositor keeps for each connected client.
#[derive(Default)]
pub(crate) struct ClientState {
    pub(crate) compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, client_id: ClientId, reason: DisconnectReason) {
        match reason {
            DisconnectReason::ProtocolError(err) => warn!(
                client = ?client_id,
                interface = %err.object_interface,
                object = err.object_id,
                code = err.code,
                error = %err.message,
                "a client broke the protocol and was disconnected"
            ),
            DisconnectReason::ConnectionClosed => {
                debug!(client = ?client_id, "a client disconnected");
            }
        }
    }
}
