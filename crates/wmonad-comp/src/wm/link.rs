//! The compositor's link to its WM (`docs/architecture.md`, section 4.1):
//! the joined WM's session and its supervision, and the events the WM
//! hears about the compositor's windows and outputs.
//!
//! A WM that joins first hears every output and window as connected and
//! opened, so a restarted WM starts from the whole picture. Its commands
//! apply together (`crate::apply`), and its logging goes through
//! [`super::log_relay`].

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use smithay::reexports::calloop::LoopHandle;
use tracing::{debug, error, info, info_span, warn};
use wmonad_proto::generated::input::{Clicked, Entered, OutputClicked, OutputEntered, Point};
use wmonad_proto::generated::outputs::{Connected, Rect};
use wmonad_proto::generated::session::{Event, SessionStartFacts};
use wmonad_proto::generated::windows::{Changed, Closed, Opened, Props};

use super::WmOutput;
use super::clock_timer::ClockTimer;
use super::cycle::CycleCounter;
use super::deadline::Deadlines;
use super::ending::{Facts, Verdict, verdict};
use super::exchange::Agreed;
use super::hello::{mismatch_of, ours};
use super::log_relay::LogRelay;
use super::rebuild::{
    BuildEnd, Rebuild, failed_diagnostics, failed_from_line, read_log, read_report,
};
use super::recorder::{Budgets, Recorder};
use super::saved::SavedState;
use super::session::{Carried, SessionEnd, SessionReport, WmSession};
use super::start::StartTimes;
use super::supervisor::{
    RestartPolicy, Restarter, Supervised, SupervisorSettings, WmCommand, WmStop, random_seed,
    supervise,
};
use super::tap::{Tap, TapSlot};
use crate::chords::BusyPolicy;
use crate::clock::Clock;
use crate::diag::BuildAt;
use crate::held::WindowNames;
use crate::state::{Comp, Session};

/// The WM's session, if one is joined, and what keeps a WM running.
pub(crate) struct WmLink {
    pub(super) session: Option<WmSession<Session>>,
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
    /// The flight recorder the tap fills, on from the session's start.
    pub(crate) recorder: Rc<Recorder>,
    /// The compositor's clock. It times the recorder's entries and the
    /// supervised WMs' session starts, grace periods and cycles. So a
    /// trace's times read against the cycles' `now`.
    clock: Arc<dyn Clock>,
    /// Numbers the cycles of every WM that joins, so a cycle's number is
    /// unique in the compositor's session.
    cycles: CycleCounter,
    /// The newest state a WM saved, which the next WM gets in its first
    /// cycle.
    saved: SavedState,
    /// The WM's log filter, flood guard and records.
    pub(crate) log: LogRelay,
    /// The deadlines of each WM's manage cycles.
    pub(crate) deadlines: Deadlines,
    /// When the supervisor counts a WM's failures as one too many.
    pub(crate) restarts: RestartPolicy,
    /// What happened to the supervised WM that joined last, which decides
    /// the one diagnostic its end raises, if any.
    ending: Option<Ending>,
    /// The number the next joined WM's record takes, so the wait of one
    /// WM never acts on the next.
    next_ending: u64,
    /// How long a joined WM whose connection closed or failed has to exit
    /// by itself before the compositor stops it: the start times'
    /// `kill_grace`, how long an ended WM gets to exit.
    exit_wait: Duration,
}

/// One supervised WM's end, while it is told: what happened to it, whether
/// that decided its end, how to stop it and the wait after its connection
/// closed.
struct Ending {
    /// Which joined WM this is.
    id: u64,
    /// What happened to it.
    facts: Facts,
    /// Whether its end is decided: then nothing more it does raises a
    /// diagnostic or stops it.
    decided: bool,
    /// Ends the WM: SIGTERM, then SIGKILL after the kill grace.
    stop: Option<WmStop>,
    /// The wait after its connection closed, if one runs.
    wait: Option<ClockTimer<Session>>,
}

