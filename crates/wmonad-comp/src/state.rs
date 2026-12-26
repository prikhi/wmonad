//! The compositor's state, shared by every backend.

use std::sync::Arc;

use crate::log::{Hub, LiveFilter};
use std::time::Instant;

use smithay::desktop::{PopupManager, Space, Window};
use smithay::input::keyboard::{Keycode, XkbConfig};
use smithay::input::{Seat, SeatState};
use smithay::reexports::calloop::LoopSignal;
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::{Display, DisplayHandle};
use smithay::utils::{Clock, ClockSource as _, Monotonic};
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::presentation::PresentationState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::selection::primary_selection::PrimarySelectionState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::viewporter::ViewporterState;

use crate::chords::ReservedChords;
use crate::control::Settling;
use crate::outputs::VirtualOutput;
use crate::windows::Windows;
use crate::wm::link::WmLink;

/// Key repeat delay and rate sent to clients.
const REPEAT_DELAY_MS: i32 = 200;
const REPEAT_RATE: i32 = 25;

/// The compositor state that Wayland requests and input act on.
pub(crate) struct Comp {
    pub(crate) display_handle: DisplayHandle,
    pub(crate) loop_signal: LoopSignal,
    pub(crate) started: Instant,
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
    /// Every open window that has an id, by its id.
    pub(crate) windows: Windows,
    /// The WM's session and what keeps a WM running.
    pub(crate) wm: WmLink,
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
}

impl Comp {
    /// The state for a new session on `display`, with one seat that has a
    /// keyboard and a pointer, matching the reserved chords of `chords`.
    pub(crate) fn new(
        display: &Display<Self>,
        loop_signal: LoopSignal,
        chords: ReservedChords,
    ) -> Result<Self, smithay::input::keyboard::Error> {
        let dh = display.handle();
        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        seat.add_keyboard(XkbConfig::default(), REPEAT_DELAY_MS, REPEAT_RATE)?;
        seat.add_pointer();
        Ok(Self {
            compositor_state: CompositorState::new::<Self>(&dh),
            xdg_shell_state: XdgShellState::new::<Self>(&dh),
            shm_state: ShmState::new::<Self>(&dh, vec![]),
            data_device_state: DataDeviceState::new::<Self>(&dh),
            primary_selection_state: PrimarySelectionState::new::<Self>(&dh),
            _output_manager_state: OutputManagerState::new_with_xdg_output::<Self>(&dh),
            _viewporter_state: ViewporterState::new::<Self>(&dh),
            _presentation_state: PresentationState::new::<Self>(&dh, Monotonic::ID as u32),
            clock: Clock::new(),
            display_handle: dh,
            loop_signal,
            started: Instant::now(),
            space: Space::default(),
            popups: PopupManager::default(),
            seat_state,
            seat,
            chords,
            suppressed: Vec::new(),
            outputs: Vec::new(),
            log_filter: None,
            log_hub: None,
            windows: Windows::default(),
            wm: WmLink::default(),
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
    pub(crate) fn turn_ended(&mut self) {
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
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
