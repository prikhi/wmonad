//! A backend with no screen: virtual outputs that tests add and remove,
//! and input that tests inject.

use crate::clock::{Clock, SystemClock};
use crate::log::{Hub, LiveFilter};
use std::ffi::OsStr;
use std::fmt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use smithay::backend::input::{ButtonState, InputTime, KeyState};
use smithay::output::Output;
use smithay::reexports::calloop::{EventLoop, EventSource, LoopHandle};
use smithay::reexports::wayland_server::Client;
use smithay::utils::Transform;
use tracing::info;

use crate::chords::{ReservedAction, ReservedChords};
use crate::control::{self, ControlError, ControlSocket};
use crate::error::{BackendError, HeadlessError};
use crate::log::FloodPolicy;
use crate::outputs::REFRESH_MHZ;
use crate::protocols::output::output_period;
use crate::protocols::presentation::Frame;
use crate::serve::{self, Wiring, serve};
use crate::state::{ClientState, Comp, Session};
use crate::wm::clock_timer::ClockTimer;
use crate::wm::exchange::Agreed;
use crate::wm::supervisor::WmCommand;
use crate::wm::tap::Tap;

/// The size of every virtual output, in pixels.
const OUTPUT_SIZE: (i32, i32) = (1920, 1080);

/// A running compositor with virtual outputs and no screen.
pub struct Headless {
    event_loop: EventLoop<'static, Session>,
    session: Session,
    /// The clock `run` paces its outputs on.
    clock: Arc<dyn Clock>,
    next_output: u32,
    control: Option<ControlSocket>,
}

impl fmt::Debug for Headless {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Headless")
            .field("outputs", &self.outputs())
            .field("windows", &self.windows())
            .finish_non_exhaustive()
    }
}

impl Headless {
    /// Start a compositor with `outputs` virtual outputs, named
    /// `headless-1` upward.
    ///
    /// # Errors
    ///
    /// Fails when the event loop, the display or the keyboard cannot be set
    /// up.
    pub fn new(outputs: u32) -> Result<Self, HeadlessError> {
        Self::with_clock(outputs, SystemClock::new())
    }

    /// Start a compositor with `outputs` virtual outputs, timing its
    /// recorder, its supervised WMs and every WM that joins on `clock`.
    ///
    /// # Errors
    ///
    /// Fails when the event loop, the display or the keyboard cannot be set
    /// up.
    pub fn with_clock(outputs: u32, clock: impl Clock) -> Result<Self, HeadlessError> {
        let clock: Arc<dyn Clock> = Arc::new(clock);
        let (event_loop, session) = serve::start(
            ReservedChords::default(),
            HeadlessError::Wayland,
            Arc::clone(&clock),
        )?;
        let mut headless = Self {
            event_loop,
            session,
            clock,
            next_output: 1,
            control: None,
        };
        for _ in 0..outputs {
            headless.add_output();
        }
        Ok(headless)
    }

    /// Let the control socket's `log-level` request show and change this
    /// filter: the process's live log filter, which the binary starts. Set
    /// it before a WM joins: a WM is sent the filter at its join and at each
    /// change through the control socket, not when it is set here.
    pub fn set_log_filter(&mut self, filter: LiveFilter) {
        self.session.comp.log_filter = Some(filter);
    }

    /// Let the WM's log records join this hub: the process's log hub,
    /// which the binary starts.
    pub fn set_log_hub(&mut self, hub: Arc<Hub>) {
        self.session.comp.log_hub = Some(hub);
    }

    /// Run the manage cycle with a WM that joined on `agreed`: it hears
    /// every output and window, then each change, and its commands apply.
    /// Each cycle's `now` reads this compositor's one clock.
    pub fn join_wm(&mut self, agreed: Agreed) {
        let handle = self.event_loop.handle();
        self.session.comp.join_wm(&handle, agreed, None);
    }

    /// Match the reserved chords of `table` from now on, in place of the
    /// default ones, as a config that binds them will.
    pub fn set_reserved_chords(&mut self, table: ReservedChords) {
        self.session.comp.chords = table;
    }

    /// Give the flood guard of each WM that joins from now on `policy`, in
    /// place of the default.
    pub const fn set_flood_policy(&mut self, policy: FloodPolicy) {
        self.session.comp.wm.log.flood_policy = policy;
    }