impl WmLink {
    /// A link with no WM joined, timing its recorder and its supervised
    /// WMs on `clock`, the compositor's one clock.
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        let recorder = Rc::new(Recorder::new(Budgets::default(), Arc::clone(&clock)));
        let tap = TapSlot::new(Rc::<Recorder>::clone(&recorder));
        Self {
            session: None,
            supervising: false,
            restarter: None,
            restarting: false,
            rebuild: None,
            tap,
            recorder,
            clock,
            cycles: CycleCounter::default(),
            saved: SavedState::default(),
            log: LogRelay::default(),
            deadlines: Deadlines::default(),
            restarts: RestartPolicy::default(),
            ending: None,
            next_ending: 0,
            exit_wait: StartTimes::default().kill_grace,
        }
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
    /// The joined WM's session, if a WM is joined, to look at its
    /// deadlines from a turn of the event loop.
    pub(crate) fn joined_session(&self) -> Option<WmSession<Session>> {
        self.session.clone()
    }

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

    /// Keep where the pointer is now, for the joined WM's next cycle.
    pub(crate) fn pointer_at(&self, point: Point) {
        if let Some(session) = &self.session {
            session.pointer_at(point);
        }
    }
}

impl Comp {
    /// Tell the WM that the window `id`, which just got its id at its first
    /// commit, opened with `names`.
    pub(crate) fn window_opened(&self, id: u64, names: WindowNames) {
        let _window = info_span!("window", win = id).entered();
        debug!("a window has its id");
        self.wm.push(opened(id, names));
    }

    /// Tell the WM that the window `id`'s title or app id changed.
    pub(crate) fn window_renamed(&self, id: u64, names: WindowNames) {
        let _window = info_span!("window", win = id).entered();
        debug!("a window's title or app id changed");
        self.wm.push(Event::WindowChanged(Changed {
            window: id,
            props: props_of(names),
        }));
    }

    /// Tell the WM that the user moved the pointer into the window `id`.
    pub(crate) fn pointer_entered(&self, id: u64) {
        let _window = info_span!("window", win = id).entered();
        debug!("the pointer entered a window");
        self.wm.push(Event::PointerEntered(Entered { window: id }));
    }

    /// Tell the WM that the user pressed a pointer button on the window
    /// `id`.
    pub(crate) fn pointer_clicked(&self, id: u64) {
        let _window = info_span!("window", win = id).entered();
        debug!("a window was clicked");
        self.wm.push(Event::PointerClicked(Clicked { window: id }));
    }

    /// Tell the WM that the user moved the pointer onto the empty part of
    /// the output called `name`: a part where no window is.
    pub(crate) fn pointer_entered_output(&self, name: &str) {
        debug!(output = name, "the pointer entered an output's empty part");
        self.wm.push(Event::PointerEnteredOutput(OutputEntered {
            output: name.to_owned(),
        }));
    }

    /// Tell the WM that the user pressed a pointer button on the empty part
    /// of the output called `name`.
    pub(crate) fn pointer_clicked_output(&self, name: &str) {
        debug!(output = name, "an output's empty part was clicked");
        self.wm.push(Event::PointerClickedOutput(OutputClicked {
            output: name.to_owned(),
        }));
    }

