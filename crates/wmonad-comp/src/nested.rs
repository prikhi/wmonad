//! The nested backend: wmonad runs in a window on the host session.
//! Its output refreshes at the fastest rate the host display server
//! offers, read once at start and fixed, not a config value.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fmt::{Debug, Display};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use smithay::backend::egl::EGLDevice;
use smithay::backend::input::InputTime;
use smithay::backend::renderer::ImportDma as _;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent, WinitGraphicsBackend};
use smithay::desktop::space::render_output;
use smithay::output::Output;
use smithay::reexports::calloop::{Error as LoopError, EventSource, LoopHandle};
use smithay::reexports::winit::dpi::LogicalSize;
use smithay::reexports::winit::window::WindowAttributes;
use smithay::utils::Transform;
use tracing::{info, trace, warn};

use crate::chords::{ReservedChords, parse_mod};
use crate::error::{BackendError, NestedError, NestedModError};
use crate::log::{FailureWake, StreakEnded, StreakLog};
use crate::outputs::REFRESH_MHZ;
use crate::protocols::linux_dmabuf::FallbackReason;
use crate::protocols::output::output_period;
use crate::protocols::presentation::Frame;
use crate::serve::{self, Wiring, serve};
use crate::state::{Comp, Session};
use crate::wm::clock_timer::ClockTimer;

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

/// Open a window on the host session, then serve the session that
/// `wiring` names on a new Wayland socket and its control socket.
///
/// Both sockets appear only once the window and its renderer are up,
/// just before the event loop that answers them runs. So a client that
/// sees either one is answered at once, however long the window took to
/// open.
///
/// Run until the window closes, the quit chord is pressed or a
/// session-ending signal from `signals` arrives.
///
/// `chords` are its reserved chords ([`chords_from`]). `clock` times the
/// recorder and the WMs, as the log hub in `wiring` does: the process's
/// one clock.
///
/// # Errors
///
/// Fails when the window, the display, the socket or the keyboard cannot
/// be set up, or when the event loop fails.
pub fn run(
    wiring: Wiring,
    chords: ReservedChords,
    signals: impl EventSource<Event = &'static str, Metadata = (), Ret = ()> + 'static,
    clock: std::sync::Arc<dyn crate::clock::Clock>,
) -> Result<(), NestedError> {
    let wake_clock = std::sync::Arc::clone(&clock);
    let (mut event_loop, mut session) = serve::start(chords, NestedError::Wayland, clock)?;
    let handle = event_loop.handle();

    info!("opening the nested window");
    let (mut backend, window_events) = winit::init_from_attributes::<GlesRenderer>(
        WindowAttributes::default()
            .with_surface_size(LogicalSize::new(1280.0, 800.0))
            .with_title("wmonad")
            .with_visible(true),
    )
    .map_err(NestedError::Window)?;
    // The fastest monitor's rate, read once: the window may sit on any of
    // them, and on a slower one the extra frames with nothing new are not
    // shown. Fixed, not a config value: nested runs for dogfooding and
    // demos, and exact per-output pacing belongs to the hardware session
    // (#60).
    let output = session.comp.add_output(
        "winit",
        backend.window_size(),
        Transform::Flipped180,
        fastest_refresh(desktop_refreshes(&backend)),
    );
    let failures = Rc::new(FailureWake::new(
        &handle,
        std::sync::Arc::clone(&wake_clock),
        DRAW_FAILURES,
    ));
    let mut drawing = Drawing {
        damage: OutputDamageTracker::from_output(&output),
        bound: false,
        failures: Rc::clone(&failures),
    };
    info!("the nested window is open; reading its renderer's dmabuf formats");
    let formats = backend.renderer().dmabuf_formats();
    let render_node = render_node_lookup(backend.renderer());
    let backend = Rc::new(RefCell::new(backend));
    let importing = Rc::clone(&backend);
    session.comp.offer_dmabuf(
        formats,
        render_node,
        // A buffer that comes while the backend is drawing is refused, not
        // a panic on the event loop.
        Box::new(move |dmabuf| {
            importing
                .try_borrow_mut()
                .is_ok_and(|mut graphics| graphics.renderer().import_dmabuf(dmabuf, None).is_ok())
        }),
    );
    let frames = Frames {
        backend,
        handle: handle.clone(),
        output: output.clone(),
        clock: wake_clock,
        due: Rc::new(Cell::new(false)),
        failures: Rc::clone(&failures),
    };
    let failures_at_exit = Rc::clone(&failures);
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
            WinitEvent::Focus(false) => state.comp.release_held_keys(focus_lost_time()),
            WinitEvent::Focus(true) => {}
        })
        .map_err(|e| BackendError::EventLoop(e.error))?;

    // The sockets come last: only the event loop answers them, and the
    // window and its software renderer can take seconds to start (#694).
    let served = serve(
        &handle,
        &mut session,
        wiring,
        signals,
        true,
        NestedError::Wayland,
    )?;
    info!(socket = ?served.name, "nested compositor listening; run clients with WAYLAND_DISPLAY set to it");
    let run_result = end_runs_at_exit(&failures_at_exit, serve::run(&mut event_loop, &mut session));
    drop(served);
    run_result?;
    Ok(())
}