    /// Write `dump-trace` files to `dir` instead of resolving the
    /// traces folder from the environment, as a test that cannot set
    /// the environment needs.
    pub fn set_trace_dir(&mut self, dir: PathBuf) {
        self.session.comp.trace.dir = Some(dir);
    }

    /// Let `tap` hear every byte between the compositor and its WMs from
    /// now on, for every WM, whether its supervisor started before or
    /// after, in place of the flight recorder, which hears nothing more.
    pub fn set_wm_tap(&mut self, tap: Rc<dyn Tap>) {
        self.session.comp.wm.tap.set(tap);
    }

    /// Start the WM `command` runs, keep it supervised, and run the manage
    /// cycle with it once it joins, as [`Headless::join_wm`] does. With a
    /// log hub and a log filter set, the WM's stdout and stderr join the
    /// hub as `wm.stderr` lines; else they are this process's.
    pub fn supervise_wm(&mut self, command: WmCommand) {
        let handle = self.event_loop.handle();
        self.session
            .comp
            .supervise_wm(&handle, command, false, None);
    }

    /// [`Headless::supervise_wm`], with `build` as the front door whose
    /// `build --json` rebuilds the config on a restart, before the WM that
    /// built starts.
    pub fn supervise_wm_rebuilt_by(&mut self, command: WmCommand, build: PathBuf) {
        let handle = self.event_loop.handle();
        self.session
            .comp
            .supervise_wm(&handle, command, false, Some(build));
    }

    /// Plug in one more virtual output, at 60 Hz, and return its name.
    pub fn add_output(&mut self) -> String {
        self.add_output_at(REFRESH_MHZ)
    }

    /// Plug in one more virtual output that refreshes `refresh_mhz` times
    /// in 1000 seconds, and return its name.
    pub fn add_output_at(&mut self, refresh_mhz: i32) -> String {
        let name = format!("headless-{}", self.next_output);
        self.next_output += 1;
        self.session
            .comp
            .add_output(&name, OUTPUT_SIZE.into(), Transform::Normal, refresh_mhz);
        info!(output = %name, "output added");
        name
    }

    /// Unplug the output called `name`. Returns false when it does not
    /// exist.
    pub fn remove_output(&mut self, name: &str) -> bool {
        let removed = self.session.comp.remove_output(name);
        if removed {
            info!(output = %name, "output removed");
        }
        removed
    }

    /// Present a frame on the output called `name`, as its pacing timer
    /// in [`Headless::run`] does when it fires. Returns false when no
    /// output by that name is plugged in. Tests that turn the loop with
    /// [`Headless::dispatch`] present through this; a run paces each
    /// output on its own timer and never calls it.
    #[must_use]
    pub fn present_output(&self, name: &str) -> bool {
        let Some(held) = self
            .session
            .comp
            .outputs
            .iter()
            .find(|held| held.output.name() == name)
        else {
            return false;
        };
        let comp = &self.session.comp;
        present_output(comp, &held.output, comp.time_clock.mono())
    }

    /// The names of the outputs, in the order they were added.
    #[must_use]
    pub fn outputs(&self) -> Vec<String> {
        self.session
            .comp
            .outputs
            .iter()
            .map(|o| o.output.name())
            .collect()
    }

    /// The text snapshot of what the compositor holds: each output, then
    /// the windows on it, with their places and the keyboard focus. The
    /// format is `snapshot`'s, in this crate.
    #[must_use]
    pub fn snapshot(&self) -> String {
        crate::snapshot::snapshot(&self.session.comp)
    }

    /// How many client windows are mapped.
    #[must_use]
    pub fn windows(&self) -> usize {
        self.session.comp.mapped_windows()
    }

    /// Connect a client over one end of a socket pair.
    ///
    /// # Errors
    ///
    /// Fails when the display cannot take the connection.
    pub fn insert_client(&mut self, stream: UnixStream) -> Result<Client, HeadlessError> {
        self.session
            .display
            .handle()
            .insert_client(stream, Arc::new(ClientState::default()))
            .map_err(HeadlessError::Wayland)
    }

