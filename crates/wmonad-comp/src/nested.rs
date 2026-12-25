//! The nested backend: wmonad runs in a window on the host session.

use crate::log::{Hub, LiveFilter};
use std::cell::{Cell, RefCell};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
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
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay::reexports::wayland_server::Display;
use smithay::reexports::winit::dpi::LogicalSize;
use smithay::reexports::winit::window::WindowAttributes;
use smithay::utils::Transform;
use smithay::wayland::socket::ListeningSocketSource;
use tracing::{info, warn};

use crate::control;
use crate::error::{BackendError, NestedError};
use crate::state::{ClientState, Comp, Session};
use crate::wm::supervisor::WmCommand;

/// The background drawn where no window is.
const BACKGROUND: [f32; 4] = [0.106, 0.114, 0.118, 1.0];

/// Open a window on the host session, listen on a new Wayland socket and
/// run until the window closes or the quit chord is pressed, with the WM
/// `wm` runs supervised, if one is given.
///
/// A restart rebuilds the config first with the front door `build`, if
/// one is given.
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
    build: Option<PathBuf>,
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
        session.comp.supervise_wm(&handle, command, true, build);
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

    let (backend, window_events) = winit::init_from_attributes::<GlesRenderer>(
        WindowAttributes::default()
            .with_surface_size(LogicalSize::new(1280.0, 800.0))
            .with_title("wmonad")
            .with_visible(true),
    )
    .map_err(NestedError::Window)?;
    let output = session
        .comp
        .add_output("winit", backend.window_size(), Transform::Flipped180);
    let mut damage = OutputDamageTracker::from_output(&output);
    // The fastest monitor's rate, read once: the window may sit on any of
    // them, and on a slower one the extra frames with nothing new are not
    // shown.
    let period = frame_period(fastest_refresh(desktop_refreshes(&backend)));
    let frames = Frames {
        backend: Rc::new(RefCell::new(backend)),
        handle: handle.clone(),
        period,
        due: Rc::new(Cell::new(false)),
    };
    handle
        .insert_source(window_events, move |event, (), state| match event {
            WinitEvent::Resized { size, .. } => state.comp.resize_output(&output, size),
            WinitEvent::Input(event) => state.comp.process_input(event),
            WinitEvent::Redraw => {
                redraw(
                    &mut frames.backend.borrow_mut(),
                    &output,
                    &mut damage,
                    &mut state.comp,
                );
                frames.next();
            }
            WinitEvent::CloseRequested => state.comp.loop_signal.stop(),
            WinitEvent::Focus(false) => state.comp.release_held_keys(InputTime::now()),
            WinitEvent::Focus(true) => {}
        })
        .map_err(|e| BackendError::EventLoop(e.error))?;

    info!(socket = ?name, "nested compositor listening; run clients with WAYLAND_DISPLAY set to it");
    event_loop
        .run(None, &mut session, Session::turn_ended)
        .map_err(BackendError::EventLoop)?;
    Ok(())
}

/// What paces the nested window's frames: the next one is drawn one
/// refresh period after the last, not at once, so the loop serves its
/// sockets between frames instead of waiting on frame after frame.
struct Frames {
    backend: Rc<RefCell<WinitGraphicsBackend<GlesRenderer>>>,
    handle: LoopHandle<'static, Session>,
    /// One refresh of the nested output.
    period: Duration,
    /// Whether a timer for the next frame is set already.
    due: Rc<Cell<bool>>,
}

impl Frames {
    /// Ask for the next frame one period from now, unless it is asked for
    /// already.
    fn next(&self) {
        if self.due.replace(true) {
            return;
        }
        let backend = Rc::clone(&self.backend);
        let due = Rc::clone(&self.due);
        let set = self
            .handle
            .insert_source(Timer::from_duration(self.period), move |_, (), _| {
                due.set(false);
                backend.borrow().window().request_redraw();
                TimeoutAction::Drop
            });
        if let Err(err) = set {
            warn!(error = %err.error, "could not time the next frame; drawing it at once");
            self.due.set(false);
            self.backend.borrow().window().request_redraw();
        }
    }
}

/// The refresh rate of each of the host's monitors that names one, in
/// millihertz.
fn desktop_refreshes(backend: &WinitGraphicsBackend<GlesRenderer>) -> Vec<u32> {
    backend
        .window()
        .available_monitors()
        .filter_map(|monitor| monitor.current_video_mode())
        .filter_map(|mode| mode.refresh_rate_millihertz())
        .map(NonZeroU32::get)
        .collect()
}

/// The fastest of `rates`, in millihertz, or 0 when there are none.
fn fastest_refresh(rates: Vec<u32>) -> i32 {
    rates
        .into_iter()
        .max()
        .map_or(0, |mhz| i32::try_from(mhz).unwrap_or(i32::MAX))
}

/// One refresh period of an output that refreshes `refresh_mhz` times in
/// 1000 seconds, or of 60 Hz when it names no rate.
fn frame_period(refresh_mhz: i32) -> Duration {
    const NANOS_MHZ: u64 = 1_000_000_000_000;
    match u64::try_from(refresh_mhz) {
        Ok(mhz) if mhz > 0 => Duration::from_nanos(NANOS_MHZ / mhz),
        _ => Duration::from_nanos(NANOS_MHZ / 60_000),
    }
}

/// Draw what changed on the nested output and tell clients a frame passed.
/// A frame with no damage is not shown, so it does not wait for the host's
/// vertical blank.
fn redraw(
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
    output: &Output,
    damage: &mut OutputDamageTracker,
    comp: &mut Comp,
) {
    // The back buffer's age lets the tracker draw only what changed since
    // that buffer was shown; 0, as when it is unknown, draws everything.
    let age = backend.buffer_age().unwrap_or(0);
    let drawn = match backend.bind() {
        Ok((renderer, mut framebuffer)) => {
            render_output::<_, WaylandSurfaceRenderElement<GlesRenderer>, _, _>(
                output,
                renderer,
                &mut framebuffer,
                1.0,
                age,
                [&comp.space],
                &[],
                damage,
                BACKGROUND,
            )
            .map(|result| result.damage.cloned())
            .map_err(|err| warn!(?err, "could not draw the nested output"))
        }
        Err(err) => {
            warn!(%err, "could not bind the nested window");
            Err(())
        }
    };
    if let Ok(Some(changed)) = drawn
        && let Err(err) = backend.submit(Some(&changed))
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
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{fastest_refresh, frame_period};

    #[test]
    fn a_frame_lasts_one_refresh_of_the_output() {
        assert_eq!(frame_period(60_000), Duration::from_nanos(16_666_666));
        assert_eq!(frame_period(120_000), Duration::from_nanos(8_333_333));
    }

    #[test]
    fn the_pace_is_the_fastest_monitors() {
        assert_eq!(fastest_refresh(vec![59_960, 120_000, 60_000]), 120_000);
        // Positive control: one monitor alone sets it.
        assert_eq!(fastest_refresh(vec![59_960]), 59_960);
        assert_eq!(fastest_refresh(Vec::new()), 0);
        assert_eq!(
            frame_period(fastest_refresh(Vec::new())),
            frame_period(60_000)
        );
    }

    #[test]
    fn an_output_with_no_rate_gets_60_hz_frames() {
        assert_eq!(frame_period(0), frame_period(60_000));
        assert_eq!(frame_period(-1), frame_period(60_000));
    }
}
