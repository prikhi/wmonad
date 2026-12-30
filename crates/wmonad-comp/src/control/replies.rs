//! What each control request does with the compositor's state, and the
//! reply it comes to. The socket's transport, clients and backpressure are
//! in [`super`]; the requests' wire format is in [`super::protocol`].

use std::path::PathBuf;

use serde_json::{Value, json};
use tracing::info;

use super::Outcome;
use super::protocol::{LogLevel, Refusal, Request};
use super::trace::{
    Source, TraceError, TraceHeader, TraceSnapshot, Traces, refusal as trace_refusal, trace_dir,
};
use crate::state::Comp;

/// Carry out `request` and return what it comes to.
pub(super) fn reply(request: Request, comp: &mut Comp) -> Outcome {
    Outcome::Reply(match request {
        Request::Version => comp.version(),
        Request::Quit => {
            info!("quit requested on the control socket, ending the session");
            comp.loop_signal.stop();
            json!({"reply": "quit"})
        }
        Request::DumpState => comp.dump_state(),
        // Only a compositor that has settled gets here: one that has not
        // holds the request until it has.
        Request::Settled => json!({"reply": "settled"}),
        Request::LogLevel(change) => comp.log_level(&change),
        Request::Log(how, filter) => return Outcome::Follow(how, filter),
        // A dump writes on a thread: `Client::answer` starts it and
        // replies once the file is written.
        Request::DumpTrace => return comp.dump_trace(),
    })
}

impl Comp {
    /// The `version` reply: the compositor's version, and the joined WM's
    /// protocol version, as its hello agreed, and its build, as its hello
    /// named it; the WM's part is `null` while no WM is joined.
    fn version(&self) -> Value {
        let wm = self.joined_wm().map(|session| {
            let ack = session.ack();
            json!({
                "protocol": format!("{}.{}", ack.major, ack.minor),
                "build": session.build(),
            })
        });
        json!({"reply": "version", "compositor": env!("CARGO_PKG_VERSION"), "wm": wm})
    }

    /// The `log-level` reply: the live filter after the change.
    fn log_level(&mut self, change: &LogLevel) -> Value {
        let Some(filter) = &self.log_filter else {
            return json!({
                "error": "no-log-filter",
                "message": "this compositor did not start the process's logging, so it has no live filter",
            });
        };
        let now = match change {
            LogLevel::Show => filter.current(),
            LogLevel::Set(directives) => match filter.change(directives) {
                Ok(now) => {
                    info!(directives = %now, "log filter changed on the control socket");
                    self.reset_flood();
                    self.send_wm_log_filter();
                    now
                }
                Err(err) => return Refusal::Directive(err).reply(),
            },
            LogLevel::Reset => {
                let now = filter.reset();
                info!(directives = %now, "log filter reset on the control socket");
                self.reset_flood();
                self.send_wm_log_filter();
                now
            }
        };
        json!({"reply": "log-level", "directives": now.to_string()})
    }

    /// The `dump-state` reply: each output and each window with its place
    /// and size in the global space.
    fn dump_state(&self) -> Value {
        let outputs: Vec<Value> = self
            .held_outputs()
            .into_iter()
            .map(|output| json!({"name": output.name, "geometry": output.place.map(rectangle)}))
            .collect();
        let windows: Vec<Value> = self
            .held_windows()
            .into_iter()
            .map(|window| {
                json!({
                    "app_id": window.names.app_id,
                    "title": window.names.title,
                    "geometry": window.place.map(rectangle),
                })
            })
            .collect();
        json!({"reply": "dump-state", "outputs": outputs, "windows": windows})
    }
}

impl Comp {
    /// Start a `dump-trace`: the snapshot of the ring and the folder it
    /// goes to, written on a thread. Refused while another dump writes,
    /// or when there is no folder for it.
    fn dump_trace(&mut self) -> Outcome {
        if self.trace.writing {
            return Outcome::Reply(trace_refusal(&TraceError::Busy));
        }
        match trace_folder(&self.trace) {
            Ok(dir) => {
                self.trace.writing = true;
                Outcome::Dump(self.trace_snapshot(), dir)
            }
            Err(err) => Outcome::Reply(trace_refusal(&err)),
        }
    }

    /// The flight recorder's snapshot, with the header of the versions.
    /// It shares the ring's bytes, so recording goes on while the dump
    /// writes it on a thread.
    fn trace_snapshot(&self) -> TraceSnapshot {
        let agreed = self.joined_wm().map(|session| {
            let ack = session.ack();
            format!("{}.{}", ack.major, ack.minor)
        });
        let taken = self.wm.recorder.wall().as_millisecond();
        TraceSnapshot {
            header: TraceHeader {
                source: Source::Recorded,
                compositor: crate::version::COMPOSITOR.to_owned(),
                protocol: format!(
                    "{}.{}",
                    wmonad_proto::generated::version::MAJOR,
                    wmonad_proto::generated::version::MINOR
                ),
                agreed,
                taken_ms: u64::try_from(taken).unwrap_or(0),
            },
            entries: self.wm.recorder.snapshot(),
        }
    }
}

/// The traces folder: the one a test set, else the one the environment
/// names, as the session logs' folder is found.
fn trace_folder(traces: &Traces) -> Result<PathBuf, TraceError> {
    if let Some(dir) = &traces.dir {
        return Ok(dir.clone());
    }
    trace_dir(
        std::env::var_os("XDG_STATE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
    .ok_or(TraceError::NoStateDir)
}

/// A rectangle as `{"x","y","width","height"}`.
fn rectangle<K>(rect: smithay::utils::Rectangle<i32, K>) -> Value {
    json!({
        "x": rect.loc.x,
        "y": rect.loc.y,
        "width": rect.size.w,
        "height": rect.size.h,
    })
}
