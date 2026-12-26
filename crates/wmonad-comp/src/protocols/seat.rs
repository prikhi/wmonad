//! `wl_seat`: the keyboard and the pointer, and which surface each one
//! reaches. Key events start in `crate::input`, which feeds them to this
//! seat's keyboard; the pointer's motion and buttons find their surface
//! here.

use smithay::backend::input::{
    AbsolutePositionEvent, ButtonState, Event, InputBackend, PointerButtonEvent,
};
use smithay::desktop::WindowSurfaceType;
use smithay::input::keyboard::XkbConfig;
use smithay::input::pointer::{ButtonEvent, MotionEvent};
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{DisplayHandle, Resource};
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::pointer_constraints::PointerConstraintsHandler;
use smithay::wayland::selection::data_device::set_data_device_focus;
use smithay::wayland::selection::primary_selection::set_primary_focus;

use super::{Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `wl_seat`'s row. Its version is Smithay's own.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "wl_seat",
    10,
    Scope::Session,
    Origin::Wayland,
    Phase::Stable,
);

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
    /// Move the pointer to where `event` puts it on the first output, and
    /// tell the surface under it.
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
        let under = self.space.element_under(location).and_then(|(window, at)| {
            window
                .surface_under(location - at.to_f64(), WindowSurfaceType::ALL)
                .map(|(surface, offset)| (surface, (offset + at).to_f64()))
        });
        if let Some(pointer) = self.seat.get_pointer() {
            let motion = MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: Event::time(event),
            };
            pointer.motion(self, under, &motion);
            pointer.frame(self);
        }
    }

    /// Send a pointer button to the surface under the pointer. A press
    /// that no grab holds raises the window under the pointer and gives it
    /// the keyboard.
    pub(crate) fn button<B: InputBackend, E: PointerButtonEvent<B>>(&mut self, event: &E) {
        let (Some(pointer), Some(keyboard)) = (self.seat.get_pointer(), self.seat.get_keyboard())
        else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        if event.state() == ButtonState::Pressed && !pointer.is_grabbed() {
            let clicked = self
                .space
                .element_under(pointer.current_location())
                .map(|(window, _)| window.clone());
            if let Some(window) = clicked {
                self.space.raise_element(&window, true);
                let surface = window.toplevel().map(|t| t.wl_surface().clone());
                keyboard.set_focus(self, surface, serial);
            }
        }
        pointer.button(
            self,
            &ButtonEvent {
                button: event.button_code(),
                state: event.state(),
                serial,
                time: Event::time(event),
            },
        );
        pointer.frame(self);
    }
}
