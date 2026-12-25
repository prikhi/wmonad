//! The compositor's link to its WM (`docs/architecture.md`, section 4.1):
//! the ids of its windows, the events the WM hears, and the commands it
//! sends back.
//!
//! A window gets its id at its first commit, when the client has set its
//! title and app id, and keeps it for the session; no other window ever
//! gets that id. A WM that joins first hears every output and window as
//! connected and opened, so a restarted WM starts from the whole picture.
//! Its commands apply together, in the `manage` span of their cycle.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use smithay::desktop::Window;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use tracing::level_filters::LevelFilter;
use tracing::{debug, info, info_span, warn};
use wmonad_proto::generated::log::LogBatch;
use wmonad_proto::generated::outputs::{Connected, Rect};
use wmonad_proto::generated::session::{Command, Event, SessionStartFacts};
use wmonad_proto::generated::windows::{Changed, Closed, Opened, Props};

use super::WmOutput;
use super::cycle::CycleCounter;
use super::exchange::Agreed;
use super::hello::ours;
use super::log;
use super::rebuild::Rebuild;
use super::session::{SessionReport, WmSession};
use super::start::StartTimes;
use super::supervisor::{
    RestartPolicy, Restarter, Supervised, SupervisorSettings, WmCommand, WmStop, random_seed,
    supervise,
};
use super::tap::{Tap, TapSlot};
use crate::chords::BusyPolicy;
use crate::held::toplevel_names;
use crate::log::{Clock, Due, FloodGuard, FloodPolicy, Process, ResetCause, SystemClock};
use crate::state::{Comp, Session};

/// The notice a log follower with a filter gets when the WM's filter is
/// lowered for a flood.
pub(crate) const LOWERED_NOTE: &str = "the WM's log flooded, so the WM makes no records above info for a while; those this filter asks for come back once the flood guard's window ends";

/// The notice a log follower with a filter gets when the lowering ends.
pub(crate) const RESTORED_NOTE: &str =
    "the flood guard's window ended: the WM makes the records this filter asks for again";

/// The WM's session, if one is joined, and the windows it knows by id.
pub(crate) struct WmLink {
    session: Option<WmSession<Session>>,
    /// Ends the joined WM, when the supervisor started it.
    stop: Option<WmStop>,
    /// A supervisor keeps a WM running, so one is due whenever none is
    /// joined. False before a supervisor starts and once it gives up.
    supervising: bool,
    /// Restarts the supervised WM, once a supervisor runs.
    restarter: Option<Restarter<Session>>,
    /// Whether a restart ends the WM or waits for the next one to join.
    restarting: bool,
    /// Rebuilds the config before a restart, when the compositor was
    /// given the program that builds it.
    rebuild: Option<Rebuild<Session>>,
    /// Hears every byte between the compositor and its WMs.
    pub(crate) tap: Rc<TapSlot>,
    /// Numbers the cycles of every WM that joins, so a cycle's number is
    /// unique in the compositor's session.
    cycles: CycleCounter,
    /// Every open window that has an id, by its id.
    windows: BTreeMap<u64, Window>,
    /// The id the next window gets.
    next: u64,
    /// The joined WM's flood guard, and what runs it.
    flood: Option<Flood>,
    /// What the flood guard of each WM that joins keeps to.
    pub(crate) flood_policy: FloodPolicy,
    /// What the last log filter sent to a WM was.
    sent: SentFilter,
}

/// The last log filter sent to a WM, as the WM's batches and the flood
/// guard read it.
#[derive(Debug, Default)]
struct SentFilter {
    /// Its generation. Each filter sent gets the next, so a batch names
    /// the filter it was made under.
    generation: u64,
    /// The last generation sent while a log follower's filter raised the
    /// effective filter above the session's, or 0. A batch of a later
    /// generation holds only records the session's filter let through.
    raised: u64,
    /// Whether it was lowered for a flood, as the log followers with
    /// filters were last told.
    lowered: bool,
    /// Whether the effective filter, as last sent, lets a target of the WM
    /// log above `info`, so that lowering it would change what the WM is
    /// sent. Kept with each send, since each change to the live filter
    /// (the control socket's `log-level`), each follower's filter and each
    /// join sends one, and read for each batch.
    lowerable: bool,
}