    /// Listen for control clients at `<runtime_dir>/wmonad/<display>.sock`,
    /// in place of any control socket this compositor had, and return the
    /// socket's path. [`Headless::dispatch`] serves the clients.
    ///
    /// # Errors
    ///
    /// Fails when `runtime_dir` is not absolute, when `display` cannot be
    /// part of a file name, or when the directory or the socket cannot be
    /// made.
    pub fn listen_control(
        &mut self,
        runtime_dir: &Path,
        display: &OsStr,
    ) -> Result<PathBuf, ControlError> {
        self.control = None;
        let socket = control::listen(&self.event_loop.handle(), runtime_dir, display)?;
        let path = socket.path().to_owned();
        self.control = Some(socket);
        Ok(path)
    }

    /// Pace each output at its own mode's period from now on, as
    /// [`Headless::run`] does: each refresh of an output presents a frame
    /// on it once the loop turns at or after it. Tests that turn the loop
    /// with [`Headless::dispatch`] call it to present as a run does.
    ///
    /// # Errors
    ///
    /// Fails when a timer cannot be armed on the event loop.
    pub fn pace(&mut self) -> Result<(), HeadlessError> {
        // One timer per output, at its own mode's period, so a fast
        // output does not pace a slower one at its own rate.
        let outputs: Vec<Output> = self
            .session
            .comp
            .outputs
            .iter()
            .map(|held| held.output.clone())
            .collect();
        pace_outputs(
            &self.event_loop.handle(),
            &self.clock,
            outputs,
            &Rc::new(|session: &mut Session, output: &Output, due: Duration| {
                present_output(&session.comp, output, due)
            }),
        )?;
        Ok(())
    }

    /// Handle every pending client request and send the replies, without
    /// waiting.
    ///
    /// # Errors
    ///
    /// Fails when reading from or writing to a client fails.
    pub fn dispatch(&mut self) -> Result<(), HeadlessError> {
        self.event_loop
            .dispatch(Some(Duration::ZERO), &mut self.session)
            .map_err(BackendError::EventLoop)?;
        self.session
            .dispatch_clients()
            .map_err(HeadlessError::Wayland)?;
        self.session.turn_ended();
        Ok(())
    }

    /// Press or release the key with this xkb keycode (the evdev code
    /// plus 8). Returns the reserved chord's action when the press is one;
    /// that key then never reaches a client.
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: Smithay's InputTime::now, which moves onto the compositor's clock with #56"
    )]
    pub fn key(&mut self, keycode: u32, pressed: bool) -> Option<ReservedAction> {
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        let comp = &mut self.session.comp;
        let action = comp.key(keycode.into(), state, InputTime::now());
        if let Some(action) = action {
            comp.act(action);
        }
        action
    }

    /// Move the pointer to `x`, `y` in the layout of the outputs, as the
    /// user moves it.
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: Smithay's InputTime::now, which moves onto the compositor's clock with #56"
    )]
    pub fn pointer_to(&mut self, x: f64, y: f64) {
        self.session
            .comp
            .pointer_moved((x, y).into(), InputTime::now());
    }

    /// Press or release the pointer button `button`, an evdev code such
    /// as `BTN_LEFT`'s 272.
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: Smithay's InputTime::now, which moves onto the compositor's clock with #56"
    )]
    pub fn button(&mut self, button: u32, pressed: bool) {
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        self.session
            .comp
            .pointer_button(button, state, InputTime::now());
    }

    /// Where the pointer is, in the layout of the outputs.
    #[must_use]
    pub fn pointer(&self) -> (f64, f64) {
        self.session
            .comp
            .seat
            .get_pointer()
            .map_or((0.0, 0.0), |pointer| {
                let at = pointer.current_location();
                (at.x, at.y)
            })
    }

    /// Act as the nested backend does when its window loses the host's
    /// focus: release every key the keyboard holds.
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: Smithay's InputTime::now, which moves onto the compositor's clock with #56"
    )]
    pub fn focus_lost(&mut self) {
        self.session.comp.release_held_keys(InputTime::now());
    }

    /// Send a frame for each output, as [`Headless::run`]'s timer does,
    /// so a test client hears its frame callbacks without a running
    /// loop.
    pub fn send_frames(&mut self) {
        let comp = &self.session.comp;
        for output in &comp.outputs {
            comp.send_frames(
                &output.output,
                Frame::Presented {
                    due: comp.time_clock.mono(),
                },
            );
        }
    }

    /// Serve the session that `wiring` names on a new Wayland socket and its
    /// control socket, run until the quit chord, a quit request or a
    /// session-ending signal from `signals`, and return. The setters above
    /// are for tests that turn the loop with [`Headless::dispatch`]; a run
    /// takes its logging and WM from `wiring` alone. Each output
    /// refreshes at its own mode's period, and on each refresh every
    /// client that asked for a frame callback gets one, as from a real
    /// output's repaint, so clients that wait for it before they draw
    /// again keep drawing, and every presentation feedback it asked
    /// for says the frame was presented.
    ///
    /// # Errors
    ///
    /// Fails when a socket cannot be created or the event loop fails.
    pub fn run(
        mut self,
        wiring: Wiring,
        signals: impl EventSource<Event = &'static str, Metadata = (), Ret = ()> + 'static,
    ) -> Result<(), HeadlessError> {
        let handle = self.event_loop.handle();
        let served = serve(
            &handle,
            &mut self.session,
            wiring,
            signals,
            false,
            HeadlessError::Wayland,
        )?;
        self.control = Some(served.control);
        self.pace()?;
        info!(socket = ?served.name, "headless compositor listening");
        serve::run(&mut self.event_loop, &mut self.session)?;
        Ok(())
    }
}