    /// Tell the WM that the window `id` closed.
    pub(crate) fn window_closed(&self, id: u64) {
        let _window = info_span!("window", win = id).entered();
        debug!("a window closed");
        self.wm.push(Event::WindowClosed(Closed { window: id }));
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
        let geometry = self.output_place(name)?;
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
    /// then on. Each cycle's `now` and the WM's flood guard read the
    /// compositor's one clock.
    pub(crate) fn join_wm(
        &mut self,
        handle: &LoopHandle<'static, Session>,
        agreed: Agreed,
        stop: Option<WmStop>,
    ) {
        let clock = Arc::clone(&self.wm.clock);
        let waiting = handle.clone();
        self.begin_ending(stop);
        let open = WmSession::open(
            handle,
            agreed,
            Arc::clone(&clock),
            Rc::<TapSlot>::clone(&self.wm.tap),
            Carried {
                cycles: self.wm.cycles.clone(),
                saved: self.wm.saved.clone(),
                deadlines: self.wm.deadlines,
            },
            move |report, session: &mut Session| match report {
                SessionReport::Commands { seq, commands } => session.comp.apply(seq, commands),
                SessionReport::Log(batch) => session.comp.merge_wm_log(batch),
                // A WM whose session ended is ended too, so one that
                // ignores its socket's end still exits, and the
                // supervisor starts it again. A fault the compositor saw
                // stops it now. A WM that dies closes its socket too, so
                // one whose socket closed or failed is waited on first.
                SessionReport::Ended(why) => {
                    session.comp.wm.session = None;
                    session.comp.wm.log.ended();
                    if matches!(why, SessionEnd::Closed | SessionEnd::Io(_)) {
                        session.comp.connection_ended(&waiting, why.for_user());
                    } else {
                        let saw = why.for_user();
                        session.comp.end_with(|facts| facts.fault = Some(saw));
                    }
                }
            },
        );
        let session = match open {
            Ok(session) => session,
            Err(err) => {
                warn!(%err, "the WM's session could not open; ending the WM");
                self.end_with(|facts| {
                    facts.fault = Some("the compositor could not open the WM's session".to_owned());
                });
                return;
            }
        };
        self.wm.restarting = false;
        self.focusing.wm_joined();
        if let Some(pointer) = self.seat.get_pointer() {
            let location = pointer.current_location();
            session.pointer_at(crate::focus::point_of(location.x, location.y));
        }
        if let Some(old) = self.wm.session.replace(session) {
            info!("a new WM joined; the session of the one before ends");
            old.close();
        }
        // A WM that joins starts on the live filter, with a guard of its own.
        self.wm.log.joined(Box::new(clock), handle.clone());
        // Ahead of the first cycle, so the WM logs under it from the start.
        self.send_wm_log_filter();
        for name in self.output_names() {
            self.output_placed(&name);
        }
        for (id, names) in self.window_names() {
            self.wm.push(opened(id, names));
        }
    }
}

/// A window's opening, for the WM.
fn opened(id: u64, names: WindowNames) -> Event {
    Event::WindowOpened(Opened {
        window: id,
        props: props_of(names),
    })
}

/// What a window's program says about it now.
fn props_of(names: WindowNames) -> Props {
    Props {
        title: names.title.unwrap_or_default(),
        app_id: names.app_id.unwrap_or_default(),
        x11: None,
    }
}

impl Comp {
    /// Start the record of a WM that joins, which `stop` ends when the
    /// supervisor started it. A WM with no stop gets no record: its end is
    /// none of the compositor's to tell. The record of the WM before is
    /// dropped with its wait, and a stop it still holds ends that WM.
    fn begin_ending(&mut self, stop: Option<WmStop>) {
        if let Some(old) = self.wm.ending.take() {
            if let Some(wait) = old.wait {
                wait.cancel();
            }
            if let Some(old_stop) = old.stop {
                old_stop.stop();
            }
        }
        self.wm.ending = stop.map(|stop| {
            let id = self.wm.next_ending;
            self.wm.next_ending += 1;
            Ending {
                id,
                facts: Facts::default(),
                decided: false,
                stop: Some(stop),
                wait: None,
            }
        });
    }

    /// Add to what happened to the joined WM, and act once that decides
    /// its end, as [`verdict`] says: a planned restart raises nothing, a
    /// stop raises WMONAD-0004 and ends the WM, and an exit by itself
    /// raises WMONAD-0001. A decided end takes nothing more.
    fn end_with(&mut self, change: impl FnOnce(&mut Facts)) {
        let Some(ending) = self.wm.ending.as_mut() else {
            return;
        };
        if ending.decided {
            return;
        }
        change(&mut ending.facts);
        let decided = verdict(&ending.facts);
        if decided == Verdict::Pending {
            return;
        }
        ending.decided = true;
        if let Some(wait) = ending.wait.take() {
            wait.cancel();
        }
        let stop = ending.stop.take();
        let policy = self.wm.restarts;
        let restart = self.chords.restart_chord();
        match decided {
            Verdict::Pending | Verdict::Planned => {}
            Verdict::Stopped(saw) => {
                self.diagnostics
                    .raise(crate::diag::wm_ended(&saw, policy, restart.as_deref()));
                if let Some(stop) = stop {
                    stop.stop();
                }
            }
            Verdict::Exited(status) => {
                self.diagnostics
                    .raise(crate::diag::wm_exited(status, policy, restart.as_deref()));
            }
        }
    }

