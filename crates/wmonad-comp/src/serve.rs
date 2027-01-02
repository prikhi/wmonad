//! What every backend's session is and serves: the event loop, the display
//! and the compositor's state, then the Wayland socket clients connect to,
//! the control socket, the display's source of client requests and the
//! supervised WM. A backend adds only its outputs, its input and its frame
//! pacing.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{EventLoop, EventSource, Interest, LoopHandle, Mode, PostAction};
use smithay::reexports::wayland_server::Display;
use smithay::wayland::socket::ListeningSocketSource;
use tracing::{info, warn};

use crate::chords::ReservedChords;
use crate::control::{self, ControlSocket};
use crate::error::BackendError;
use crate::log::{Hub, LiveFilter};
use crate::state::{ClientState, Comp, Session};
use crate::wm::supervisor::WmCommand;

/// The process's parts that a compositor's session runs with, which the
/// binary builds once for whichever backend it starts.
#[derive(Debug)]
pub struct Wiring {
    /// The process's live log filter: the control socket's `log-level`
    /// request shows and changes it, and each WM that joins is sent it.
    pub log_filter: LiveFilter,
    /// The process's log hub, which the WM's records and its stdout and
    /// stderr join.
    pub log_hub: Arc<Hub>,
    /// The WM to start and keep supervised, if any.
    pub wm: Option<WmCommand>,
    /// The front door whose `build --json` rebuilds the config on a
    /// restart, before the WM that built starts, if any.
    pub build: Option<PathBuf>,
    /// The failed build's result, as JSON, when the build at the
    /// session's start failed and the last WM that built starts, if any.
    pub build_failed: Option<String>,
}

/// A new event loop and the session it runs: the display and the
/// compositor's state, with `chords` as its reserved chords. A failure of
/// the display becomes the backend's error through `wayland`.
pub(crate) fn start<E: From<BackendError>>(
    chords: ReservedChords,
    wayland: fn(std::io::Error) -> E,
    clock: Arc<dyn crate::clock::Clock>,
) -> Result<(EventLoop<'static, Session>, Session), E> {
    let event_loop = EventLoop::try_new().map_err(BackendError::EventLoop)?;
    let display = Display::new().map_err(|e| wayland(std::io::Error::other(e)))?;
    let comp = Comp::new(&display, event_loop.get_signal(), chords, clock)
        .map_err(BackendError::Keyboard)?;
    Ok((event_loop, Session { display, comp }))
}

/// A session for unit tests, with default chords and a fake clock,
/// and the event loop it runs on. Callers that need only the session
/// drop the loop.
#[cfg(test)]
pub(crate) fn test_session() -> (EventLoop<'static, Session>, Session) {
    let clock: Arc<dyn crate::clock::Clock> = Arc::new(crate::clock::fake::FakeClock::default());
    start(
        ReservedChords::default(),
        crate::error::HeadlessError::Wayland,
        clock,
    )
    .expect("start a session")
}

/// What a served session keeps while it runs.
pub(crate) struct Served {
    /// The name of the Wayland socket clients connect to.
    pub(crate) name: OsString,
    /// The control socket, which stops listening when dropped.
    pub(crate) control: ControlSocket,
}

/// Give `session` the process's logging, start and supervise its WM, and
/// serve it on `handle`: a new Wayland socket, its control socket and the
/// display's client requests. `nested` says whether the session runs in a
/// window on another one, which the WM is told. `signals` is the source
/// for SIGINT, SIGTERM and SIGHUP: each ends the session through the
/// teardown, as the quit chord does. Only SIGINT arms the forced exit,
/// and only a second SIGINT ends the process at once, with status 130,
/// before this loop sees it. SIGTERM and SIGHUP never arm or force it
/// (`docs/architecture.md`). A failure of the Wayland socket or the
/// display becomes the backend's error through `wayland`.
///
/// Call it after the backend's slow setup, such as a window and its
/// renderer: a client that sees a socket connects at once, and only the
/// running loop answers it. Between it and [`run`], a backend only adds
/// sources to the loop, such as its frame timers.
pub(crate) fn serve<E: From<BackendError>, S>(
    handle: &LoopHandle<'static, Session>,
    session: &mut Session,
    wiring: Wiring,
    signals: S,
    nested: bool,
    wayland: fn(std::io::Error) -> E,
) -> Result<Served, E>
where
    S: EventSource<Event = &'static str, Metadata = (), Ret = ()> + 'static,
{
    handle
        .insert_source(signals, move |signal, (), state| {
            info!(signal = %signal, "ending the session on a signal");
            state.comp.loop_signal.stop();
        })
        .map_err(|e| BackendError::SignalSource(e.error))?;
    session.comp.log_filter = Some(wiring.log_filter);
    session.comp.log_hub = Some(wiring.log_hub);
    let socket =
        ListeningSocketSource::new_auto().map_err(|e| wayland(std::io::Error::other(e)))?;
    let name = socket.socket_name().to_os_string();
    handle
        .insert_source(socket, |stream, (), state| {
            let data = Arc::new(ClientState::default());
            if let Err(err) = state.display.handle().insert_client(stream, data) {
                warn!(%err, "could not accept a client");
            }
        })
        .map_err(|e| BackendError::EventLoop(e.error))?;
    let control = control::listen_in_session(handle, &name).map_err(BackendError::Control)?;
    if let Some(command) = wiring.wm {
        session
            .comp
            .supervise_wm(handle, command, nested, wiring.build, wiring.build_failed);
    }
    let poll = session
        .display
        .backend()
        .poll_fd()
        .try_clone_to_owned()
        .map_err(wayland)?;
    handle
        .insert_source(
            Generic::new(poll, Interest::READ, Mode::Level),
            |_, _, state| {
                state.dispatch_clients()?;
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| BackendError::EventLoop(e.error))?;
    Ok(Served { name, control })
}

/// Run `session` on `event_loop` until the loop is stopped, by the quit
/// chord, a quit request, a session-ending signal or the backend.
pub(crate) fn run(
    event_loop: &mut EventLoop<'static, Session>,
    session: &mut Session,
) -> Result<(), BackendError> {
    event_loop
        .run(None, session, Session::turn_ended)
        .map_err(BackendError::EventLoop)
}
