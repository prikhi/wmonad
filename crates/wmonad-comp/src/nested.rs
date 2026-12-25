//! The nested backend: wmonad runs in a window on the host session.

use crate::log::{Hub, LiveFilter};
use std::ffi::OsStr;
use std::path::PathBuf;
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
        .run(None, &mut session, Session::turn_ended)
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

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    use super::*;
    use crate::chords::{ModError, Mods};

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