impl Default for WmLink {
    fn default() -> Self {
        Self {
            session: None,
            stop: None,
            supervising: false,
            restarter: None,
            restarting: false,
            rebuild: None,
            tap: TapSlot::new(),
            cycles: CycleCounter::default(),
            windows: BTreeMap::new(),
            next: 1,
            flood: None,
            flood_policy: FloodPolicy::default(),
            sent: SentFilter::default(),
        }
    }
}

/// A joined WM's flood guard, the clock its session runs on, and the timer
/// that ends a lowering. Dropping it stops the timer.
struct Flood {
    guard: FloodGuard,
    clock: Box<dyn Clock>,
    handle: LoopHandle<'static, Session>,
    timer: Option<RegistrationToken>,
}

impl Flood {
    /// Stop the timer that would end a lowering, if one runs.
    fn stop_timer(&mut self) {
        if let Some(timer) = self.timer.take() {
            self.handle.remove(timer);
        }
    }
}

impl Drop for Flood {
    fn drop(&mut self) {
        self.stop_timer();
    }
}

impl Drop for WmLink {
    /// The session ends: a build of the config that still runs ends too.
    fn drop(&mut self) {
        if let Some(rebuild) = &self.rebuild {
            rebuild.end();
        }
    }
}

impl WmLink {
    /// Tell the WM, if one is joined and its agreed version has the
    /// event: a reader refuses an event its schema lacks.
    fn push(&self, event: Event) {
        if let Some(session) = &self.session {
            if event.since() > session.ack().minor {
                debug!(
                    since = event.since(),
                    agreed = session.ack().minor,
                    "the WM's protocol version has no such event; it is not told"
                );
                return;
            }
            session.push(event);
        }
    }

    /// Whether `window` has an id.
    fn has(&self, window: &Window) -> bool {
        self.windows.values().any(|known| known == window)
    }

    /// Whether the compositor gave out the window id `id`: ids go out in
    /// order from 1 and never come back, so one from 1 up to the next is a
    /// window that opened, whether or not it is open now.
    const fn gave_out(&self, id: u64) -> bool {
        id >= 1 && id < self.next
    }
}

impl Comp {
    /// Give a window its id at its first commit, and tell the WM it opened.
    pub(crate) fn window_committed(&mut self, window: &Window) {
        if self.wm.has(window) {
            return;
        }
        let id = self.wm.next;
        self.wm.next += 1;
        self.wm.windows.insert(id, window.clone());
        let _window = info_span!("window", win = id).entered();
        debug!("a window has its id");
        self.wm.push(opened(id, window));
    }

    /// Tell the WM that a toplevel's title or app id changed, once its
    /// window has an id; before that, its opening carries them.
    pub(crate) fn toplevel_renamed(&self, surface: &WlSurface) {
        let renamed = self
            .wm
            .windows
            .iter()
            .find(|(_, window)| window.toplevel().is_some_and(|t| t.wl_surface() == surface))
            .map(|(id, window)| (*id, props_of(window)));
        if let Some((id, props)) = renamed {
            let _window = info_span!("window", win = id).entered();
            debug!("a window's title or app id changed");
            self.wm
                .push(Event::WindowChanged(Changed { window: id, props }));
        }
    }

    /// Forget a destroyed toplevel's window, and tell the WM it closed.
    pub(crate) fn toplevel_gone(&mut self, surface: &WlSurface) {
        let gone = self
            .wm
            .windows
            .iter()
            .find(|(_, window)| window.toplevel().is_some_and(|t| t.wl_surface() == surface))
            .map(|(id, _)| *id);
        if let Some(id) = gone {
            self.wm.windows.remove(&id);
            let _window = info_span!("window", win = id).entered();
            debug!("a window closed");
            self.wm.push(Event::WindowClosed(Closed { window: id }));
        }
    }

    /// Whether nothing the WM decides is pending: no rebuild runs, no
    /// restart waits for its WM, and the joined WM answered every cycle
    /// and no event waits for the next, or no WM is joined and none is
    /// due.
    pub(crate) fn settled(&self) -> bool {
        !self.wm.restarting
            && !self.wm.rebuild.as_ref().is_some_and(Rebuild::building)
            && self
                .wm
                .session
                .as_ref()
                .map_or(!self.wm.supervising, WmSession::settled)
    }

    /// The session of the joined WM, if one is joined.
    pub(crate) const fn joined_wm(&self) -> Option<&WmSession<Session>> {
        self.wm.session.as_ref()
    }

    /// Tell the WM an output connected or changed its rectangle.
    pub(crate) fn output_placed(&self, name: &str) {
        if let Some(event) = self.connected(name) {
            self.wm.push(event);
        }
    }

