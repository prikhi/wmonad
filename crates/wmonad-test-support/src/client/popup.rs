//! A client's side of xdg popups: a toplevel with a popup placed by a
//! positioner, and what the compositor tells the popup.

use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_positioner, xdg_wm_base};
use wmonad_comp::headless::Headless;

use super::{Client, Seen};

/// A popup a client opened on a toplevel of its own.
#[derive(Debug)]
pub struct OpenPopup {
    /// The popup.
    pub popup: xdg_popup::XdgPopup,
}

impl Client {
    /// A positioner for a popup of `size` whose top-left corner sits at the
    /// bottom-right corner of `anchor`, a rectangle x, y, width and height
    /// in its parent's surface, with no adjustment for the output's edges.
    #[must_use]
    #[track_caller]
    pub fn positioner(
        &self,
        size: (i32, i32),
        anchor: (i32, i32, i32, i32),
    ) -> xdg_positioner::XdgPositioner {
        let base: xdg_wm_base::XdgWmBase = self.bind("xdg_wm_base");
        let positioner = base.create_positioner(&self.queue.handle(), ());
        positioner.set_size(size.0, size.1);
        positioner.set_anchor_rect(anchor.0, anchor.1, anchor.2, anchor.3);
        positioner.set_anchor(xdg_positioner::Anchor::BottomRight);
        positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
        positioner
    }

    /// Open a toplevel, then a popup of it placed by `positioner`, and
    /// commit both.
    #[must_use]
    #[track_caller]
    pub fn open_popup(
        &mut self,
        headless: &mut Headless,
        positioner: &xdg_positioner::XdgPositioner,
    ) -> OpenPopup {
        let (_, parent, _) = self.create_xdg_toplevel(None);
        self.exchange(headless);
        let compositor: wayland_client::protocol::wl_compositor::WlCompositor =
            self.bind("wl_compositor");
        let base: xdg_wm_base::XdgWmBase = self.bind("xdg_wm_base");
        let queue = self.queue.handle();
        let surface = compositor.create_surface(&queue, ());
        let xdg = base.get_xdg_surface(&surface, &queue, ());
        let popup = xdg.get_popup(Some(&parent), positioner, &queue, ());
        surface.commit();
        self.exchange(headless);
        OpenPopup { popup }
    }
}

wayland_client::delegate_noop!(Seen: ignore xdg_positioner::XdgPositioner);

impl Dispatch<xdg_popup::XdgPopup, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } => state.popup_places.push((x, y, width, height)),
            xdg_popup::Event::Repositioned { token } => state.popup_repositions.push(token),
            _ => {}
        }
    }
}
