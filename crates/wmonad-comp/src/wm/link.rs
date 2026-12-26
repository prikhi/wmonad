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

use smithay::desktop::Window;
use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use tracing::{debug, info, info_span, warn};
use wmonad_proto::generated::outputs::{Connected, Rect};
use wmonad_proto::generated::session::{Event, SessionStartFacts};
use wmonad_proto::generated::windows::{Changed, Closed, Opened, Props};

use super::WmOutput;
use super::cycle::CycleCounter;
use super::exchange::Agreed;
use super::hello::ours;
use super::log_relay::LogRelay;
use super::rebuild::Rebuild;
use super::saved::SavedState;
use super::session::{SessionReport, WmSession};
use super::start::StartTimes;
use super::supervisor::{
    RestartPolicy, Restarter, Supervised, SupervisorSettings, WmCommand, WmStop, random_seed,
    supervise,
};
use super::tap::{Tap, TapSlot};
use crate::chords::BusyPolicy;
use crate::held::toplevel_names;
use crate::log::{Clock, SystemClock};
use crate::state::{Comp, Session};

/// The WM's session, if one is joined, and what keeps a WM running.
pub(crate) struct WmLink {
    pub(super) session: Option<WmSession<Session>>,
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
    /// The newest state a WM saved, which the next WM gets in its first
    /// cycle.
    saved: SavedState,
    /// The WM's log filter, flood guard and records.
    pub(crate) log: LogRelay,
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
            saved: SavedState::default(),
            log: LogRelay::default(),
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
}

impl Comp {
    /// Give a window its id at its first commit, and tell the WM it opened.
    pub(crate) fn window_committed(&mut self, window: &Window) {
        let Some(id) = self.windows.add(window) else {
            return;
        };
        let _window = info_span!("window", win = id).entered();
        debug!("a window has its id");
        self.wm.push(opened(id, window));
    }

    /// Tell the WM that a toplevel's title or app id changed, once its
    /// window has an id; before that, its opening carries them.
    pub(crate) fn toplevel_renamed(&self, surface: &WlSurface) {
        let renamed = self
            .windows
            .by_surface(surface)
            .map(|(id, window)| (id, props_of(window)));
        if let Some((id, props)) = renamed {
            let _window = info_span!("window", win = id).entered();
            debug!("a window's title or app id changed");
            self.wm
                .push(Event::WindowChanged(Changed { window: id, props }));
        }
    }

    /// Forget a destroyed toplevel's window, and tell the WM it closed.
    pub(crate) fn toplevel_gone(&mut self, surface: &WlSurface) {
        let gone = self.windows.by_surface(surface).map(|(id, _)| id);
        if let Some(id) = gone {
            self.windows.remove(id);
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
            self.wm.saved.clone(),
            |report, session: &mut Session| match report {
                SessionReport::Commands { seq, commands } => session.comp.apply(seq, commands),
                SessionReport::Log(batch) => session.comp.merge_wm_log(batch),
                // A WM whose session ended is ended too, so one that
                // ignores its socket's end still exits, and the
                // supervisor starts it again.
                SessionReport::Ended(_) => {
                    session.comp.wm.session = None;
                    session.comp.wm.log.ended();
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
        self.wm.log.joined(Box::new(clock), handle.clone());
        // Ahead of the first cycle, so the WM logs under it from the start.
        self.send_wm_log_filter();
        if let Some(old) = std::mem::replace(&mut self.wm.stop, stop) {
            old.stop();
        }
        let names: Vec<String> = self.outputs.iter().map(|o| o.output.name()).collect();
        for name in names {
            self.output_placed(&name);
        }
        for (id, window) in self.windows.iter() {
            self.wm.push(opened(id, window));
        }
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