/// Pace each output on `clock` at its own mode's period, and return
/// one timer per output. A timer presents its output through
/// `present`, which returns whether it is still there; a timer whose
/// output is gone stops. Each timer presents only its own output,
/// so a fast output's timer never sends a frame callback to a
/// window on a slower one.
fn pace_outputs<D: 'static, P: Fn(&mut D, &Output, Duration) -> bool + 'static>(
    handle: &LoopHandle<'static, D>,
    clock: &Arc<dyn Clock>,
    outputs: Vec<Output>,
    present: &Rc<P>,
) -> Result<Vec<ClockTimer<D>>, BackendError> {
    let mut timers = Vec::new();
    for output in outputs {
        let pacing = output.clone();
        let present = Rc::clone(present);
        let mut next_due = clock.mono().saturating_add(output_period(&output));
        let timer = ClockTimer::new(handle, Arc::clone(clock), move |data, now| {
            if now < next_due {
                return Some(next_due);
            }
            // A loop that ran late presents the refresh it is in, not the
            // first it missed, so the frame's refresh count is now's.
            let period = output_period(&pacing);
            let slot = latest_slot(next_due, now, period);
            if !present(data, &pacing, slot) {
                return None;
            }
            next_due = next_slot(slot, now, period);
            Some(next_due)
        });
        if let Err(err) = timer.arm(next_due) {
            return Err(BackendError::EventLoop(err));
        }
        timers.push(timer);
    }
    Ok(timers)
}

/// The last refresh at or before `now` on the grid of `period`s that
/// `due` is on: `due` itself when the loop is on time or late by less
/// than a period. The caller passes a `now` at or after `due`. A zero
/// period has no grid: it gives `due` back.
const fn latest_slot(due: Duration, now: Duration, period: Duration) -> Duration {
    if period.is_zero() {
        return due;
    }
    let into = now.saturating_sub(due).as_nanos() % period.as_nanos();
    now.saturating_sub(Duration::from_nanos_u128(into))
}

/// The first refresh after `now` on the grid of `period`s that `due`
/// was on: one period after `due`, or later when the loop ran late, so a
/// stall skips the frames it missed, as a screen does, instead of
/// presenting them all at once.
/// The caller passes a `now` at or after `due`. A zero period has no
/// grid: it gives `due` back. Near `Duration::MAX`, where no later
/// refresh fits, it gives `MAX`.
fn next_slot(due: Duration, now: Duration, period: Duration) -> Duration {
    let next = due.saturating_add(period);
    if next > now || period.is_zero() {
        return next;
    }
    // `now` sits `past` into a period of the grid; the next refresh is
    // the rest of that period away, never more than one period.
    let past = now.saturating_sub(next).as_nanos() % period.as_nanos();
    let into = Duration::from_nanos_u128(past);
    now.saturating_add(period.saturating_sub(into))
}

