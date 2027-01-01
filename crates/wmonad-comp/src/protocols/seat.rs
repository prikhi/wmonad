//! `wl_seat`: the keyboard and the pointer, and which surface each one
//! reaches. Key events start in `crate::input`, which feeds them to this
//! seat's keyboard; the pointer's motion and buttons find their surface
//! here, and the WM's focus and warp reach the seat here
//! (`crate::focus`).

use smithay::backend::input::{
    AbsolutePositionEvent, ButtonState, Event, InputBackend, InputTime, PointerButtonEvent,
};
use smithay::desktop::{Window, WindowSurfaceType};
use smithay::input::keyboard::XkbConfig;
use smithay::input::pointer::{ButtonEvent, MotionEvent};
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{DisplayHandle, Resource};
use smithay::utils::{Logical, Point, SERIAL_COUNTER};
use smithay::wayland::pointer_constraints::PointerConstraintsHandler;
use smithay::wayland::selection::data_device::set_data_device_focus;
use smithay::wayland::selection::primary_selection::set_primary_focus;
use tracing::{debug, warn};
use wmonad_proto::generated::input::Point as WirePoint;

use super::{Origin, Phase, Row, Scope};
use crate::focus::Under;
use crate::state::Comp;

/// `wl_seat`'s row. Its version is Smithay's own.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "wl_seat",
    10,
    Scope::Session,
    Origin::Wayland,
    Phase::Stable,
);

/// A surface, and where it starts in the layout of the outputs.
type SurfaceAt = (WlSurface, Point<f64, Logical>);

/// Key repeat delay and rate sent to clients.
const REPEAT_DELAY_MS: i32 = 200;
const REPEAT_RATE: i32 = 25;

/// Advertise one seat, `seat0`, with a keyboard and a pointer, on
/// `display`.
pub(crate) fn global(
    display: &DisplayHandle,
) -> Result<(SeatState<Comp>, Seat<Comp>), smithay::input::keyboard::Error> {
    let mut state = SeatState::new();
    let mut seat = state.new_wl_seat(display, "seat0");
    seat.add_keyboard(XkbConfig::default(), REPEAT_DELAY_MS, REPEAT_RATE)?;
    seat.add_pointer();
    Ok((state, seat))
}

impl SeatHandler for Comp {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(|s| self.display_handle.get_client(s.id()).ok());
        set_data_device_focus(&self.display_handle, seat, client.clone());
        set_primary_focus(&self.display_handle, seat, client);
    }
}

// Smithay's pointer asks for the handler; the compositor advertises no
// pointer constraints global, so it has no row.
impl PointerConstraintsHandler for Comp {}

impl Comp {
    /// Move the pointer to where `event` puts it on the first output, as
    /// the user moved it.
    pub(crate) fn pointer_to<B: InputBackend, E: AbsolutePositionEvent<B>>(&mut self, event: &E) {
        let Some(geometry) = self
            .space
            .outputs()
            .next()
            .and_then(|o| self.space.output_geometry(o))
        else {
            return;
        };
        let location = event.position_transformed(geometry.size) + geometry.loc.to_f64();
        self.pointer_moved(location, Event::time(event));
    }

    /// Move the pointer to `location`, as the user moved it, and tell the
    /// surface under it. The WM hears of a move into another window, or
    /// onto the empty part of an output from elsewhere, unless a held
    /// button grabs the pointer; a WM whose version lacks the event is not
    /// told (`crate::wm::link`).
    pub(crate) fn pointer_moved(&mut self, location: Point<f64, Logical>, time: InputTime) {
        let dragging = self.pointer_dragging();
        let under = self.move_pointer(location, time);
        let entered = self.focusing.pointer_over(under);
        if dragging {
            return;
        }
        match entered {
            Some(Under::Window(id)) => self.pointer_entered(id),
            Some(Under::Output(name)) => self.pointer_entered_output(&name),
            None => {}
        }
    }

    /// Whether a held button drags the pointer: a grab holds it, or a button
    /// whose press stayed from the clients is held.
    fn pointer_dragging(&self) -> bool {
        self.seat.get_pointer().is_some_and(|p| p.is_grabbed()) || self.focusing.holds_swallowed()
    }

