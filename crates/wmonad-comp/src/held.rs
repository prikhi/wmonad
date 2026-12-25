//! What the compositor holds of its outputs and windows, as the control
//! socket's `dump-state` and the tests' text snapshot both read it.

use smithay::desktop::Window;
use smithay::utils::{Logical, Rectangle, Size};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;

use crate::state::Comp;

/// An output and its place in the global space, which it lacks while it is
/// out of the space.
pub(crate) struct HeldOutput {
    pub(crate) name: String,
    pub(crate) place: Option<Rectangle<i32, Logical>>,
}

/// A window, its client's names for it, and its place in the global space.
pub(crate) struct HeldWindow<'a> {
    pub(crate) window: &'a Window,
    /// The app id, absent until the client sets it.
    pub(crate) app_id: Option<String>,
    /// The title, absent until the client sets it.
    pub(crate) title: Option<String>,
    pub(crate) place: Option<Rectangle<i32, Logical>>,
}

impl Comp {
    /// Each output, in the order the compositor added them.
    pub(crate) fn held_outputs(&self) -> Vec<HeldOutput> {
        self.outputs
            .iter()
            .map(|virtual_output| {
                let output = &virtual_output.output;
                HeldOutput {
                    name: output.name(),
                    place: self.space.output_geometry(output),
                }
            })
            .collect()
    }

    /// Each window, in stacking order from the bottom.
    pub(crate) fn held_windows(&self) -> Vec<HeldWindow<'_>> {
        self.space
            .elements()
            .map(|window| {
                let (app_id, title) = toplevel_names(window);
                HeldWindow {
                    window,
                    app_id,
                    title,
                    place: self.space.element_geometry(window),
                }
            })
            .collect()
    }
}

/// A window's app id and title, each absent until the client sets it.
pub(crate) fn toplevel_names(window: &Window) -> (Option<String>, Option<String>) {
    window
        .toplevel()
        .and_then(|toplevel| {
            with_states(toplevel.wl_surface(), |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|data| data.lock().ok())
                    .map(|data| (data.app_id.clone(), data.title.clone()))
            })
        })
        .unwrap_or_default()
}

/// The size of the last configure the compositor sent the window's client,
/// if that configure gave one.
pub(crate) fn configured_size(window: &Window) -> Option<Size<i32, Logical>> {
    let toplevel = window.toplevel()?;
    with_states(toplevel.wl_surface(), |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|data| data.lock().ok())
            .and_then(|data| data.current_server_state().size)
    })
}
