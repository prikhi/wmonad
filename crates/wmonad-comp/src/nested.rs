//! The nested backend: wmonad runs in a window on the host session.

use crate::log::{Hub, LiveFilter};
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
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
use tracing::{info, trace, warn};

use crate::chords::{ReservedChords, parse_mod};
use crate::control;
use crate::error::{BackendError, NestedError, NestedModError};
use crate::state::{ClientState, Comp, Session};
use crate::wm::supervisor::WmCommand;

/// The variable that names the nested window's mod, such as `alt` or
/// `super+alt`.
pub const MOD_VARIABLE: &str = "WMONAD_NESTED_MOD";

/// The nested window's reserved chords, with the mod that `value`, the
/// value of [`MOD_VARIABLE`], names. Unset or empty, the mod is Super+Alt
/// ([`ReservedChords::nested`]).
///
/// # Errors
///
/// Fails when the value names no mod, or is not UTF-8 text.
pub fn chords_from(value: Option<&OsStr>) -> Result<ReservedChords, NestedModError> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(ReservedChords::nested());
    };
    let text = value.to_str().ok_or(NestedModError::NotText)?;
    parse_mod(text)
        .map(ReservedChords::with_mod)
        .map_err(|reason| NestedModError::Invalid {
            value: text.to_owned(),
            reason,
        })
}

/// The background drawn where no window is.
const BACKGROUND: [f32; 4] = [0.106, 0.114, 0.118, 1.0];

/// Open a window on the host session, listen on a new Wayland socket and
/// run until the window closes or the quit chord is pressed, with the WM
/// `wm` runs supervised, if one is given.
///
/// `chords` are its reserved chords ([`chords_from`]).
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
    chords: ReservedChords,
) -> Result<(), NestedError> {
    let mut event_loop: EventLoop<'static, Session> =
        EventLoop::try_new().map_err(BackendError::EventLoop)?;
    let display = Display::new().map_err(|e| NestedError::Wayland(std::io::Error::other(e)))?;
    let comp =
        Comp::new(&display, event_loop.get_signal(), chords).map_err(BackendError::Keyboard)?;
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
    let mut drawing = Drawing {
        damage: OutputDamageTracker::from_output(&output),
        bound: false,
    };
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
                    &mut drawing,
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

/// What drawing the nested output keeps from one frame to the next.
struct Drawing {
    /// What changed on the output since each buffer was shown.
    damage: OutputDamageTracker,
    /// Whether a frame was bound since the window's surface was made. Until
    /// then no bind has made the surface current, and EGL refuses its
    /// buffer age with `BAD_SURFACE`. A frame that could not be shown may
    /// have made the surface again (smithay's swap does when it was lost),
    /// so it counts as no bind.
    bound: bool,
}

/// Draw what changed on the nested output and tell clients a frame passed.
/// A frame with no damage is not shown, so it does not wait for the host's
/// vertical blank. Each frame logs, at trace, how long drawing and showing
/// it took, and whether it was shown.
fn redraw(
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
    output: &Output,
    drawing: &mut Drawing,
    comp: &mut Comp,
) {
    let began = comp.started.elapsed();
    // The back buffer's age lets the tracker draw only what changed since
    // that buffer was shown; 0, as when it is unknown, draws everything.
    let age = if drawing.bound {
        backend.buffer_age().unwrap_or(0)
    } else {
        0
    };
    let drawn = match backend.bind() {
        Ok((renderer, mut framebuffer)) => {
            drawing.bound = true;
            render_output::<_, WaylandSurfaceRenderElement<GlesRenderer>, _, _>(
                output,
                renderer,
                &mut framebuffer,
                1.0,
                age,
                [&comp.space],
                &[],
                &mut drawing.damage,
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
    let shown = match drawn {
        Ok(Some(changed)) => backend
            .submit(Some(&changed))
            .map_err(|err| {
                drawing.bound = false;
                warn!(%err, "could not show the frame");
            })
            .is_ok(),
        _ => false,
    };
    let elapsed = comp.started.elapsed();
    trace!(
        took_us = u64::try_from(elapsed.saturating_sub(began).as_micros()).unwrap_or(u64::MAX),
        shown, "drew the nested output"
    );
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
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::time::Duration;

    use super::{chords_from, fastest_refresh, frame_period};
    use crate::chords::{ModError, Mods, ReservedChords};
    use crate::error::NestedModError;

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

    #[test]
    fn an_unset_or_empty_mod_is_super_alt() {
        assert_eq!(chords_from(None), Ok(ReservedChords::nested()));
        assert_eq!(
            chords_from(Some(OsStr::new(""))),
            Ok(ReservedChords::nested())
        );
    }

    #[test]
    fn a_named_mod_replaces_super_alt() {
        assert_eq!(
            chords_from(Some(OsStr::new("alt"))),
            Ok(ReservedChords::with_mod(Mods {
                alt: true,
                ..Mods::default()
            }))
        );
    }

    #[test]
    fn a_mod_that_names_no_modifier_is_refused_with_its_value() {
        assert_eq!(
            chords_from(Some(OsStr::new("hyper"))),
            Err(NestedModError::Invalid {
                value: "hyper".to_owned(),
                reason: ModError::Unknown("hyper".to_owned()),
            })
        );
    }

    #[test]
    fn a_mod_that_is_not_text_is_refused() {
        assert_eq!(
            chords_from(Some(OsStr::from_bytes(b"\xff"))),
            Err(NestedModError::NotText)
        );
    }

    #[test]
    fn each_refusal_says_what_the_variable_takes() {
        let shift = chords_from(Some(OsStr::new("alt+shift"))).map(|_| ());
        assert_eq!(
            shift.map_err(|err| err.to_string()),
            Err("WMONAD_NESTED_MOD is 'alt+shift': shift cannot be in mod, since the quit chord is mod+shift+q: use super, alt or ctrl, joined by +".to_owned())
        );
        let not_text = chords_from(Some(OsStr::from_bytes(b"\xff"))).map(|_| ());
        assert_eq!(
            not_text.map_err(|err| err.to_string()),
            Err("WMONAD_NESTED_MOD is not UTF-8 text: use super, alt or ctrl, joined by +, such as super+alt".to_owned())
        );
    }
}