    /// Move the pointer to `location`, tell the surface under it, and give
    /// the window or the output's empty part under it.
    fn move_pointer(&mut self, location: Point<f64, Logical>, time: InputTime) -> Option<Under> {
        let (window, under) = self.under(location);
        if let Some(pointer) = self.seat.get_pointer() {
            let motion = MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            };
            pointer.motion(self, under, &motion);
            pointer.frame(self);
        }
        self.wm
            .pointer_at(crate::focus::point_of(location.x, location.y));
        window
    }

    /// What is under `location`: the window, if one with an id is there,
    /// else the empty part of the output there, if `location` is on one;
    /// and the surface with where it starts.
    fn under(&self, location: Point<f64, Logical>) -> (Option<Under>, Option<SurfaceAt>) {
        let found = self.space.element_under(location);
        let window = found
            .as_ref()
            .and_then(|(element, _)| self.windows.id_of(element))
            .map(Under::Window)
            .or_else(|| {
                self.space
                    .output_under(location)
                    .next()
                    .map(|output| Under::Output(output.name()))
            });
        let surface = found.and_then(|(element, at)| {
            element
                .surface_under(location - at.to_f64(), WindowSurfaceType::ALL)
                .map(|(surface, offset)| (surface, (offset + at).to_f64()))
        });
        (window, surface)
    }

    /// Put the pointer at `to`, as the WM's warp asks. A point on no output
    /// is refused, and a warp during a drag is dropped, as xmonad-contrib's
    /// `updatePointer` skips one. The WM hears no enter of the window it lands in, since
    /// only the user's moves tell it, and the cycle's `pointer_settled`
    /// then takes that window as the one under the pointer.
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: Smithay's InputTime::now, which moves onto the compositor's clock with #56"
    )]
    pub(crate) fn warp_pointer(&mut self, to: WirePoint) {
        let location: Point<f64, Logical> = (f64::from(to.x), f64::from(to.y)).into();
        let on_an_output = self.space.outputs().any(|output| {
            self.space
                .output_geometry(output)
                .is_some_and(|g| g.to_f64().contains(location))
        });
        if !on_an_output {
            warn!(
                x = to.x,
                y = to.y,
                "the WM warped the pointer off every output; it stays"
            );
            return;
        }
        if self.pointer_dragging() {
            debug!(
                x = to.x,
                y = to.y,
                "the WM warped the pointer during a drag; it stays"
            );
            return;
        }
        self.move_pointer(location, InputTime::now());
    }

    /// Tell the pointer which surface is under it after the windows moved or
    /// changed size, as a cycle's layout moves them, or a client draws a new
    /// size, under a still pointer. That is no enter, so the WM is not told.
    /// A window that closed leaves the pointer over what was under it.
    /// While a grab holds the pointer, as a drag does, its client hears no
    /// motion: the grab keeps the pointer's surface, and only the record of
    /// the window under it changes.
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: Smithay's InputTime::now, which moves onto the compositor's clock with #56"
    )]
    pub(crate) fn pointer_settled(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let location = pointer.current_location();
        let (window, under) = self.under(location);
        if !pointer.is_grabbed() && under.map(|(surface, _)| surface) != pointer.current_focus() {
            self.move_pointer(location, InputTime::now());
        }
        self.focusing.pointer_over(window);
    }

    /// Keep what is under the still pointer once a window closed, so that
    /// the next move over the empty part of the output it left is no enter:
    /// the window closing, not the user, changed what is under it. The
    /// closed window has left the space already, so the record takes the
    /// window or the output's empty part it covered.
    pub(crate) fn pointer_left_closed(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let (under, _) = self.under(pointer.current_location());
        self.focusing.pointer_over(under);
    }

    /// Give the keyboard to the open window `id`, or to no window, as the
    /// WM's `Focus` command says. False when no open window has that id;
    /// the keyboard then stays where it is.
    pub(crate) fn give_keyboard(&mut self, id: Option<u64>) -> bool {
        let surface = match id {
            None => None,
            Some(id) => match self.windows.get(id).and_then(Window::toplevel) {
                Some(toplevel) => Some(toplevel.wl_surface().clone()),
                None => return false,
            },
        };
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        }
        true
    }

    /// Send a pointer button to the surface under the pointer, from
    /// `event`.
    pub(crate) fn button<B: InputBackend, E: PointerButtonEvent<B>>(&mut self, event: &E) {
        self.pointer_button(event.button_code(), event.state(), Event::time(event));
    }

    /// Send the press or release of `button` to the surface under the
    /// pointer. A press that no grab holds tells a WM that owns the focus
    /// which window the user clicked, or which output's empty part, and
    /// stays from that window's program
    /// when the WM's last `Focus` says a click there only focuses; its
    /// release stays too. With no such WM, the press raises the window
    /// under the pointer and gives it the keyboard. The release that ends
    /// a drag gives the pointer to the surface now under it, which tells
    /// the WM of no enter.
    pub(crate) fn pointer_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        if state == ButtonState::Pressed && !pointer.is_grabbed() {
            let location = pointer.current_location();
            if self.wm_owns_focus() {
                match self.under(location).0 {
                    Some(Under::Window(id)) => {
                        self.pointer_clicked(id);
                        if self.focusing.swallows(id) {
                            debug!(button, "a click that only focuses stays from its window");
                            self.focusing.swallow(button);
                            return;
                        }
                    }
                    Some(Under::Output(name)) => self.pointer_clicked_output(&name),
                    None => {}
                }
            } else if let Some((window, _)) = self.space.element_under(location) {
                let window = window.clone();
                self.space.raise_element(&window, true);
                let surface = window.toplevel().map(|t| t.wl_surface().clone());
                if let Some(keyboard) = self.seat.get_keyboard() {
                    keyboard.set_focus(self, surface, serial);
                }
            }
        } else if state == ButtonState::Released && self.focusing.release_swallowed(button) {
            return;
        }
        let grabbed = pointer.is_grabbed();
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state,
                serial,
                time,
            },
        );
        pointer.frame(self);
        if grabbed && !pointer.is_grabbed() {
            self.pointer_settled();
        }
    }
}