    /// The output called `name` as an event, while it is in the space.
    fn connected(&self, name: &str) -> Option<Event> {
        let output = self.outputs.iter().find(|o| o.output.name() == name)?;
        let geometry = self.space.output_geometry(&output.output)?;
        Some(Event::OutputConnected(Connected {
            output: name.to_owned(),
            rect: Rect {
                x: geometry.loc.x,
                y: geometry.loc.y,
                width: u32::try_from(geometry.size.w).unwrap_or(0),
                height: u32::try_from(geometry.size.h).unwrap_or(0),
            },
        }))
    }

    /// Run the manage cycle with a WM that joined on `agreed`: first every
    /// output and window, then each change as it comes. A WM that was
    /// joined before is closed, and nothing of its session applies from
    /// then on. `clock` gives each cycle its `now`, on
    /// the clock the WM's session start came from, and times the WM's flood
    /// guard.
    pub(crate) fn join_wm(
        &mut self,
        handle: &LoopHandle<'static, Session>,
        agreed: Agreed,
        clock: impl Clock + Clone,
        stop: Option<WmStop>,
    ) {
        let open = WmSession::open(
            handle,
            agreed,
            clock.clone(),
            Rc::<TapSlot>::clone(&self.wm.tap),
            self.wm.cycles.clone(),
            |report, session: &mut Session| match report {
                SessionReport::Commands { seq, commands } => session.comp.apply(seq, commands),
                SessionReport::Log(batch) => session.comp.merge_wm_log(batch),
                // A WM whose session ended is ended too, so one that
                // ignores its socket's end still exits, and the
                // supervisor starts it again.
                SessionReport::Ended(_) => {
                    session.comp.wm.session = None;
                    session.comp.wm.flood = None;
                    if let Some(ended) = session.comp.wm.stop.take() {
                        ended.stop();
                    }
                }
            },
        );
        let session = match open {
            Ok(session) => session,
            Err(err) => {
                warn!(%err, "the WM's session could not open; ending the WM");
                if let Some(unused) = stop {
                    unused.stop();
                }
                return;
            }
        };
        self.wm.restarting = false;
        if let Some(old) = self.wm.session.replace(session) {
            info!("a new WM joined; the session of the one before ends");
            old.close();
        }
        // A WM that joins starts on the live filter, with a guard of its own.
        self.wm.flood = Some(Flood {
            guard: FloodGuard::new(self.wm.flood_policy),
            clock: Box::new(clock),
            handle: handle.clone(),
            timer: None,
        });
        // Ahead of the first cycle, so the WM logs under it from the start.
        self.send_wm_log_filter();
        if let Some(old) = std::mem::replace(&mut self.wm.stop, stop) {
            old.stop();
        }
        let names: Vec<String> = self.outputs.iter().map(|o| o.output.name()).collect();
        for name in names {
            self.output_placed(&name);
        }
        for (id, window) in &self.wm.windows {
            self.wm.push(opened(*id, window));
        }
    }

    /// Send the joined WM the effective log filter, the session's with the
    /// log followers', if there are both, lowered to `info` while its flood
    /// guard says so, as the next generation.
    pub(crate) fn send_wm_log_filter(&mut self) {
        let (Some(_), Some(filter)) = (&self.wm.session, &self.log_filter) else {
            return;
        };
        let live = filter.effective();
        let raised = live != filter.current();
        self.wm.sent.lowerable = log::wm_above(&live, LevelFilter::INFO);
        let lowered = self.wm.flood.as_ref().is_some_and(|f| f.guard.lowered());
        let directives = if lowered {
            live.at_most(LevelFilter::INFO)
        } else {
            live
        };
        self.wm.sent.generation += 1;
        if raised {
            self.wm.sent.raised = self.wm.sent.generation;
        }
        if lowered != self.wm.sent.lowered {
            self.wm.sent.lowered = lowered;
            // A follower's filter may keep the flood guard's own records
            // from it, so it hears of the lowering this way.
            if let Some(hub) = &self.log_hub {
                hub.notify_filtered(if lowered { LOWERED_NOTE } else { RESTORED_NOTE });
            }
        }
        if let Some(session) = &self.wm.session {
            session.send_log_filter(&log::filter_set(self.wm.sent.generation, &directives));
        }
    }

