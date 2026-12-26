//! What each control request does with the compositor's state, and the
//! reply it comes to. The socket's transport, clients and backpressure are
//! in [`super`]; the requests' wire format is in [`super::protocol`].

use serde_json::{Value, json};
use tracing::info;

use super::Outcome;
use super::protocol::{LogLevel, Refusal, Request};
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

/// A rectangle as `{"x","y","width","height"}`.
fn rectangle<K>(rect: smithay::utils::Rectangle<i32, K>) -> Value {
    json!({
        "x": rect.loc.x,
        "y": rect.loc.y,
        "width": rect.size.w,
        "height": rect.size.h,
    })
}