/// The render node's path the renderer's EGL device names, at path
/// level, or the reason no path came, with the EGL error's own text
/// when that step produced one.
fn render_node_lookup(renderer: &GlesRenderer) -> Result<PathBuf, FallbackReason> {
    match EGLDevice::device_for_display(renderer.egl_context().display()) {
        Err(err) => Err(FallbackReason::NoDevice(Some(err.to_string()))),
        Ok(device) => match device.render_device_path() {
            Err(err) => Err(FallbackReason::NoRenderNodePath(Some(err.to_string()))),
            Ok(path) => Ok(path),
        },
    }
}

/// The time of a focus loss, as Smithay's input time, until it
/// moves onto the compositor's clock with #56.
#[expect(
    clippy::disallowed_methods,
    reason = "real time: Smithay's InputTime::now, which moves onto the compositor's clock with #56"
)]
fn focus_lost_time() -> InputTime {
    InputTime::now()
}

/// End every open run of draw failures, then return the run's result,
/// so a run's count is logged at teardown even when the run failed.
fn end_runs_at_exit<D: 'static>(
    failures: &FailureWake<D>,
    run_result: Result<(), BackendError>,
) -> Result<(), BackendError> {
    failures.finish();
    run_result
}

/// What paces the nested window's frames: the next one is drawn one
/// refresh period after the last, not at once, so the loop serves its
/// sockets between frames instead of waiting on frame after frame.
struct Frames {
    backend: Rc<RefCell<WinitGraphicsBackend<GlesRenderer>>>,
    handle: LoopHandle<'static, Session>,
    /// The nested output, whose mode's refresh paces the frames.
    output: Output,
    /// The clock the next frame is timed on.
    clock: std::sync::Arc<dyn crate::clock::Clock>,
    /// Whether a timer for the next frame is set already.
    due: Rc<Cell<bool>>,
    /// The draw failures, so a frame that could not be timed logs
    /// once, counted, as a failed draw does.
    failures: Rc<FailureWake<Session>>,
}

impl Frames {
    /// One refresh of the nested output, as its current mode gives it.
    fn period(&self) -> Duration {
        output_period(&self.output)
    }

    /// Ask for the next frame one period from now, unless it is asked for
    /// already.
    fn next(&self) {
        let backend = Rc::clone(&self.backend);
        schedule_next_frame(
            &self.handle,
            &self.clock,
            self.period(),
            &self.due,
            &self.failures,
            &Rc::new(move || {
                backend.borrow().window().request_redraw();
            }),
        );
    }
}

