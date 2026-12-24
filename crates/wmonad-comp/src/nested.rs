//! The nested backend: wmonad runs in a window on the host session.

use crate::log::{Hub, LiveFilter};
use std::sync::Arc;
use std::time::Duration;

use smithay::backend::input::InputTime;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent, WinitGraphicsBackend};
use smithay::desktop::space::render_output;
use smithay::output::Output;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{EventLoop, Interest, Mode, PostAction};
use smithay::reexports::wayland_server::Display;
use smithay::utils::{Rectangle, Transform};
use smithay::wayland::socket::ListeningSocketSource;
use tracing::{info, warn};

use crate::control;
use crate::error::{BackendError, NestedError};
use crate::state::{ClientState, Comp, Session};
use crate::wm::WmOutput;
use crate::wm::link::supervise_wm;
use crate::wm::supervisor::WmCommand;

/// The background drawn where no window is.
const BACKGROUND: [f32; 4] = [0.106, 0.114, 0.118, 1.0];

/// Open a window on the host session, listen on a new Wayland socket and
/// run until the window closes or the quit chord is pressed, with the WM
/// `wm` runs supervised, if one is given.
///
/// `log_filter` and `log_hub` are the process's logging, which the control
/// socket and the WM use.
///
/// # Errors
///
/// Fails when the window, the display, the socket or the keyboard cannot
/// be set up, or when the event loop fails.
pub fn run(
    log_filter: LiveFilter,
    log_hub: Arc<Hub>,
    wm: Option<WmCommand>,
) -> Result<(), NestedError> {
    let mut event_loop: EventLoop<'static, Session> =
        EventLoop::try_new().map_err(BackendError::EventLoop)?;
    let display = Display::new().map_err(|e| NestedError::Wayland(std::io::Error::other(e)))?;
    let comp = Comp::new(&display, event_loop.get_signal()).map_err(BackendError::Keyboard)?;
    let mut session = Session { display, comp };
    session.comp.log_filter = Some(log_filter);
    session.comp.log_hub = Some(log_hub);

    let socket = ListeningSocketSource::new_auto()
        .map_err(|e| NestedError::Wayland(std::io::Error::other(e)))?;
    let name = socket.socket_name().to_os_string();
    let handle = event_loop.handle();
    handle
        .insert_source(socket, |stream, (), state| {
            let data = Arc::new(ClientState::default());
            if let Err(err) = state.display.handle().insert_client(stream, data) {
                warn!(%err, "could not accept a client");
            }
        })
        .map_err(|e| BackendError::EventLoop(e.error))?;
    let _control = control::listen_in_session(&handle, &name).map_err(BackendError::Control)?;
    if let Some(command) = wm {
        let tap: std::rc::Rc<dyn crate::wm::tap::Tap> =
            std::rc::Rc::<crate::wm::tap::TapSlot>::clone(&session.comp.wm.tap);
        let output = WmOutput::of(
            session.comp.log_hub.as_ref(),
            session.comp.log_filter.as_ref(),
        );
        supervise_wm(&handle, command, true, tap, output);
    }
    let poll = session
        .display
        .backend()
        .poll_fd()
        .try_clone_to_owned()
        .map_err(NestedError::Wayland)?;
    handle
        .insert_source(
            Generic::new(poll, Interest::READ, Mode::Level),
            |_, _, state| {
                state.dispatch_clients()?;
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| BackendError::EventLoop(e.error))?;

    let (mut backend, window_events) =
        winit::init::<GlesRenderer>().map_err(NestedError::Window)?;
    let output = session
        .comp
        .add_output("winit", backend.window_size(), Transform::Flipped180);
    let mut damage = OutputDamageTracker::from_output(&output);
    handle
        .insert_source(window_events, move |event, (), state| match event {
            WinitEvent::Resized { size, .. } => state.comp.resize_output(&output, size),
            WinitEvent::Input(event) => state.comp.process_input(event),
            WinitEvent::Redraw => redraw(&mut backend, &output, &mut damage, &mut state.comp),
            WinitEvent::CloseRequested => state.comp.loop_signal.stop(),
            WinitEvent::Focus(false) => state.comp.release_held_keys(InputTime::now()),
            WinitEvent::Focus(true) => {}
        })
        .map_err(|e| BackendError::EventLoop(e.error))?;

    info!(socket = ?name, "nested compositor listening; run clients with WAYLAND_DISPLAY set to it");
    event_loop
        .run(None, &mut session, |session| {
            if let Err(err) = session.display.flush_clients() {
                warn!(%err, "could not flush clients");
            }
        })
        .map_err(BackendError::EventLoop)?;
    Ok(())
}

/// Draw the windows on the nested output and tell clients a frame passed.
fn redraw(
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
    output: &Output,
    damage: &mut OutputDamageTracker,
    comp: &mut Comp,
) {
    let size = backend.window_size();
    let drawn = match backend.bind() {
        Ok((renderer, mut framebuffer)) => {
            render_output::<_, WaylandSurfaceRenderElement<GlesRenderer>, _, _>(
                output,
                renderer,
                &mut framebuffer,
                1.0,
                0,
                [&comp.space],
                &[],
                damage,
                BACKGROUND,
            )
            .map(|_| ())
            .map_err(|err| warn!(?err, "could not draw the nested output"))
        }
        Err(err) => {
            warn!(%err, "could not bind the nested window");
            Err(())
        }
    };
    if drawn.is_ok()
        && let Err(err) = backend.submit(Some(&[Rectangle::from_size(size)]))
    {
        warn!(%err, "could not show the frame");
    }
    let elapsed = comp.started.elapsed();
    for window in comp.space.elements() {
        window.send_frame(output, elapsed, Some(Duration::ZERO), |_, _| {
            Some(output.clone())
        });
    }
    comp.space.refresh();
    comp.popups.cleanup();
    backend.window().request_redraw();
}
