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
use std::rc::Rc;

use smithay::desktop::Window;
use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use tracing::{debug, info, info_span, warn};
use wmonad_proto::generated::log::LogBatch;
use wmonad_proto::generated::outputs::{Connected, Rect};
use wmonad_proto::generated::session::{Command, Event, SessionStartFacts};
use wmonad_proto::generated::windows::{Closed, Opened, Props};

use super::exchange::Agreed;
use super::hello::ours;
use super::log;
use super::session::{SessionReport, WmSession};
use super::start::StartTimes;
use super::supervisor::{
    RestartPolicy, Supervised, SupervisorSettings, WmCommand, WmStop, random_seed, supervise,
};
use super::tap::{Tap, TapSlot};
use crate::control::toplevel_names;
use crate::log::{Clock, Process, SystemClock};
use crate::state::{Comp, Session};

/// The WM's session, if one is joined, and the windows it knows by id.
pub(crate) struct WmLink {
    session: Option<WmSession<Session>>,
    /// Ends the joined WM, when the supervisor started it.
    stop: Option<WmStop>,
    /// Hears every byte between the compositor and its WMs.
    pub(crate) tap: Rc<TapSlot>,
    /// Every open window that has an id, by its id.
    windows: BTreeMap<u64, Window>,
    /// The id the next window gets.
    next: u64,
}

impl Default for WmLink {
    fn default() -> Self {
        Self {
            session: None,
            stop: None,
            tap: TapSlot::new(),
            windows: BTreeMap::new(),
            next: 1,
        }
    }
}

impl WmLink {
    /// Tell the WM, if one is joined.
    fn push(&self, event: Event) {
        if let Some(session) = &self.session {
            session.push(event);
        }
    }

    /// Whether `window` has an id.
    fn has(&self, window: &Window) -> bool {
        self.windows.values().any(|known| known == window)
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
        debug!(win = id, "a window has its id");
        self.wm.push(opened(id, window));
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
            debug!(win = id, "a window closed");
            self.wm.push(Event::WindowClosed(Closed { window: id }));
        }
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
    /// the clock the WM's session start came from.
    pub(crate) fn join_wm(
        &mut self,
        handle: &LoopHandle<'static, Session>,
        agreed: Agreed,
        clock: impl Clock,
        stop: Option<WmStop>,
    ) {
        let open = WmSession::open(
            handle,
            agreed,
            clock,
            Rc::<TapSlot>::clone(&self.wm.tap),
            |report, session: &mut Session| match report {
                SessionReport::Commands { seq, commands } => session.comp.apply(seq, commands),
                SessionReport::Log(batch) => session.comp.merge_wm_log(batch),
                // A WM whose session ended is ended too, so one that
                // ignores its socket's end still exits, and the
                // supervisor starts it again.
                SessionReport::Ended(_) => {
                    session.comp.wm.session = None;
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
        if let Some(old) = self.wm.session.replace(session) {
            info!("a new WM joined; the session of the one before ends");
            old.close();
        }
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

    /// Send the joined WM the live log filter, if there are both.
    pub(crate) fn send_wm_log_filter(&self) {
        if let (Some(session), Some(filter)) = (&self.wm.session, &self.log_filter) {
            let (generation, directives) = filter.current_with_generation();
            session.send_log_filter(&log::filter_set(generation, &directives));
        }
    }

    /// Merge the WM's log records into the hub, followed by a warning for
    /// the records it dropped and one for targets it may not use. Without a
    /// hub, as in tests, the records are dropped and the warnings logged.
    fn merge_wm_log(&self, batch: LogBatch) {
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
            hub.record(Process::Wm, draft);
        }
        for warning in warnings {
            hub.record(Process::Comp, warning);
        }
    }

    /// Apply one cycle's commands together.
    fn apply(&mut self, seq: u64, commands: Vec<Command>) {
        let _cycle = info_span!("manage", event = seq).entered();
        for command in commands {
            match command {
                Command::SetGeometry(set) => {
                    let Some(window) = self.wm.windows.get(&set.window).cloned() else {
                        warn!(
                            win = set.window,
                            "the WM placed a window the compositor does not know"
                        );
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
                    } else {
                        warn!(
                            win = raise.window,
                            "the WM raised a window the compositor does not know"
                        );
                    }
                }
                // The compositor draws no border yet (#58).
                Command::SetBorder(border) => {
                    debug!(
                        win = border.window,
                        shown = border.shown,
                        "drew no border: the compositor draws none yet"
                    );
                }
            }
        }
    }
}

/// A window's opening, for the WM.
fn opened(id: u64, window: &Window) -> Event {
    let (app_id, title) = toplevel_names(window);
    Event::WindowOpened(Opened {
        window: id,
        props: Props {
            title: title.unwrap_or_default(),
            app_id: app_id.unwrap_or_default(),
            x11: None,
        },
    })
}

/// Keep the WM `command` runs supervised on the event loop, and run the
/// manage cycle with each WM of it that joins (`docs/architecture.md`,
/// section 2.4). `nested` says whether the session runs in a window on
/// another one, and `tap` hears every byte. One clock times the session
/// starts and the cycles.
pub(crate) fn supervise_wm(
    handle: &LoopHandle<'static, Session>,
    command: WmCommand,
    nested: bool,
    tap: Rc<dyn Tap>,
) {
    let clock = SystemClock::new();
    let joining = handle.clone();
    supervise(
        handle,
        vec![command],
        SupervisorSettings {
            times: StartTimes::default(),
            restarts: RestartPolicy::default(),
            ours: ours(),
            facts: SessionStartFacts {
                nested,
                xwayland: false,
            },
            tap,
        },
        clock,
        random_seed,
        move |report, session: &mut Session| match report {
            Supervised::Joined(joined) => {
                session
                    .comp
                    .join_wm(&joining, joined.agreed, clock, Some(joined.stop));
            }
            // The supervisor logs the end of the chain.
            Supervised::GaveUp => {}
        },
    );
}