/// Ask for one frame `period` from now on `clock`, unless one is
/// asked for already. When the timer cannot be armed, the frame is
/// asked for at once and the failure is logged once, counted.
fn schedule_next_frame<D: 'static, R: Fn() + 'static>(
    handle: &LoopHandle<'static, D>,
    clock: &std::sync::Arc<dyn crate::clock::Clock>,
    period: Duration,
    due: &Rc<Cell<bool>>,
    failures: &FailureWake<D>,
    request: &Rc<R>,
) {
    if due.replace(true) {
        return;
    }
    let timed_due = Rc::clone(due);
    let timed = Rc::clone(request);
    let due_at = clock.mono().saturating_add(period);
    let clock_timer = ClockTimer::new(handle, std::sync::Arc::clone(clock), move |_, now| {
        if now < due_at {
            return Some(due_at);
        }
        timed_due.set(false);
        timed();
        None
    });
    if let Err(err) = clock_timer.arm(due_at) {
        warn_next_frame(failures, &err);
        due.set(false);
        request();
    }
    // Dropping `clock_timer` keeps the wake: its timer and idle
    // closures hold the timer's inner state until the check fires.
}

/// Log a frame that could not be timed, once per run, counted.
fn warn_next_frame<D: 'static>(
    failures: &FailureWake<D>,
    err: &smithay::reexports::calloop::Error,
) {
    if failures.failed("next-frame") {
        warn!(error = %err, "could not time the next frame; drawing it at once");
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

/// The fastest of `rates`, in millihertz, or a made-up output's rate when
/// there are none.
fn fastest_refresh(rates: Vec<u32>) -> i32 {
    rates
        .into_iter()
        .max()
        .map_or(REFRESH_MHZ, |mhz| i32::try_from(mhz).unwrap_or(i32::MAX))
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
    /// The draw failures, by site: the first of a run logs, repeats
    /// are counted, and a run quiet for a second logs its count.
    failures: Rc<FailureWake<Session>>,
}

impl Drawing {
    /// End runs of failures that have gone quiet, before this frame's
    /// failure, if any, joins one.
    fn begin_frame(&self) {
        self.failures.check();
    }

    /// Log a frame that could not bind, once per run, counted.
    fn warn_bind(&self, err: &impl Display) {
        if self.failures.failed("bind") {
            warn!(%err, "could not bind the nested window");
        }
    }

    /// Log a frame that could not draw, once per run, counted.
    fn warn_draw(&self, err: &impl Debug) {
        if self.failures.failed("draw") {
            warn!(?err, "could not draw the nested output");
        }
    }

    /// Log a frame that could not be shown, once per run, counted.
    fn warn_show(&self, err: &impl Display) {
        if self.failures.failed("show") {
            warn!(%err, "could not show the frame");
        }
    }
}

/// The nested backend's lines for its runs of draw failures, logged
/// here so they carry its target beside each run's first failure.
const DRAW_FAILURES: StreakLog = StreakLog {
    ended: log_draw_run_ended,
    wake_failed: warn_draw_wake_failed,
};

/// Log a run of nested draw failures that ended, with its count.
fn log_draw_run_ended(run: &StreakEnded) {
    info!(
        site = %run.site,
        failures = run.failures,
        "a run of nested draw failures ended"
    );
}

/// Warn that the wake for a run of draw failures to end could not be
/// armed.
fn warn_draw_wake_failed(err: &LoopError) {
    warn!(error = %err, "could not wake for a run of nested draw failures to end");
}

/// Draw what changed on the nested output and tell clients a frame passed.
/// A frame with no damage is not shown, so it does not wait for the host's
/// vertical blank. Each frame logs, at trace, how long drawing and showing
/// it took, and whether it was shown. The clients' presentation feedback
/// says the frame was presented, unless it could not be drawn or shown.
fn redraw(
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
    output: &Output,
    drawing: &mut Drawing,
    comp: &mut Comp,
) {
    drawing.begin_frame();
    let began = comp.time_clock.mono();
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
            .map_err(|err| drawing.warn_draw(&err))
        }
        Err(err) => {
            drawing.warn_bind(&err);
            Err(())
        }
    };
    let shown = match &drawn {
        Ok(Some(changed)) => backend
            .submit(Some(changed))
            .map_err(|err| {
                drawing.bound = false;
                drawing.warn_show(&err);
            })
            .is_ok(),
        _ => false,
    };
    // A frame with nothing new shows what is already on screen.
    let presented = shown || matches!(drawn, Ok(None));
    let elapsed = comp.time_clock.mono();
    trace!(
        took_us = u64::try_from(elapsed.saturating_sub(began).as_micros()).unwrap_or(u64::MAX),
        shown, "drew the nested output"
    );
    let frame = if presented {
        Frame::Presented { due: elapsed }
    } else {
        Frame::Discarded
    };
    comp.send_frames(output, frame);
    comp.space.refresh();
    comp.popups.cleanup();
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;

    use smithay::backend::renderer::damage::OutputDamageTracker;
    use smithay::reexports::calloop::EventLoop;
    use smithay::utils::Transform;

    use super::{
        DRAW_FAILURES, Drawing, LoopError, chords_from, end_runs_at_exit, fastest_refresh,
        schedule_next_frame, warn_next_frame,
    };
    use test_assert::{assert_err, assert_len, assert_ok, assert_one};

    use crate::chords::{ModError, Mods, ReservedChords};
    use crate::clock::Clock;
    use crate::clock::fake::FakeClock;
    use crate::error::{BackendError, NestedError, NestedModError};
    use crate::log::capture::{at_level_with, capturing, field, with_message};
    use crate::log::{Draft, FailureWake, Hub, Level, Value};
    use crate::outputs::frame_period;
    use crate::serve;
    use crate::state::Session;

    /// An event loop, a wake on `clock`, and the clock tests move.
    fn wake() -> (EventLoop<'static, ()>, FailureWake<()>, FakeClock) {
        let clock = FakeClock::default();
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let dyn_clock: Arc<dyn Clock> = Arc::new(clock.clone());
        let wake = FailureWake::new(&event_loop.handle(), dyn_clock, DRAW_FAILURES);
        (event_loop, wake, clock)
    }

    #[track_caller]
    fn turn(event_loop: &mut EventLoop<'static, ()>) {
        event_loop
            .dispatch(Some(Duration::ZERO), &mut ())
            .expect("dispatch");
    }

    /// Run `body` under an `info` capture.
    fn capture_info(body: impl FnOnce(&Hub)) {
        capturing("info", FakeClock::default(), body);
    }

    /// The drafts of the runs `hub` has logged as ended.
    fn ended_runs(hub: &Hub) -> Vec<Draft> {
        with_message(hub, "a run of nested draw failures ended")
    }

    /// The drafts of `hub` logged at warn with `message`.
    fn warned(hub: &Hub, message: &str) -> Vec<Draft> {
        at_level_with(hub, Level::Warn, message)
    }

    /// Drawing on a session's event loop, with its failures on `clock`.
    fn drawing() -> (EventLoop<'static, Session>, Drawing, FakeClock) {
        let clock = FakeClock::default();
        let dyn_clock: Arc<dyn Clock> = Arc::new(clock.clone());
        let (event_loop, _session) =
            serve::start(ReservedChords::default(), NestedError::Wayland, dyn_clock)
                .expect("start a session");
        let failures = Rc::new(FailureWake::new(
            &event_loop.handle(),
            Arc::new(clock.clone()),
            DRAW_FAILURES,
        ));
        let drawing = Drawing {
            damage: OutputDamageTracker::new((1920, 1080), 1.0, Transform::Normal),
            bound: false,
            failures,
        };
        (event_loop, drawing, clock)
    }

    #[test]
    fn a_quiet_run_ends_on_the_clock_without_another_frame() {
        capture_info(|hub| {
            let (mut event_loop, wake, clock) = wake();
            assert!(wake.failed("draw"), "the first failure logs");
            assert!(!wake.failed("draw"), "a repeat is counted");
            assert!(!wake.failed("draw"), "a third failure is counted");
            turn(&mut event_loop);
            assert_eq!(ended_runs(hub), Vec::new(), "no quiet second yet");
            clock.advance(Duration::from_millis(999));
            turn(&mut event_loop);
            assert_eq!(ended_runs(hub), Vec::new(), "999 ms is not a second");
            clock.advance(Duration::from_millis(1));
            turn(&mut event_loop);
            let ended = assert_one!("the run ends once the second passes", ended_runs(hub));
            assert_eq!(ended.level, Level::Info);
            assert_eq!(
                ended.target.as_str(),
                "comp.nested",
                "the count logs under the nested backend's target, beside its first failure"
            );
            assert_eq!(field(&ended, "site"), Some(&Value::Text("draw".to_owned())));
            assert_eq!(field(&ended, "failures"), Some(&Value::Uint(3)));
            // Positive control: it ends once, and a new failure logs.
            clock.advance(Duration::from_secs(10));
            turn(&mut event_loop);
            assert_len!("an ended run stays ended", 1, &ended_runs(hub));
            assert!(wake.failed("draw"), "the first failure of a new run logs");
        });
    }

    #[test]
    fn a_repeat_arms_the_wake_for_the_repeat() {
        capture_info(|hub| {
            let (mut event_loop, wake, clock) = wake();
            assert!(wake.failed("draw"));
            clock.advance(Duration::from_millis(900));
            assert!(!wake.failed("draw"), "the repeat extends the run");
            clock.advance(Duration::from_millis(900));
            turn(&mut event_loop);
            assert_eq!(
                ended_runs(hub),
                Vec::new(),
                "900 ms since the repeat is not a second"
            );
            clock.advance(Duration::from_millis(100));
            turn(&mut event_loop);
            let ended = assert_one!("the ended run", ended_runs(hub));
            assert_eq!(field(&ended, "failures"), Some(&Value::Uint(2)));
        });
    }

    #[test]
    fn finish_ends_an_open_run_at_teardown() {
        capture_info(|hub| {
            let (_wake_loop, wake, _wake_clock) = wake();
            assert!(wake.failed("draw"));
            assert!(!wake.failed("draw"));
            wake.finish();
            let ended = assert_one!("teardown ends the open run", ended_runs(hub));
            assert_eq!(field(&ended, "failures"), Some(&Value::Uint(2)));
            // Positive control: a second finish ends nothing again.
            wake.finish();
            assert_len!("an ended run stays ended", 1, &ended_runs(hub));
        });
    }

    #[test]
    fn check_ends_a_quiet_run_before_a_new_failure() {
        capture_info(|hub| {
            let (_event_loop, wake, clock) = wake();
            assert!(wake.failed("draw"));
            clock.advance(Duration::from_secs(1));
            wake.check();
            assert_len!("the quiet run ended", 1, &ended_runs(hub));
            assert!(wake.failed("draw"), "a new run's first failure logs");
        });
    }

    #[test]
    fn a_frame_ends_a_quiet_draw_run_before_its_next_failure() {
        capture_info(|hub| {
            let (_event_loop, drawing, clock) = drawing();
            drawing.begin_frame();
            assert_eq!(ended_runs(hub), Vec::new(), "no run yet");
            drawing.warn_draw(&"draw broke");
            drawing.warn_draw(&"draw broke");
            drawing.warn_draw(&"draw broke");
            assert_len!(
                "only the first failure of a run warns",
                1,
                &warned(hub, "could not draw the nested output")
            );
            clock.advance(Duration::from_millis(999));
            drawing.begin_frame();
            assert_eq!(ended_runs(hub), Vec::new(), "999 ms is not a second");
            clock.advance(Duration::from_millis(1));
            drawing.begin_frame();
            let ended = assert_one!("a frame ends the quiet run", ended_runs(hub));
            assert_eq!(field(&ended, "failures"), Some(&Value::Uint(3)));
            drawing.warn_draw(&"draw broke");
            assert_len!(
                "a new run's first failure warns",
                2,
                &warned(hub, "could not draw the nested output")
            );
        });
    }

    #[test]
    fn a_wake_that_cannot_be_armed_warns_under_the_nested_target() {
        capture_info(|hub| {
            (DRAW_FAILURES.wake_failed)(&LoopError::InvalidToken);
            let warnings = warned(
                hub,
                "could not wake for a run of nested draw failures to end",
            );
            let warning = assert_one!("the warning logs once", warnings);
            assert_eq!(
                warning.target.as_str(),
                "comp.nested",
                "it logs under the nested backend's target"
            );
        });
    }

    #[test]
    fn each_draw_failure_site_warns_once_per_run() {
        capture_info(|hub| {
            let (_event_loop, drawing, _clock) = drawing();
            drawing.warn_bind(&"bind broke");
            drawing.warn_bind(&"bind broke");
            assert_len!(
                "bind warns once per run",
                1,
                &warned(hub, "could not bind the nested window")
            );
            drawing.warn_draw(&"draw broke");
            drawing.warn_draw(&"draw broke");
            assert_len!(
                "draw warns once per run, its own run",
                1,
                &warned(hub, "could not draw the nested output")
            );
            drawing.warn_show(&"show broke");
            drawing.warn_show(&"show broke");
            assert_len!(
                "show warns once per run",
                1,
                &warned(hub, "could not show the frame")
            );
            let (_wake_loop, wake, _wake_clock) = wake();
            warn_next_frame(&wake, &smithay::reexports::calloop::Error::InvalidToken);
            warn_next_frame(&wake, &smithay::reexports::calloop::Error::InvalidToken);
            assert_len!(
                "next-frame warns once per run",
                1,
                &warned(hub, "could not time the next frame; drawing it at once")
            );
        });
    }

    #[test]
    fn a_second_next_frame_ask_waits_for_the_first_timer() {
        let (mut event_loop, wake, clock) = wake();
        let clock_arc: Arc<dyn Clock> = Arc::new(clock.clone());
        let due = Rc::new(Cell::new(false));
        let requests = Rc::new(Cell::new(0_usize));
        let requesting = Rc::clone(&requests);
        schedule_next_frame(
            &event_loop.handle(),
            &clock_arc,
            Duration::from_millis(10),
            &due,
            &wake,
            &Rc::new(move || {
                requesting.set(requesting.get() + 1);
            }),
        );
        assert!(due.get(), "a timer is set for the next frame");
        let requesting_again = Rc::clone(&requests);
        schedule_next_frame(
            &event_loop.handle(),
            &clock_arc,
            Duration::from_millis(10),
            &due,
            &wake,
            &Rc::new(move || {
                requesting_again.set(requesting_again.get() + 1);
            }),
        );
        assert_eq!(requests.get(), 0, "no frame before its period");
        turn(&mut event_loop);
        assert_eq!(requests.get(), 0, "the second ask added no timer");
        clock.advance(Duration::from_millis(9));
        turn(&mut event_loop);
        assert_eq!(requests.get(), 0, "9 ms is not the 10 ms period");
        clock.advance(Duration::from_millis(1));
        turn(&mut event_loop);
        assert_eq!(
            requests.get(),
            1,
            "one timer asks for one frame, not one per ask"
        );
        assert!(!due.get(), "the timer cleared the due flag");
        schedule_next_frame(
            &event_loop.handle(),
            &clock_arc,
            Duration::from_millis(10),
            &due,
            &wake,
            &Rc::new(move || {}),
        );
        assert!(due.get(), "a new timer is set after the first fired");
        clock.advance(Duration::from_millis(10));
        turn(&mut event_loop);
        assert!(!due.get(), "the new timer fired too");
    }

    #[test]
    fn end_runs_at_exit_ends_open_runs_and_returns_the_run_result() {
        capture_info(|hub| {
            let (_wake_loop, wake, _wake_clock) = wake();
            assert!(wake.failed("draw"));
            assert!(!wake.failed("draw"));
            assert_ok!("a good run stays good", end_runs_at_exit(&wake, Ok(())));
            assert_len!("teardown ends the open run", 1, &ended_runs(hub));
            assert!(wake.failed("bind"));
            let failed = end_runs_at_exit(
                &wake,
                Err(BackendError::EventLoop(
                    smithay::reexports::calloop::Error::InvalidToken,
                )),
            );
            assert_err!("the run's error still propagates", failed);
            assert_len!(
                "a failed run's open run ends before the error returns",
                2,
                &ended_runs(hub)
            );
        });
    }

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
        // No monitor names a rate: a made-up output's 60 Hz.
        assert_eq!(fastest_refresh(Vec::new()), 60_000);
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