    /// The joined WM's connection closed or failed, as it `saw`: wait the
    /// exit wait on the compositor's clock for the WM to exit by itself,
    /// and once that passes with the WM alive, stop it. When the wait
    /// cannot be timed, it passes at once.
    fn connection_ended(&mut self, handle: &LoopHandle<'static, Session>, saw: String) {
        let Some(id) = self
            .wm
            .ending
            .as_ref()
            .filter(|pending| !pending.decided)
            .map(|pending| pending.id)
        else {
            return;
        };
        let due = self.wm.clock.mono().saturating_add(self.wm.exit_wait);
        let timer = ClockTimer::new(
            handle,
            Arc::clone(&self.wm.clock),
            move |session: &mut Session, now| {
                if now < due {
                    return Some(due);
                }
                if session
                    .comp
                    .wm
                    .ending
                    .as_ref()
                    .is_some_and(|current| current.id == id)
                {
                    session.comp.end_with(|facts| facts.wait_passed = true);
                }
                None
            },
        );
        let armed = timer.arm(due);
        self.end_with(|facts| facts.closed = Some(saw));
        match armed {
            Ok(()) => {
                if let Some(current) = self.wm.ending.as_mut() {
                    current.wait = Some(timer);
                }
            }
            Err(err) => {
                warn!(%err, "could not time the wait for the WM's exit after its connection ended; stopping it");
                self.end_with(|facts| facts.wait_passed = true);
            }
        }
    }

    /// Keep the WM `command` runs supervised on the event loop, and run the
    /// manage cycle with each WM of it that joins (`docs/architecture.md`,
    /// section 2.4). `nested` says whether the session runs in a window on
    /// another one. The tap hears every byte, and each WM's stdout and
    /// stderr join the log hub when the compositor has one and a live
    /// filter. One clock times the session starts and the cycles. With
    /// `build`, the front door, a restart first rebuilds the config with
    /// its `build --json` and starts the WM that built. `build_failed`
    /// is the failed build's result the front door handed over at the
    /// session's start, if one failed: its diagnostic is raised once,
    /// here, never on a restart.
    pub(crate) fn supervise_wm(
        &mut self,
        handle: &LoopHandle<'static, Session>,
        command: WmCommand,
        nested: bool,
        build: Option<PathBuf>,
        build_failed: Option<String>,
    ) {
        let tap: Rc<dyn Tap> = Rc::<TapSlot>::clone(&self.wm.tap);
        let output = WmOutput::of(self.log_hub.as_ref(), self.log_filter.as_ref());
        self.wm.supervising = true;
        let clock = Arc::clone(&self.wm.clock);
        let joining = handle.clone();
        let times = StartTimes::default();
        self.wm.exit_wait = times.kill_grace;
        let restarter = supervise(
            handle,
            vec![command],
            SupervisorSettings {
                times,
                restarts: self.wm.restarts,
                ours: ours(),
                facts: SessionStartFacts {
                    nested,
                    xwayland: false,
                },
                tap,
                output,
                chords: self.chords.clone(),
            },
            Arc::clone(&clock),
            {
                let seed_clock = Arc::clone(&clock);
                move || random_seed(&*seed_clock)
            },
            move |report, session: &mut Session| match report {
                Supervised::Joined(joined) => {
                    session
                        .comp
                        .join_wm(&joining, joined.agreed, Some(joined.stop));
                }
                // An exit takes the WM's pending stop and wait, so a socket
                // a child of the WM still holds never stops a dead WM.
                Supervised::Exited(status) => {
                    session.comp.end_with(|facts| facts.exit = Some(status));
                }
                // The next steps name this session's restart chord, as its
                // reserved chords show it now.
                Supervised::StartFailed(why) => {
                    let policy = session.comp.wm.restarts;
                    let restart = session.comp.chords.restart_chord();
                    session
                        .comp
                        .diagnostics
                        .raise(crate::diag::wm_did_not_start(
                            &why,
                            policy,
                            restart.as_deref(),
                        ));
                }
                Supervised::Refused(refused) => {
                    let restart = session.comp.chords.restart_chord();
                    session.comp.diagnostics.raise(crate::diag::hello_refused(
                        mismatch_of(&refused.reason),
                        restart.as_deref(),
                    ));
                }
                // No WM is due after the end of the chain. The line names
                // this session's restart chord, as its reserved chords
                // show it now, and the log to read for why it stopped.
                Supervised::GaveUp => {
                    if let Some(chord) = session.comp.chords.restart_chord() {
                        error!(
                            chord = %chord,
                            "no WM is left to start; the session goes on without one. Press the restart chord to start the WM again, and run `wmonad log` to see why it stopped starting."
                        );
                    } else {
                        error!(
                            "no WM is left to start; the session goes on without one. Run `wmonad log` to see why it stopped starting, and restart the session to start the WM again."
                        );
                    }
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
                std::env::var_os("HOME"),
                move |end, session: &mut Session| match end {
                    BuildEnd::Restart(wm) => {
                        session.comp.wm.supervising = true;
                        session.comp.wm.restarting = true;
                        session.comp.end_with(|facts| facts.planned = true);
                        restarts.restart(Some(wm));
                    }
                    BuildEnd::Failed(diagnostics) => {
                        session.comp.diagnostics.raise_each(diagnostics);
                    }
                },
            )
        });
        self.wm.restarter = Some(restarter);
        if let Some(line) = build_failed {
            raise_start_build(self, handle, &line);
        }
    }

