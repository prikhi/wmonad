//! What the WM's commands do to the compositor's windows. The commands
//! name windows by their ids, so they apply whether or not a WM is still
//! joined when they come, as the fallback layout's will.

use smithay::utils::Rectangle;
use tracing::{debug, info_span, warn};
use wmonad_proto::generated::session::Command;

use crate::state::Comp;

impl Comp {
    /// Apply one cycle's commands together, in the `manage` span of the
    /// cycle `seq`.
    pub(crate) fn apply(&mut self, seq: u64, commands: Vec<Command>) {
        let _cycle = info_span!("manage", event = seq).entered();
        for command in commands {
            let _window = info_span!("window", win = command_window(&command)).entered();
            match command {
                Command::SetGeometry(set) => {
                    let width = i32::try_from(set.rect.width).unwrap_or(i32::MAX);
                    let height = i32::try_from(set.rect.height).unwrap_or(i32::MAX);
                    let place =
                        Rectangle::new((set.rect.x, set.rect.y).into(), (width, height).into());
                    // The window keeps its place in the stack: only `Raise`
                    // changes that.
                    if self.place_window(set.window, place) {
                        continue;
                    }
                    if self.windows.gave_out(set.window) {
                        debug!("the WM placed a window that closed before its answer");
                    } else {
                        warn!("the WM placed a window the compositor never had");
                    }
                }
                Command::Raise(raise) => {
                    // Raising does not activate: the keyboard focus does.
                    if self.raise_window(raise.window) {
                        continue;
                    }
                    if self.windows.gave_out(raise.window) {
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
