//! What the WM's commands do to the compositor's windows. The commands
//! name windows by their ids, so they apply whether or not a WM is still
//! joined when they come, as the fallback layout's will.

use smithay::utils::Rectangle;
use tracing::{debug, info_span, warn};
use wmonad_proto::generated::session::Command;

use crate::state::Comp;

impl Comp {
    /// Apply one cycle's commands together, in the `manage` span of the
    /// cycle `seq`. The pointer then learns which surface the new places
    /// put under it, which tells the WM of no enter.
    pub(crate) fn apply(&mut self, seq: u64, commands: Vec<Command>) {
        let _cycle = info_span!("manage", event = seq).entered();
        for command in commands {
            let _window =
                command_window(&command).map(|win| info_span!("window", win = win).entered());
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
                Command::Focus(focus) => {
                    self.focusing.named_by(&focus);
                    if self.give_keyboard(focus.window) {
                        continue;
                    }
                    if focus.window.is_some_and(|id| self.windows.gave_out(id)) {
                        debug!("the WM focused a window that closed before its answer");
                    } else {
                        warn!("the WM focused a window the compositor never had");
                    }
                }
                Command::WarpPointer(warp) => self.warp_pointer(warp.to),
                Command::Diagnostic(diagnostic) => self.diagnostics.raise(*diagnostic),
            }
        }
        self.pointer_settled();
    }
}

/// The window a command is about, if it names one.
const fn command_window(command: &Command) -> Option<u64> {
    match command {
        Command::SetGeometry(set) => Some(set.window),
        Command::Raise(raise) => Some(raise.window),
        Command::SetBorder(border) => Some(border.window),
        Command::Focus(focus) => focus.window,
        Command::WarpPointer(_) | Command::Diagnostic(_) => None,
    }
}
