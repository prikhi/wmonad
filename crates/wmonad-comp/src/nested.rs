//! The nested backend: wmonad runs in a window on the host session.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fmt::{Debug, Display};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Duration;

use smithay::backend::input::InputTime;
use smithay::backend::renderer::ImportDma as _;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent, WinitGraphicsBackend};
use smithay::desktop::space::render_output;
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventSource, LoopHandle};
use smithay::reexports::winit::dpi::LogicalSize;
use smithay::reexports::winit::window::WindowAttributes;
use smithay::utils::Transform;
use tracing::{info, trace, warn};

use crate::chords::{ReservedChords, parse_mod};
use crate::error::{BackendError, NestedError, NestedModError};
use crate::log::{FailureStreak, StreakEnded};
use crate::outputs::{REFRESH_MHZ, frame_period};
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

/// Open a window on the host session, serve the session that `wiring`
/// names on a new Wayland socket and its control socket.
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
    let served = serve(
        &handle,
        &mut session,
        wiring,
        signals,
        true,
        NestedError::Wayland,
    )?;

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
    // shown.
    let output = session.comp.add_output(
        "winit",
        backend.window_size(),
        Transform::Flipped180,
        fastest_refresh(desktop_refreshes(&backend)),
    );
    let failures = Rc::new(FailureWake::new(&handle, wake_clock));
    let mut drawing = Drawing {
        damage: OutputDamageTracker::from_output(&output),
        bound: false,
        failures: Rc::clone(&failures),
    };
    info!("the nested window is open; reading its renderer's dmabuf formats");
    let formats = backend.renderer().dmabuf_formats();
    let backend = Rc::new(RefCell::new(backend));
    let importing = Rc::clone(&backend);
    session.comp.offer_dmabuf(
        formats,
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
            WinitEvent::Focus(false) => state.comp.release_held_keys(InputTime::now()),
            WinitEvent::Focus(true) => {}
        })
        .map_err(|e| BackendError::EventLoop(e.error))?;

    info!(socket = ?served.name, "nested compositor listening; run clients with WAYLAND_DISPLAY set to it");
    let run_result = end_runs_at_exit(&failures_at_exit, serve::run(&mut event_loop, &mut session));
    drop(served);
    run_result?;
    Ok(())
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
    /// Whether a timer for the next frame is set already.
    due: Rc<Cell<bool>>,
    /// The draw failures, so a frame that could not be timed logs
    /// once, counted, as a failed draw does.
    failures: Rc<FailureWake<Session>>,
}

impl Frames {
    /// One refresh of the nested output, as its current mode gives it.
    fn period(&self) -> Duration {
        frame_period(self.output.current_mode().map_or(0, |mode| mode.refresh))
    }

    /// Ask for the next frame one period from now, unless it is asked for
    /// already.
    fn next(&self) {
        let backend = Rc::clone(&self.backend);
        schedule_next_frame(
            &self.handle,
            self.period(),
            &self.due,
            &self.failures,
            &Rc::new(move || {
                backend.borrow().window().request_redraw();
            }),
        );
    }
}

/// Ask for one frame `period` from now through a timer, unless a timer
/// is asked for already. When the timer cannot be set, the frame is
/// asked for at once and the failure is logged once, counted.
fn schedule_next_frame<D: 'static, R: Fn() + 'static>(
    handle: &LoopHandle<'static, D>,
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
    let set = handle.insert_source(Timer::from_duration(period), move |_, (), _| {
        timed_due.set(false);
        timed();
        TimeoutAction::Drop
    });
    if let Err(err) = set {
        warn_next_frame(failures, &err.error);
        due.set(false);
        request();
    }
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

/// Draw failures at each log site, counted and ended on the clock: a
/// failure arms a [`ClockTimer`] wake for its run's quiet deadline, so
/// the run ends on time even when no frame comes after it, and
/// [`FailureWake::finish`] ends every open run at teardown.
struct FailureWake<D: 'static> {
    streak: Rc<RefCell<FailureStreak>>,
    timer: ClockTimer<D>,
}

impl<D: 'static> Clone for FailureWake<D> {
    fn clone(&self) -> Self {
        Self {
            streak: Rc::clone(&self.streak),
            timer: self.timer.clone(),
        }
    }
}