    /// Whether the joined WM was last sent a filter lowered for a flood.
    pub(crate) const fn wm_log_lowered(&self) -> bool {
        self.wm.sent.lowered
    }

    /// Start the joined WM's flood guard over, as after a change to the live
    /// filter. The caller sends the WM the filter.
    pub(crate) fn reset_flood(&mut self) {
        if let Some(flood) = &mut self.wm.flood {
            flood.stop_timer();
            flood.guard.reset(ResetCause::LogLevel);
        }
    }

    /// Count a batch's `records` against the WM's flood guard, and send it
    /// the lowered filter when they flood, with a timer to end the lowering.
    fn watch_flood(&mut self, records: u64) {
        // A flood at `info` or quieter is of records the lowering could
        // not stop: the WM's queue and its drop warning handle it.
        if !self.wm.sent.lowerable {
            return;
        }
        let Some(flood) = &mut self.wm.flood else {
            return;
        };
        let Some(window) = flood.guard.records(flood.clock.mono(), records) else {
            return;
        };
        let timer = flood.handle.insert_source(
            Timer::from_duration(window),
            |_, (), session: &mut Session| session.comp.flood_due(),
        );
        match timer {
            Ok(timer) => flood.timer = Some(timer),
            Err(err) => {
                // Without its timer the lowering would never end.
                warn!(%err, "the flood guard's timer could not start; the WM keeps the live filter");
                flood.guard.reset(ResetCause::NoTimer);
                return;
            }
        }
        self.send_wm_log_filter();
    }

    /// The flood guard's timer fired: end the lowering if its window has
    /// passed, or wait for the rest of it.
    fn flood_due(&mut self) -> TimeoutAction {
        let Some(flood) = &mut self.wm.flood else {
            return TimeoutAction::Drop;
        };
        match flood.guard.due(flood.clock.mono()) {
            Due::Wait(rest) => TimeoutAction::ToDuration(rest),
            Due::Live => {
                flood.timer = None;
                TimeoutAction::Drop
            }
            Due::Restored => {
                flood.timer = None;
                self.send_wm_log_filter();
                TimeoutAction::Drop
            }
        }
    }

    /// Merge the WM's log records into the hub, followed by a warning for
    /// the records it dropped and one for targets it may not use, and count
    /// them all, dropped ones too, against the WM's flood guard.
    fn merge_wm_log(&mut self, batch: LogBatch) {
        let made = u64::try_from(batch.records.len())
            .unwrap_or(u64::MAX)
            .saturating_add(batch.dropped);
        self.merge_wm_records(batch);
        self.watch_flood(made);
    }

    /// Merge the WM's log records into the hub, then the compositor's
    /// warnings about them. Without a hub, as in tests, the records are
    /// dropped and the warnings logged. Only a batch made under a filter
    /// that a log follower raised is judged by the session's filter: the
    /// WM made any other under the session's own.
    fn merge_wm_records(&self, batch: LogBatch) {
        let judged = batch.filter_generation <= self.wm.sent.raised;
        let dropped = batch.dropped;
        let (drafts, bad) = log::drafts(batch);
        let warnings = log::warnings(dropped, bad);
        let Some(hub) = &self.log_hub else {
            debug!(
                records = drafts.len(),
                "dropped the WM's log records: this compositor keeps no log hub"
            );
            for warning in warnings {
                warn!(fields = ?warning.fields, "{}", warning.message);
            }
            return;
        };
        for draft in drafts {
            if judged {
                hub.record(Process::Wm, draft);
            } else {
                hub.record_kept(Process::Wm, draft);
            }
        }
        for warning in warnings {
            hub.record_kept(Process::Comp, warning);
        }
    }

