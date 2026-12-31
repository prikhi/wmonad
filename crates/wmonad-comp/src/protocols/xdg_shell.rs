//! `xdg_wm_base`: toplevel windows and their popups.
//!
//! The rest of the compositor names a window by its id: this adapter turns
//! a toplevel's requests into the compositor's own events, and the WM's
//! places for an id into configures.

use smithay::desktop::{PopupKind, Window};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle, SERIAL_COUNTER, Serial, Size};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
    XdgToplevelSurfaceData,
};
use tracing::{debug, warn};

use super::windows::is_toplevel_of;
use super::{Origin, Phase, Row, Scope};
use crate::held::{HeldWindow, WindowNames};
use crate::state::Comp;

/// `xdg_wm_base`'s row.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "xdg_wm_base",
    7,
    Scope::Session,
    Origin::WaylandProtocols,
    Phase::Stable,
);

/// Advertise the global on `display`.
pub(crate) fn global(display: &DisplayHandle) -> XdgShellState {
    XdgShellState::new::<Comp>(display)
}

impl XdgShellHandler for Comp {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let window = Window::new_wayland_window(surface.clone());
        // Placement belongs to the WM. Until it runs, a window opens at the
        // first output's corner. It takes the keyboard only when no WM that
        // owns the focus is joined (`crate::focus`).
        let origin = self
            .space
            .outputs()
            .next()
            .and_then(|o| self.space.output_geometry(o))
            .map_or_else(Default::default, |g| g.loc);
        self.space.map_element(window, origin, true);
        if !self.wm_owns_focus()
            && let Some(keyboard) = self.seat.get_keyboard()
        {
            let serial = SERIAL_COUNTER.next_serial();
            keyboard.set_focus(self, Some(surface.wl_surface().clone()), serial);
        }
        debug!("mapped a toplevel");
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        // The window leaves the space now, not at the next refresh, so the
        // pointer's record sees the window or the empty part it covered.
        if let Some(window) = self.window_for(surface.wl_surface()) {
            self.space.unmap_elem(&window);
        }
        if let Some(id) = self.windows.remove_surface(surface.wl_surface()) {
            self.window_closed(id);
            self.pointer_left_closed();
        }
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        self.toplevel_renamed(surface.wl_surface());
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.toplevel_renamed(surface.wl_surface());
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        if let Err(err) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            warn!(%err, "could not track a popup");
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        surface.send_repositioned(token);
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: WlSeat, _serial: Serial) {}
}

impl Comp {
    /// After a commit of the surface tree under `root`: when `root` is a
    /// mapped toplevel, let its window see the commit, give the window its
    /// id at its first one, and tell the pointer which surface is under it
    /// now, since the commit may change the window's size.
    pub(crate) fn toplevel_committed(&mut self, root: &WlSurface) {
        let Some(window) = self.window_for(root) else {
            return;
        };
        window.on_commit();
        if let Some(id) = self.windows.add(&window) {
            self.window_opened(id, names_of(&window));
        }
        self.pointer_settled();
    }

    /// The mapped window whose toplevel is `surface`.
    fn window_for(&self, surface: &WlSurface) -> Option<Window> {
        self.space
            .elements()
            .find(|w| is_toplevel_of(w, surface))
            .cloned()
    }

    /// A new xdg toplevel or popup gets its first configure on its first
    /// commit, as the protocol requires.
    pub(crate) fn send_initial_configure(&self, surface: &WlSurface) {
        if let Some(window) = self.window_for(surface) {
            let sent = with_states(surface, |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|data| data.lock().ok().map(|d| d.initial_configure_sent))
            });
            if sent == Some(false)
                && let Some(toplevel) = window.toplevel()
            {
                toplevel.send_configure();
            }
        }
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
            && let Err(err) = popup.send_configure()
        {
            warn!(%err, "initial popup configure failed");
        }
    }

    /// Tell the WM that a toplevel's title or app id changed, once its
    /// window has an id; before that, its opening carries them.
    fn toplevel_renamed(&self, surface: &WlSurface) {
        let renamed = self
            .windows
            .by_surface(surface)
            .map(|(id, window)| (id, names_of(window)));
        if let Some((id, names)) = renamed {
            self.window_renamed(id, names);
        }
    }

    /// Configure the open window `id` to the size of `place` and move it to
    /// its corner, keeping its place in the stack. False when no open
    /// window has that id.
    pub(crate) fn place_window(&mut self, id: u64, place: Rectangle<i32, Logical>) -> bool {
        let Some(window) = self.windows.get(id).cloned() else {
            return false;
        };
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_pending_state(|state| state.size = Some(place.size));
            toplevel.send_pending_configure();
        }
        self.space.relocate_element(&window, place.loc);
        true
    }

    /// Raise the open window `id` to the top of the stack, without giving
    /// it the keyboard. False when no open window has that id.
    pub(crate) fn raise_window(&mut self, id: u64) -> bool {
        let Some(window) = self.windows.get(id).cloned() else {
            return false;
        };
        self.space.raise_element(&window, false);
        true
    }

    /// Each open window that has an id, with its names, in the order of
    /// the ids.
    pub(crate) fn window_names(&self) -> Vec<(u64, WindowNames)> {
        self.windows
            .iter()
            .map(|(id, window)| (id, names_of(window)))
            .collect()
    }

    /// How many windows are mapped, with an id or not yet.
    pub(crate) fn mapped_windows(&self) -> usize {
        self.space.elements().count()
    }

    /// Each mapped window, in stacking order from the bottom.
    pub(crate) fn held_windows(&self) -> Vec<HeldWindow> {
        let focus = self
            .seat
            .get_keyboard()
            .and_then(|keyboard| keyboard.current_focus());
        self.space
            .elements()
            .map(|window| HeldWindow {
                names: names_of(window),
                place: self.space.element_geometry(window),
                configured: configured_size(window),
                focused: window
                    .toplevel()
                    .is_some_and(|toplevel| focus.as_ref() == Some(toplevel.wl_surface())),
            })
            .collect()
    }
}

/// A window's app id and title, each absent until the client sets it.
fn names_of(window: &Window) -> WindowNames {
    let (app_id, title) = window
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
        .unwrap_or_default();
    WindowNames { app_id, title }
}

/// The size of the last configure the compositor sent the window's client,
/// if that configure gave one.
fn configured_size(window: &Window) -> Option<Size<i32, Logical>> {
    let toplevel = window.toplevel()?;
    with_states(toplevel.wl_surface(), |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|data| data.lock().ok())
            .and_then(|data| data.current_server_state().size)
    })
}