impl<D: 'static> FailureWake<D> {
    /// A wake with no runs, timing its streaks on `clock`. The wake
    /// reads the same clock as the streaks, so it fires at their
    /// deadlines.
    fn new(
        handle: &LoopHandle<'static, D>,
        clock: std::sync::Arc<dyn crate::clock::Clock>,
    ) -> Self {
        let streak = Rc::new(RefCell::new(FailureStreak::new(std::sync::Arc::clone(
            &clock,
        ))));
        let timer_streak = Rc::clone(&streak);
        let timer = ClockTimer::new(handle, clock, move |_, _| {
            let ended = timer_streak.borrow_mut().check();
            log_ended(ended);
            timer_streak.borrow().next_deadline()
        });
        Self { streak, timer }
    }

    /// Count a failure at `site`, and return whether it is the first
    /// of its run, so the caller logs it. Repeats return false and are
    /// only counted. The wake is armed for the run's quiet deadline,
    /// so a run with no failure after it still ends on time.
    fn failed(&self, site: &'static str) -> bool {
        let first = self.streak.borrow_mut().failed(site);
        if let Some(due) = self.streak.borrow().next_deadline()
            && let Err(err) = self.timer.arm(due)
        {
            trace!(%err, "could not wake for a run of draw failures to end");
        }
        first
    }

    /// End every run that has gone quiet, and log each with its count.
    fn check(&self) {
        let ended = self.streak.borrow_mut().check();
        log_ended(ended);
    }

    /// End every open run and log each with its count, at teardown,
    /// when no wake will come after the run's last failure.
    fn finish(&self) {
        self.timer.cancel();
        let ended = self.streak.borrow_mut().end_all();
        log_ended(ended);
    }
}