    /// Apply one cycle's commands together.
    fn apply(&mut self, seq: u64, commands: Vec<Command>) {
        let _cycle = info_span!("manage", event = seq).entered();
        for command in commands {
            let _window = info_span!("window", win = command_window(&command)).entered();
            match command {
                Command::SetGeometry(set) => {
                    let Some(window) = self.wm.windows.get(&set.window).cloned() else {
                        if self.wm.gave_out(set.window) {
                            debug!("the WM placed a window that closed before its answer");
                        } else {
                            warn!("the WM placed a window the compositor never had");
                        }
                        continue;
                    };
                    if let Some(toplevel) = window.toplevel() {
                        let width = i32::try_from(set.rect.width).unwrap_or(i32::MAX);
                        let height = i32::try_from(set.rect.height).unwrap_or(i32::MAX);
                        toplevel
                            .with_pending_state(|state| state.size = Some((width, height).into()));
                        toplevel.send_pending_configure();
                    }
                    // The window keeps its place in the stack: only `Raise`
                    // changes that.
                    self.space
                        .relocate_element(&window, (set.rect.x, set.rect.y));
                }
                Command::Raise(raise) => {
                    if let Some(window) = self.wm.windows.get(&raise.window).cloned() {
                        // Raising does not activate: the keyboard focus does.
                        self.space.raise_element(&window, false);
                    } else if self.wm.gave_out(raise.window) {
                        debug!("the WM raised a window that closed before its answer");
                    } else {
                        warn!("the WM raised a window the compositor never had");
                    }
                }
                // The compositor draws no border yet (#58).
                Command::SetBorder(border) => {
                    debug!(
                        shown = border.shown,
                        "drew no border: the compositor draws none yet"
                    );
                }
            }
        }
    }
}

/// The window a command is about.
const fn command_window(command: &Command) -> u64 {
    match command {
        Command::SetGeometry(set) => set.window,
        Command::Raise(raise) => raise.window,
        Command::SetBorder(border) => border.window,
    }
}

/// A window's opening, for the WM.
fn opened(id: u64, window: &Window) -> Event {
    Event::WindowOpened(Opened {
        window: id,
        props: props_of(window),
    })
}

/// What a window's program says about it now.
fn props_of(window: &Window) -> Props {
    let (app_id, title) = toplevel_names(window);
    Props {
        title: title.unwrap_or_default(),
        app_id: app_id.unwrap_or_default(),
        x11: None,
    }
}

impl Comp {
    /// Keep the WM `command` runs supervised on the event loop, and run the
    /// manage cycle with each WM of it that joins (`docs/architecture.md`,
    /// section 2.4). `nested` says whether the session runs in a window on
    /// another one. The tap hears every byte, and each WM's stdout and
    /// stderr join the log hub when the compositor has one and a live
    /// filter. One clock times the session starts and the cycles. With
    /// `build`, the front door, a restart first rebuilds the config with
    /// its `build --json` and starts the WM that built.
    pub(crate) fn supervise_wm(
        &mut self,
        handle: &LoopHandle<'static, Session>,
        command: WmCommand,
        nested: bool,
        build: Option<PathBuf>,
    ) {
        let tap: Rc<dyn Tap> = Rc::<TapSlot>::clone(&self.wm.tap);
        let output = WmOutput::of(self.log_hub.as_ref(), self.log_filter.as_ref());
        self.wm.supervising = true;
        let clock = SystemClock::new();
        let joining = handle.clone();
        let times = StartTimes::default();
        let restarter = supervise(
            handle,
            vec![command],
            SupervisorSettings {
                times,
                restarts: RestartPolicy::default(),
                ours: ours(),
                facts: SessionStartFacts {
                    nested,
                    xwayland: false,
                },
                tap,
                output,
            },
            clock,
            random_seed,
            move |report, session: &mut Session| match report {
                Supervised::Joined(joined) => {
                    session
                        .comp
                        .join_wm(&joining, joined.agreed, clock, Some(joined.stop));
                }
                // The supervisor logs the end of the chain. No WM is due
                // after it.
                Supervised::GaveUp => {
                    session.comp.wm.supervising = false;
                    session.comp.wm.restarting = false;
                }
            },
        );
        self.wm.rebuild = build.map(|program| {
            let restarts = restarter.clone();
            Rebuild::new(
                handle,
                program,
                times.kill_grace,
                move |wm, session: &mut Session| {
                    session.comp.wm.supervising = true;
                    session.comp.wm.restarting = true;
                    restarts.restart(Some(wm));
                },
            )
        });
        self.wm.restarter = Some(restarter);
    }

    /// Restart the WM, as the restart chord asks: rebuild the config first
    /// when the compositor can, with `busy` saying what to do while a
    /// build runs, or else start the same WM again.
    pub(crate) fn restart_wm(&mut self, busy: BusyPolicy) {
        if let Some(rebuild) = &self.wm.rebuild {
            rebuild.request(busy);
        } else if let Some(restarter) = &self.wm.restarter {
            info!("restarting the WM; the compositor has no program that rebuilds the config");
            self.wm.supervising = true;
            self.wm.restarting = true;
            restarter.restart(None);
        } else {
            info!("restart chord pressed; no WM is supervised");
        }
    }
}