/// Present a frame on `output` at its refresh due at `due` on the
/// compositor's clock, when it is still among `comp`'s outputs, and
/// return whether it was presented.
fn present_output(comp: &Comp, output: &Output, due: Duration) -> bool {
    if comp.outputs.iter().any(|held| held.output == *output) {
        comp.send_frames(output, Frame::Presented { due });
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;

    use smithay::output::{Mode, Output};
    use smithay::reexports::calloop::EventLoop;
    use smithay::utils::{Physical, Size, Transform};
    use test_assert::assert_len;

    use super::{Headless, next_slot, pace_outputs, present_output};
    use crate::clock::fake::FakeClock;
    use crate::protocols::output::{output_period, virtual_output};

    #[track_caller]
    fn turn(event_loop: &mut EventLoop<'static, ()>) {
        event_loop
            .dispatch(Some(Duration::ZERO), &mut ())
            .expect("dispatch");
    }

    /// Outputs added at each of `refreshes`, in order, named
    /// `headless-1` upward, cloned out of a compositor that made them.
    fn outputs_at(refreshes: &[i32]) -> Vec<Output> {
        let mut headless = Headless::new(0).expect("headless");
        for refresh in refreshes {
            headless.add_output_at(*refresh);
        }
        headless
            .session
            .comp
            .outputs
            .iter()
            .map(|held| held.output.clone())
            .collect()
    }

    /// An event loop pacing `refreshes` on a fake clock, through
    /// `present`, and the clock tests move.
    #[track_caller]
    fn paced(
        refreshes: &[i32],
        present: impl Fn(&mut (), &Output, Duration) -> bool + 'static,
    ) -> (
        EventLoop<'static, ()>,
        Vec<crate::wm::clock_timer::ClockTimer<()>>,
        FakeClock,
    ) {
        let clock = FakeClock::default();
        let clock_arc: Arc<dyn crate::clock::Clock> = Arc::new(clock.clone());
        let event_loop: EventLoop<'static, ()> = EventLoop::try_new().expect("make an event loop");
        let timers = pace_outputs(
            &event_loop.handle(),
            &clock_arc,
            outputs_at(refreshes),
            &Rc::new(present),
        )
        .expect("pace the outputs");
        (event_loop, timers, clock)
    }

    #[test]
    fn each_output_paces_at_its_own_mode() {
        let mut headless = Headless::new(0).expect("headless");
        headless.add_output_at(144_000);
        headless.add_output_at(60_000);
        let outputs = &headless.session.comp.outputs;
        assert_eq!(
            output_period(&outputs[0].output),
            Duration::from_nanos(6_944_444),
            "the 144 Hz output's period"
        );
        assert_eq!(
            output_period(&outputs[1].output),
            Duration::from_nanos(16_666_666),
            "the 60 Hz output's period"
        );
    }

    #[test]
    fn each_output_paces_at_its_own_mode_on_the_clock() {
        let counts: Rc<RefCell<BTreeMap<String, usize>>> = Rc::new(RefCell::new(BTreeMap::new()));
        let heard = Rc::clone(&counts);
        let (mut event_loop, timers, clock) = paced(&[144_000, 60_000], move |(), output, _due| {
            *heard.borrow_mut().entry(output.name()).or_insert(0) += 1;
            true
        });
        assert_len!("one timer per output", 2, &timers);
        turn(&mut event_loop);
        assert!(counts.borrow().is_empty(), "no period has passed");
        for _ in 0..65 {
            clock.advance(Duration::from_millis(1));
            turn(&mut event_loop);
        }
        {
            let counts = counts.borrow();
            assert_eq!(
                counts.get("headless-1").copied().unwrap_or(0),
                9,
                "the 144 Hz output presents at 6.944, 13.888, ..., 62.5 ms"
            );
            assert_eq!(
                counts.get("headless-2").copied().unwrap_or(0),
                3,
                "the 60 Hz output presents at 16.667, 33.333 and 50 ms"
            );
        }
        // Positive control: the next 60 Hz period is at 66.667 ms,
        // before the fast output's next at 69.444 ms.
        for _ in 0..2 {
            clock.advance(Duration::from_millis(1));
            turn(&mut event_loop);
        }
        let counts = counts.borrow();
        assert_eq!(counts.get("headless-1").copied().unwrap_or(0), 9);
        assert_eq!(counts.get("headless-2").copied().unwrap_or(0), 4);
    }

    /// One 60 Hz output paced on a fake clock, counting its frames.
    struct Counted {
        event_loop: EventLoop<'static, ()>,
        /// Kept so the pacing timer lives as long as the test.
        _timers: Vec<crate::wm::clock_timer::ClockTimer<()>>,
        clock: FakeClock,
        presents: Rc<Cell<usize>>,
    }

    fn counted_60_hz() -> Counted {
        let presents = Rc::new(Cell::new(0_usize));
        let heard = Rc::clone(&presents);
        let (event_loop, timers, clock) = paced(&[60_000], move |(), _, _due| {
            heard.set(heard.get() + 1);
            true
        });
        Counted {
            event_loop,
            _timers: timers,
            clock,
            presents,
        }
    }

    /// A refresh presented late gets its slot's due time, not the time
    /// the loop got to it, and the next on time gets the next slot's; after
    /// a stall of many refreshes, the frame gets the slot the stall ended
    /// in: the refresh count of the frame comes from the grid.
    #[test]
    fn a_late_refresh_is_presented_at_its_slot_on_the_grid() {
        let dues: Rc<RefCell<Vec<Duration>>> = Rc::new(RefCell::new(Vec::new()));
        let heard = Rc::clone(&dues);
        let (mut event_loop, _timers, clock) = paced(&[60_000], move |(), _, due| {
            heard.borrow_mut().push(due);
            true
        });
        // 10 ms past the first refresh at 16.667 ms, then the second on
        // time, then a stall of a second, then the next refresh on time.
        clock.advance(Duration::from_micros(26_667));
        turn(&mut event_loop);
        clock.advance(Duration::from_micros(6_667));
        turn(&mut event_loop);
        clock.advance(Duration::from_secs(1));
        turn(&mut event_loop);
        clock.advance(Duration::from_nanos(16_666_666));
        turn(&mut event_loop);
        assert_eq!(
            *dues.borrow(),
            [
                Duration::from_nanos(16_666_666),
                Duration::from_nanos(33_333_332),
                // The refresh the stall ended in, the 62nd: 1033.333 ms.
                Duration::from_nanos(1_033_333_292),
                Duration::from_nanos(1_049_999_958),
            ],
            "the slots' due times"
        );
    }

    #[test]
    fn the_next_slot_is_the_first_refresh_after_now_on_the_grid() {
        let ms = Duration::from_millis;
        let ns = Duration::from_nanos;
        for (due, now, period, next, case) in [
            (ms(10), ms(12), ms(10), ms(20), "on time: one period on"),
            (
                ms(10),
                ms(20),
                ms(10),
                ms(30),
                "exactly one period late: the next one",
            ),
            (
                ms(10),
                ms(45),
                ms(10),
                ms(50),
                "far behind: the first after now",
            ),
            (
                ms(13),
                ms(45),
                ms(10),
                ms(53),
                "a grid off the period's multiples",
            ),
            (
                Duration::ZERO,
                Duration::MAX,
                ms(10),
                Duration::MAX,
                "a clock at MAX",
            ),
            (
                Duration::MAX,
                Duration::MAX,
                ms(10),
                Duration::MAX,
                "a due time at MAX",
            ),
            (
                ns(0),
                ns(5_000_000_000),
                ns(1),
                ns(5_000_000_001),
                "past u32::MAX periods",
            ),
            (
                Duration::ZERO,
                Duration::from_hours(30_000_011),
                Duration::from_hours(12_000_007),
                Duration::from_hours(36_000_021),
                "a clock past u64::MAX nanoseconds into its period stays on the grid",
            ),
            (
                ms(10),
                ms(45),
                Duration::ZERO,
                ms(10),
                "no period: the due time",
            ),
        ] {
            assert_eq!(next_slot(due, now, period), next, "{case}");
        }
    }

    #[test]
    fn a_stall_presents_one_frame_and_skips_the_ones_it_missed() {
        let Counted {
            mut event_loop,
            _timers,
            clock,
            presents,
        } = counted_60_hz();
        clock.advance(Duration::from_secs(1));
        for _ in 0..100 {
            turn(&mut event_loop);
        }
        assert_eq!(
            presents.get(),
            1,
            "a second's stall presents one frame, not 60"
        );
        // Positive control: the next frame comes at the next refresh on
        // the output's grid, 61 periods of 16666666 ns (1016666626 ns),
        // and not before.
        clock.advance(Duration::from_nanos(16_666_625));
        turn(&mut event_loop);
        assert_eq!(presents.get(), 1, "not before the next refresh");
        clock.advance(Duration::from_nanos(1));
        turn(&mut event_loop);
        assert_eq!(presents.get(), 2, "at the next refresh");
    }

    #[test]
    fn an_output_presents_at_its_due_time_and_not_before() {
        let Counted {
            mut event_loop,
            _timers,
            clock,
            presents,
        } = counted_60_hz();
        clock.advance(Duration::from_nanos(16_666_665));
        turn(&mut event_loop);
        assert_eq!(
            presents.get(),
            0,
            "a nanosecond before its period, no frame"
        );
        clock.advance(Duration::from_nanos(1));
        turn(&mut event_loop);
        assert_eq!(
            presents.get(),
            1,
            "at its period to the nanosecond, one frame"
        );
    }

    #[test]
    fn a_pacing_timer_stops_when_its_output_is_gone() {
        let still_there = Rc::new(Cell::new(true));
        let presented = Rc::new(Cell::new(0_usize));
        let hearing = Rc::clone(&still_there);
        let counting = Rc::clone(&presented);
        let (mut event_loop, timers, clock) = paced(&[144_000], move |(), _, _due| {
            if hearing.get() {
                counting.set(counting.get() + 1);
                true
            } else {
                false
            }
        });
        assert_len!("one timer for one output", 1, &timers);
        for _ in 0..20 {
            clock.advance(Duration::from_millis(1));
            turn(&mut event_loop);
        }
        assert_eq!(
            presented.get(),
            2,
            "the output presents at 6.944 and 13.888 ms while it is there"
        );
        still_there.set(false);
        for _ in 0..20 {
            clock.advance(Duration::from_millis(1));
            turn(&mut event_loop);
        }
        assert_eq!(presented.get(), 2, "a gone output presents no more");
    }

    #[test]
    fn present_output_only_presents_an_output_still_there() {
        let mut headless = Headless::new(0).expect("headless");
        headless.add_output_at(144_000);
        headless.add_output_at(60_000);
        let outputs: Vec<Output> = headless
            .session
            .comp
            .outputs
            .iter()
            .map(|held| held.output.clone())
            .collect();
        assert!(
            present_output(&headless.session.comp, &outputs[0], Duration::ZERO),
            "a present output presents"
        );
        assert!(
            present_output(&headless.session.comp, &outputs[1], Duration::ZERO),
            "the second output presents"
        );
        assert!(headless.remove_output("headless-1"));
        assert!(
            !present_output(&headless.session.comp, &outputs[0], Duration::ZERO),
            "a removed output does not present"
        );
        assert!(
            present_output(&headless.session.comp, &outputs[1], Duration::ZERO),
            "the other output still presents"
        );
    }

    #[test]
    fn present_output_tells_same_named_outputs_apart() {
        let mut headless = Headless::new(0).expect("headless");
        let first = headless.session.comp.add_output(
            "headless-1",
            Size::<i32, Physical>::from((1920, 1080)),
            Transform::Normal,
            144_000,
        );
        let second = headless.session.comp.add_output(
            "headless-1",
            Size::<i32, Physical>::from((1920, 1080)),
            Transform::Normal,
            60_000,
        );
        assert!(present_output(
            &headless.session.comp,
            &first,
            Duration::ZERO
        ));
        assert!(present_output(
            &headless.session.comp,
            &second,
            Duration::ZERO
        ));
        assert!(headless.remove_output("headless-1"));
        assert!(
            !present_output(&headless.session.comp, &first, Duration::ZERO),
            "the removed output does not present, though another shares its name"
        );
        assert!(
            present_output(&headless.session.comp, &second, Duration::ZERO),
            "the output still there presents"
        );
    }

    #[test]
    fn an_output_with_no_usable_rate_paces_at_a_made_up_rate() {
        let mut headless = Headless::new(0).expect("headless");
        headless.add_output_at(144_000);
        let output = headless.session.comp.outputs[0].output.clone();
        for bad in [0, -120_000] {
            output.change_current_state(
                Some(Mode {
                    size: Size::<i32, Physical>::from((1920, 1080)),
                    refresh: bad,
                }),
                None,
                None,
                None,
            );
            assert_eq!(
                output_period(&output),
                Duration::from_nanos(16_666_666),
                "a mode at {bad} mHz paces at a made-up rate"
            );
        }
    }

    #[test]
    fn an_output_with_no_mode_paces_at_a_made_up_rate() {
        let bare = virtual_output("bare");
        assert_eq!(
            output_period(&bare),
            Duration::from_nanos(16_666_666),
            "an output with no mode paces at a made-up rate"
        );
    }
}
