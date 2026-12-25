//! Reserved chords: key combinations the compositor handles itself, before
//! any client or the WM sees them, so they work while the WM is broken.

use smithay::input::keyboard::{Keysym, ModifiersState};

/// What a reserved chord asks the compositor to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservedAction {
    /// Rebuild the config and restart the window manager, with what a
    /// restart asked for while a build runs does.
    RestartWm(BusyPolicy),
    /// End the session.
    Quit,
}

/// What a restart asked for while a build of the config runs does: a
/// named choice of the restart action (the owner's ruling on #28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BusyPolicy {
    /// Build once more after the running build: mod+q's.
    #[default]
    Queue,
    /// End the running build, whose result then counts for nothing, and
    /// build again.
    Abort,
    /// Do nothing: the running build goes on.
    Ignore,
}

/// The modifier keys a chord needs held, all others released.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per modifier key, as in Smithay's ModifiersState"
)]
pub struct Mods {
    /// The logo (Super) key.
    pub logo: bool,
    /// The Shift key.
    pub shift: bool,
    /// The Control key.
    pub ctrl: bool,
    /// The Alt key.
    pub alt: bool,
}

impl Mods {
    /// True when exactly these modifiers are held.
    const fn held_in(self, state: &ModifiersState) -> bool {
        self.logo == state.logo
            && self.shift == state.shift
            && self.ctrl == state.ctrl
            && self.alt == state.alt
    }
}

/// A key combination: modifiers plus the key's keysym without modifiers
/// applied, so mod+shift+q is `q` with shift held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    /// The modifiers that must be held.
    pub mods: Mods,
    /// The key, as its unshifted keysym.
    pub key: Keysym,
}

/// The table of reserved chords. A config value can later replace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReservedChords {
    entries: Vec<(Chord, ReservedAction)>,
}

impl ReservedChords {
    /// A table with the given entries. A later entry for the same chord is
    /// never reached.
    #[must_use]
    pub const fn new(entries: Vec<(Chord, ReservedAction)>) -> Self {
        Self { entries }
    }

    /// The action for a key pressed with the given modifiers, if the
    /// combination is reserved.
    #[must_use]
    pub fn lookup(&self, state: &ModifiersState, key: Keysym) -> Option<ReservedAction> {
        self.entries
            .iter()
            .find(|(chord, _)| chord.key == key && chord.mods.held_in(state))
            .map(|(_, action)| *action)
    }
}

impl Default for ReservedChords {
    /// mod+q restarts the WM, queuing a build behind a running one, and
    /// mod+shift+q quits, with the logo key as mod.
    fn default() -> Self {
        let logo = Mods {
            logo: true,
            ..Mods::default()
        };
        let logo_shift = Mods {
            shift: true,
            ..logo
        };
        Self::new(vec![
            (
                Chord {
                    mods: logo,
                    key: Keysym::q,
                },
                ReservedAction::RestartWm(BusyPolicy::Queue),
            ),
            (
                Chord {
                    mods: logo_shift,
                    key: Keysym::q,
                },
                ReservedAction::Quit,
            ),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(logo: bool, shift: bool) -> ModifiersState {
        ModifiersState {
            logo,
            shift,
            ..ModifiersState::default()
        }
    }

    #[test]
    fn mod_q_restarts_the_wm_queuing_behind_a_running_build() {
        let table = ReservedChords::default();
        assert_eq!(
            table.lookup(&held(true, false), Keysym::q),
            Some(ReservedAction::RestartWm(BusyPolicy::Queue))
        );
    }

    #[test]
    fn mod_shift_q_quits() {
        let table = ReservedChords::default();
        assert_eq!(
            table.lookup(&held(true, true), Keysym::q),
            Some(ReservedAction::Quit)
        );
    }

    #[test]
    fn a_plain_q_is_not_reserved() {
        let table = ReservedChords::default();
        assert_eq!(table.lookup(&held(false, false), Keysym::q), None);
    }

    #[test]
    fn an_extra_modifier_is_not_the_chord() {
        let table = ReservedChords::default();
        let state = ModifiersState {
            logo: true,
            ctrl: true,
            ..ModifiersState::default()
        };
        assert_eq!(table.lookup(&state, Keysym::q), None);
    }

    #[test]
    fn a_replaced_table_is_used() {
        let table = ReservedChords::new(vec![(
            Chord {
                mods: Mods {
                    alt: true,
                    ..Mods::default()
                },
                key: Keysym::r,
            },
            ReservedAction::RestartWm(BusyPolicy::Abort),
        )]);
        let alt = ModifiersState {
            alt: true,
            ..ModifiersState::default()
        };
        assert_eq!(
            table.lookup(&alt, Keysym::r),
            Some(ReservedAction::RestartWm(BusyPolicy::Abort))
        );
        assert_eq!(table.lookup(&held(true, false), Keysym::q), None);
    }
}
