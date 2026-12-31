//! What the compositor does with its WM's logging: the log filter it sends
//! the WM, the flood guard that lowers it, and the merging of the WM's
//! records into the log hub (`docs/architecture.md`, section 9).

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use tracing::level_filters::LevelFilter;
use tracing::{debug, warn};
use wmonad_proto::generated::log::LogBatch;

use super::log;
use crate::clock::Clock;
use crate::log::{Due, FloodGuard, FloodPolicy, Process, ResetCause};
use crate::state::{Comp, Session};

/// The notice a log follower with a filter gets when the WM's filter is
/// lowered for a flood.
pub(crate) const LOWERED_NOTE: &str = "the WM's log flooded, so the WM makes no records above info for a while; those this filter asks for come back once the flood guard's window ends";

/// The notice a log follower with a filter gets when the lowering ends.
pub(crate) const RESTORED_NOTE: &str =
    "the flood guard's window ended: the WM makes the records this filter asks for again";

/// The WM's logging as the compositor keeps it: the joined WM's flood
/// guard, the policy each new guard keeps to, and the last filter sent.
#[derive(Default)]
pub(crate) struct LogRelay {
    /// The joined WM's flood guard, and what runs it.
    flood: Option<Flood>,
    /// What the flood guard of each WM that joins keeps to.
    pub(crate) flood_policy: FloodPolicy,
    /// What the last log filter sent to a WM was.
    sent: SentFilter,
}

impl LogRelay {
    /// A WM joined: it gets a flood guard of its own, timed by `clock`, on
    /// the loop `handle`.
    pub(super) fn joined(&mut self, clock: Box<dyn Clock>, handle: LoopHandle<'static, Session>) {
        self.flood = Some(Flood {
            guard: FloodGuard::new(self.flood_policy),
            clock,
            handle,
            timer: None,
        });
    }

    /// The joined WM's session ended: its flood guard ends with it.
    pub(super) fn ended(&mut self) {
        self.flood = None;
    }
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

impl Comp {
    /// Send the joined WM the effective log filter, the session's with the
    /// log followers', if there are both, lowered to `info` while its flood
    /// guard says so, as the next generation.
    pub(crate) fn send_wm_log_filter(&mut self) {
        let (Some(_), Some(filter)) = (&self.wm.session, &self.log_filter) else {
            return;
        };
        let live = filter.effective();
        let raised = live != filter.current();
        self.wm.log.sent.lowerable = log::wm_above(&live, LevelFilter::INFO);
        let lowered = self
            .wm
            .log
            .flood
            .as_ref()
            .is_some_and(|f| f.guard.lowered());
        let directives = if lowered {
            live.at_most(LevelFilter::INFO)
        } else {
            live
        };
        self.wm.log.sent.generation += 1;
        if raised {
            self.wm.log.sent.raised = self.wm.log.sent.generation;
        }
        if lowered != self.wm.log.sent.lowered {
            self.wm.log.sent.lowered = lowered;
            // A follower's filter may keep the flood guard's own records
            // from it, so it hears of the lowering this way.
            if let Some(hub) = &self.log_hub {
                hub.notify_filtered(if lowered { LOWERED_NOTE } else { RESTORED_NOTE });
            }
        }
        if let Some(session) = &self.wm.session {
            session.send_log_filter(&log::filter_set(self.wm.log.sent.generation, &directives));
        }
    }

    /// Whether the joined WM was last sent a filter lowered for a flood.
    pub(crate) const fn wm_log_lowered(&self) -> bool {
        self.wm.log.sent.lowered
    }

    /// Start the joined WM's flood guard over, as after a change to the live
    /// filter. The caller sends the WM the filter.
    pub(crate) fn reset_flood(&mut self) {
        if let Some(flood) = &mut self.wm.log.flood {
            flood.stop_timer();
            flood.guard.reset(ResetCause::LogLevel);
        }
    }

    /// Count a batch's `records` against the WM's flood guard, and send it
    /// the lowered filter when they flood, with a timer to end the lowering.
    fn watch_flood(&mut self, records: u64) {
        // A flood at `info` or quieter is of records the lowering could
        // not stop: the WM's queue and its drop warning handle it.
        if !self.wm.log.sent.lowerable {
            return;
        }
        let Some(flood) = &mut self.wm.log.flood else {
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
        let Some(flood) = &mut self.wm.log.flood else {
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
    pub(super) fn merge_wm_log(&mut self, batch: LogBatch) {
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
        let judged = batch.filter_generation <= self.wm.log.sent.raised;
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
}
