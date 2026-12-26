//! What the WM's commands do to the compositor's windows. The commands
//! name windows by their ids, so they apply whether or not a WM is still
//! joined when they come, as the fallback layout's will.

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
                    let Some(window) = self.windows.get(set.window).cloned() else {
                        if self.windows.gave_out(set.window) {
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
                    if let Some(window) = self.windows.get(raise.window).cloned() {
                        // Raising does not activate: the keyboard focus does.
                        self.space.raise_element(&window, false);
                    } else if self.windows.gave_out(raise.window) {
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