    /// Restart the WM, as the restart chord asks: rebuild the config first
    /// when the compositor can, with `busy` saying what to do while a
    /// build runs, or else start the same WM again. A failed build's
    /// diagnostic names this session's restart chord.
    pub(crate) fn restart_wm(&mut self, busy: BusyPolicy) {
        if let Some(rebuild) = &self.wm.rebuild {
            let restart = self.chords.restart_chord();
            if let Some(diagnostic) = rebuild.request(busy, restart.as_deref()) {
                self.diagnostics.raise(diagnostic);
            }
        } else if let Some(restarter) = &self.wm.restarter {
            info!("restarting the WM; the compositor has no program that rebuilds the config");
            self.wm.supervising = true;
            self.wm.restarting = true;
            let restarter = restarter.clone();
            self.end_with(|facts| facts.planned = true);
            restarter.restart(None);
        } else {
            info!("restart chord pressed; no WM is supervised");
        }
    }
}

/// Raise the diagnostics of the build that failed at the session's start,
/// from `line`, the failed result the front door handed over. A line that
/// does not read as a `failed` result raises nothing, and is logged as a
/// warning that names what it got. The log and the check's report that a
/// result names are read on a thread, so the event loop never waits on a
/// file, as the rebuild on mod+q reads its log.
fn raise_start_build(comp: &mut Comp, handle: &LoopHandle<'static, Session>, line: &str) {
    let Some(failed) = failed_from_line(line) else {
        warn!(
            line = %line,
            "the build result given at the session's start is not a failed build; the session starts without its diagnostic"
        );
        return;
    };
    let home = std::env::var_os("HOME");
    let restart = comp.chords.restart_chord();
    if failed.log.is_none() && failed.report.is_none() {
        comp.diagnostics.raise_each(failed_diagnostics(
            &failed,
            &[],
            None,
            home.as_deref(),
            restart.as_deref(),
            BuildAt::Start,
        ));
        return;
    }
    let (sender, received) = smithay::reexports::calloop::channel::sync_channel(1);
    let (log, report) = (failed.log.clone(), failed.report.clone());
    let spawned = std::thread::Builder::new()
        .name("wm-start-build-log".to_owned())
        .spawn(move || {
            let read = log.as_deref().map(read_log);
            let listed = report.as_deref().map(read_report);
            drop(sender.send((read, listed)));
        });
    let (loop_home, loop_restart, loop_failed) = (home.clone(), restart.clone(), failed.clone());
    let inserted: Result<(), std::io::Error> = match spawned {
        Ok(_) => handle
            .insert_source(received, move |event, (), session| {
                if let smithay::reexports::calloop::channel::Event::Msg((read, listed)) = event {
                    let listed = match listed {
                        Some(Ok(listed)) => listed,
                        Some(Err(err)) => {
                            warn!(
                                %err,
                                report = loop_failed.report.as_deref(),
                                "the start build's check report could not be read"
                            );
                            Vec::new()
                        }
                        None => Vec::new(),
                    };
                    session.comp.diagnostics.raise_each(failed_diagnostics(
                        &loop_failed,
                        &listed,
                        read,
                        loop_home.as_deref(),
                        loop_restart.as_deref(),
                        BuildAt::Start,
                    ));
                }
            })
            .map(|_| ())
            .map_err(|err| std::io::Error::other(err.error.to_string())),
        Err(err) => Err(err),
    };
    if let Err(err) = inserted {
        // The files cannot be read off the loop: raise without an excerpt
        // or the report, and the reason goes in the record's `unread`
        // field.
        let read = failed.log.as_ref().map(|_| {
            Err(std::io::Error::other(format!(
                "the start build's log could not be read off the event loop: {err}"
            )))
        });
        comp.diagnostics.raise_each(failed_diagnostics(
            &failed,
            &[],
            read,
            home.as_deref(),
            restart.as_deref(),
            BuildAt::Start,
        ));
    }
}