/// Log each ended run once, with its count.
fn log_ended(ended: Vec<StreakEnded>) {
    for run in ended {
        info!(
            site = %run.site,
            failures = run.failures,
            "a run of nested draw failures ended"
        );
    }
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
    let elapsed = comp.started.elapsed();
    trace!(
        took_us = u64::try_from(elapsed.saturating_sub(began).as_micros()).unwrap_or(u64::MAX),
        shown, "drew the nested output"
    );
    comp.send_frames(output, presented);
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
    use std::time::{Duration, Instant};

    use smithay::backend::renderer::damage::OutputDamageTracker;
    use smithay::reexports::calloop::EventLoop;
    use smithay::utils::Transform;
    use tracing_subscriber::Layer as _;
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::{
        Drawing, FailureWake, chords_from, end_runs_at_exit, fastest_refresh, schedule_next_frame,
        warn_next_frame,
    };
    use crate::chords::{ModError, Mods, ReservedChords};
    use crate::clock::Clock;
    use crate::clock::fake::FakeClock;
    use crate::error::{BackendError, NestedError, NestedModError};
    use crate::log::{Directives, Draft, Hub, HubLayer, Level, LiveFilter, Value};
    use crate::outputs::frame_period;
    use crate::serve;
    use crate::state::Session;

    /// An event loop, a wake on `clock`, and the clock tests move.
    fn wake() -> (EventLoop<'static, ()>, FailureWake<()>, FakeClock) {
        let clock = FakeClock::default();
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let dyn_clock: Arc<dyn Clock> = Arc::new(clock.clone());
        let wake = FailureWake::new(&event_loop.handle(), dyn_clock);
        (event_loop, wake, clock)
    }

    #[track_caller]
    fn turn(event_loop: &mut EventLoop<'static, ()>) {
        event_loop
            .dispatch(Some(Duration::ZERO), &mut ())
            .expect("dispatch");
    }

    /// Run `body` under an `info` subscriber fed by `hub`.
    fn capture_info(body: impl FnOnce(&Hub)) {
        let hub = Hub::new(FakeClock::default());
        let filter = LiveFilter::new("info".parse::<Directives>().unwrap());
        let subscriber = tracing_subscriber::registry()
            .with(HubLayer::new(Arc::clone(&hub)).with_filter(filter));
        tracing::subscriber::with_default(subscriber, || body(&hub));
    }

    fn field<'a>(draft: &'a Draft, name: &str) -> Option<&'a Value> {
        draft
            .fields
            .iter()
            .find_map(|(known, value)| (known == name).then_some(value))
    }

    /// The drafts of the runs `hub` has logged as ended.
    fn ended_runs(hub: &Hub) -> Vec<Draft> {
        hub.ring()
            .iter()
            .map(|record| record.draft().clone())
            .filter(|draft| draft.message == "a run of nested draw failures ended")
            .collect()
    }

    /// The drafts of `hub` logged at warn with `message`.
    fn warned(hub: &Hub, message: &str) -> Vec<Draft> {
        hub.ring()
            .iter()
            .map(|record| record.draft().clone())
            .filter(|draft| draft.level == Level::Warn && draft.message == message)
            .collect()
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
            let ended = ended_runs(hub);
            assert_eq!(ended.len(), 1, "the run ends once the second passes");
            assert_eq!(ended[0].level, Level::Info);
            assert_eq!(
                field(&ended[0], "site"),
                Some(&Value::Text("draw".to_owned()))
            );
            assert_eq!(field(&ended[0], "failures"), Some(&Value::Uint(3)));
            // Positive control: it ends once, and a new failure logs.
            clock.advance(Duration::from_secs(10));
            turn(&mut event_loop);
            assert_eq!(ended_runs(hub).len(), 1, "an ended run stays ended");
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
            assert_eq!(
                field(&ended_runs(hub)[0], "failures"),
                Some(&Value::Uint(2))
            );
        });
    }

    #[test]
    fn finish_ends_an_open_run_at_teardown() {
        capture_info(|hub| {
            let (_wake_loop, wake, _wake_clock) = wake();
            assert!(wake.failed("draw"));
            assert!(!wake.failed("draw"));
            wake.finish();
            let ended = ended_runs(hub);
            assert_eq!(ended.len(), 1, "teardown ends the open run");
            assert_eq!(field(&ended[0], "failures"), Some(&Value::Uint(2)));
            // Positive control: a second finish ends nothing again.
            wake.finish();
            assert_eq!(ended_runs(hub).len(), 1, "an ended run stays ended");
        });
    }

    #[test]
    fn check_ends_a_quiet_run_before_a_new_failure() {
        capture_info(|hub| {
            let (_event_loop, wake, clock) = wake();
            assert!(wake.failed("draw"));
            clock.advance(Duration::from_secs(1));
            wake.check();
            assert_eq!(ended_runs(hub).len(), 1, "the quiet run ended");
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
            assert_eq!(
                warned(hub, "could not draw the nested output").len(),
                1,
                "only the first failure of a run warns"
            );
            clock.advance(Duration::from_millis(999));
            drawing.begin_frame();
            assert_eq!(ended_runs(hub), Vec::new(), "999 ms is not a second");
            clock.advance(Duration::from_millis(1));
            drawing.begin_frame();
            let ended = ended_runs(hub);
            assert_eq!(ended.len(), 1, "a frame ends the quiet run");
            assert_eq!(field(&ended[0], "failures"), Some(&Value::Uint(3)));
            drawing.warn_draw(&"draw broke");
            assert_eq!(
                warned(hub, "could not draw the nested output").len(),
                2,
                "a new run's first failure warns"
            );
        });
    }

    #[test]
    fn each_draw_failure_site_warns_once_per_run() {
        capture_info(|hub| {
            let (_event_loop, drawing, _clock) = drawing();
            drawing.warn_bind(&"bind broke");
            drawing.warn_bind(&"bind broke");
            assert_eq!(
                warned(hub, "could not bind the nested window").len(),
                1,
                "bind warns once per run"
            );
            drawing.warn_draw(&"draw broke");
            drawing.warn_draw(&"draw broke");
            assert_eq!(
                warned(hub, "could not draw the nested output").len(),
                1,
                "draw warns once per run, its own run"
            );
            drawing.warn_show(&"show broke");
            drawing.warn_show(&"show broke");
            assert_eq!(
                warned(hub, "could not show the frame").len(),
                1,
                "show warns once per run"
            );
            let (_wake_loop, wake, _wake_clock) = wake();
            warn_next_frame(&wake, &smithay::reexports::calloop::Error::InvalidToken);
            warn_next_frame(&wake, &smithay::reexports::calloop::Error::InvalidToken);
            assert_eq!(
                warned(hub, "could not time the next frame; drawing it at once").len(),
                1,
                "next-frame warns once per run"
            );
        });
    }

    #[test]
    fn waits_a_second_next_frame_ask_waits_for_the_first_timer() {
        let (mut event_loop, wake, _clock) = wake();
        let due = Rc::new(Cell::new(false));
        let requests = Rc::new(Cell::new(0_usize));
        let requesting = Rc::clone(&requests);
        schedule_next_frame(
            &event_loop.handle(),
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
            Duration::from_millis(10),
            &due,
            &wake,
            &Rc::new(move || {
                requesting_again.set(requesting_again.get() + 1);
            }),
        );
        assert_eq!(requests.get(), 0, "no frame before its period");
        event_loop
            .dispatch(Some(Duration::ZERO), &mut ())
            .expect("dispatch without waiting");
        assert_eq!(requests.get(), 0, "the second ask added no timer");
        let began = Instant::now();
        while began.elapsed() < Duration::from_millis(50) {
            event_loop
                .dispatch(Some(Duration::from_millis(2)), &mut ())
                .expect("dispatch until the period passes");
        }
        assert_eq!(
            requests.get(),
            1,
            "one timer asks for one frame, not one per ask"
        );
        assert!(!due.get(), "the timer cleared the due flag");
        schedule_next_frame(
            &event_loop.handle(),
            Duration::from_millis(10),
            &due,
            &wake,
            &Rc::new(move || {}),
        );
        assert!(due.get(), "a new timer is set after the first fired");
    }

    #[test]
    fn end_runs_at_exit_ends_open_runs_and_returns_the_run_result() {
        capture_info(|hub| {
            let (_wake_loop, wake, _wake_clock) = wake();
            assert!(wake.failed("draw"));
            assert!(!wake.failed("draw"));
            assert!(
                end_runs_at_exit(&wake, Ok(())).is_ok(),
                "a good run stays good"
            );
            assert_eq!(ended_runs(hub).len(), 1, "teardown ends the open run");
            assert!(wake.failed("bind"));
            let failed = end_runs_at_exit(
                &wake,
                Err(BackendError::EventLoop(
                    smithay::reexports::calloop::Error::InvalidToken,
                )),
            );
            assert!(failed.is_err(), "the run's error still propagates");
            assert_eq!(
                ended_runs(hub).len(),
                2,
                "a failed run's open run ends before the error returns"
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
