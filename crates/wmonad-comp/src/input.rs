//! Input from a backend: reserved chords first, then the focused client.

use smithay::backend::input::InputTime;
use smithay::backend::input::{
    AbsolutePositionEvent, ButtonState, Event, InputBackend, InputEvent, KeyState,
    KeyboardKeyEvent, PointerButtonEvent,
};
use smithay::desktop::WindowSurfaceType;
use smithay::input::keyboard::{FilterResult, Keycode};
use smithay::input::pointer::{ButtonEvent, MotionEvent};
use smithay::utils::SERIAL_COUNTER;
use tracing::{debug, info};

use crate::chords::ReservedAction;
use crate::state::Comp;

impl Comp {
    /// Handle one event from an input backend.
    pub(crate) fn process_input<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event } => {
                let time = Event::time(&event);
                if let Some(action) = self.key(event.key_code(), event.state(), time) {
                    self.act(action);
                }
            }
            InputEvent::PointerMotionAbsolute { event } => self.pointer_to(&event),
            InputEvent::PointerButton { event } => self.button(&event),
            _ => {}
        }
    }

    /// Feed one key to the keyboard. A press that matches a reserved chord
    /// never reaches a client, nor does its release; the chord's action
    /// is returned instead.
    pub(crate) fn key(
        &mut self,
        keycode: Keycode,
        state: KeyState,
        time: InputTime,
    ) -> Option<ReservedAction> {
        let keyboard = self.seat.get_keyboard()?;
        let serial = SERIAL_COUNTER.next_serial();
        keyboard
            .input::<Option<ReservedAction>, _>(
                self,
                keycode,
                state,
                serial,
                time,
                |comp, mods, sym| {
                    if state == KeyState::Released {
                        if let Some(i) = comp.suppressed.iter().position(|k| *k == keycode) {
                            comp.suppressed.swap_remove(i);
                            return FilterResult::Intercept(None);
                        }
                        return FilterResult::Forward;
                    }
                    let action = sym
                        .raw_latin_sym_or_raw_current_sym()
                        .and_then(|key| comp.chords.lookup(mods, key));
                    match action {
                        Some(action) => {
                            comp.suppressed.push(keycode);
                            FilterResult::Intercept(Some(action))
                        }
                        None => FilterResult::Forward,
                    }
                },
            )
            .flatten()
    }

    /// Release every key the keyboard holds, as if each were let go. The
    /// nested backend calls this when its window loses the host's focus,
    /// since the host then sends the releases to another window. A key
    /// that a reserved chord took stays hidden from clients.
    pub(crate) fn release_held_keys(&mut self, time: InputTime) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let mut held: Vec<Keycode> = keyboard.pressed_keys().into_iter().collect();
        held.sort_unstable_by_key(|k| k.raw());
        debug!(keys = held.len(), "releasing held keys");
        for keycode in held {
            let action = self.key(keycode, KeyState::Released, time);
            debug_assert!(action.is_none(), "a release never matches a chord");
        }
    }

    /// Carry out a reserved chord's action.
    pub(crate) fn act(&self, action: ReservedAction) {
        match action {
            ReservedAction::Quit => {
                info!("quit chord pressed, ending the session");
                self.loop_signal.stop();
            }
            ReservedAction::RestartWm => {
                info!("restart chord pressed; no WM runs yet");
            }
        }
    }

    fn pointer_to<B: InputBackend, E: AbsolutePositionEvent<B>>(&mut self, event: &E) {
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

    fn button<B: InputBackend, E: PointerButtonEvent<B>>(&mut self, event: &E) {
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
