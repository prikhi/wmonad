//! Input from a backend: reserved chords first, then the focused client.
//! The pointer's surfaces are the seat's adapter's
//! (`crate::protocols::seat`).

use smithay::backend::input::InputTime;
use smithay::backend::input::{Event, InputBackend, InputEvent, KeyState, KeyboardKeyEvent};
use smithay::input::keyboard::{FilterResult, Keycode};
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
    pub(crate) fn act(&mut self, action: ReservedAction) {
        match action {
            ReservedAction::Quit => {
                info!("quit chord pressed, ending the session");
                self.loop_signal.stop();
            }
            ReservedAction::RestartWm(busy) => self.restart_wm(busy),
        }
    }
}
