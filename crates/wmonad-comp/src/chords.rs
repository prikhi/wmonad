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

/// Why a list of modifier names is no mod.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModError {
    /// A name that is no modifier, or an empty one between two `+`.
    #[error("'{0}' is no modifier: use super, alt or ctrl, joined by +, such as super+alt")]
    Unknown(String),
    /// Shift, which the quit chord adds to mod.
    #[error(
        "shift cannot be in mod, since the quit chord is mod+shift+q: use super, alt or ctrl, joined by +"
    )]
    Shift,
}

/// The mod that `text` names: modifier names joined by `+`, such as
/// `super+alt`, in any case. A name given twice counts once.
///
/// # Errors
///
/// Fails on a name that is no modifier, or on shift.
pub fn parse_mod(text: &str) -> Result<Mods, ModError> {
    text.split('+').try_fold(Mods::default(), |mods, name| {
        match name.to_ascii_lowercase().as_str() {
            "super" => Ok(Mods { logo: true, ..mods }),
            "alt" => Ok(Mods { alt: true, ..mods }),
            "ctrl" => Ok(Mods { ctrl: true, ..mods }),
            "shift" => Err(ModError::Shift),
            _ => Err(ModError::Unknown(name.to_owned())),
        }
    })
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

    /// The first restart chord, as a user writes it in the config: the
    /// modifier names joined by `+`, then the key, such as `super+alt+q`.
    /// `None` when no entry restarts the WM, or its key has no character
    /// or name to show.
    #[must_use]
    pub fn restart_chord(&self) -> Option<String> {
        self.entries
            .iter()
            .find(|(_, action)| matches!(action, ReservedAction::RestartWm(_)))
            .and_then(|(chord, _)| chord_text(chord))
    }
}

/// The chord as a user writes it in the config, or `None` when its key
/// has no character or name to show.
fn chord_text(chord: &Chord) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if chord.mods.logo {
        parts.push("super".to_owned());
    }
    if chord.mods.alt {
        parts.push("alt".to_owned());
    }
    if chord.mods.ctrl {
        parts.push("ctrl".to_owned());
    }
    if chord.mods.shift {
        parts.push("shift".to_owned());
    }
    let key = chord
        .key
        .key_char()
        .map(|ch| ch.to_string())
        .or_else(|| chord.key.name().map(str::to_owned))?;
    parts.push(key);
    Some(parts.join("+"))
}

impl ReservedChords {
    /// mod+q restarts the WM, queuing a build behind a running one, and
    /// mod+shift+q quits, with `modifier` as mod.
    #[must_use]
    pub fn with_mod(modifier: Mods) -> Self {
        let with_shift = Mods {
            shift: true,
            ..modifier
        };
        Self::new(vec![
            (
                Chord {
                    mods: modifier,
                    key: Keysym::q,
                },
                ReservedAction::RestartWm(BusyPolicy::Queue),
            ),
            (
                Chord {
                    mods: with_shift,
                    key: Keysym::q,
                },
                ReservedAction::Quit,
            ),
        ])
    }

    /// The chords of a session in a window on another desktop: Super+Alt
    /// as mod, because the host's window manager may take Super's chords
    /// before the window sees them, and plain Alt stays for the clients
    /// inside (#599).
    #[must_use]
    pub fn nested() -> Self {
        Self::with_mod(Mods {
            logo: true,
            alt: true,
            ..Mods::default()
        })
    }
}

impl Default for ReservedChords {
    /// The chords of a session that owns the keyboard: Super as mod.
    fn default() -> Self {
        Self::with_mod(Mods {
            logo: true,
            ..Mods::default()
        })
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

    fn held_with_alt(shift: bool) -> ModifiersState {
        ModifiersState {
            alt: true,
            ..held(true, shift)
        }
    }

    #[test]
    fn nested_super_alt_q_restarts_the_wm() {
        let table = ReservedChords::nested();
        assert_eq!(
            table.lookup(&held_with_alt(false), Keysym::q),
            Some(ReservedAction::RestartWm(BusyPolicy::Queue))
        );
    }

    #[test]
    fn nested_super_alt_shift_q_quits() {
        let table = ReservedChords::nested();
        assert_eq!(
            table.lookup(&held_with_alt(true), Keysym::q),
            Some(ReservedAction::Quit)
        );
    }

    #[test]
    fn nested_super_q_and_alt_q_reach_the_clients() {
        let table = ReservedChords::nested();
        let alt = ModifiersState {
            alt: true,
            ..ModifiersState::default()
        };
        assert_eq!(table.lookup(&held(true, false), Keysym::q), None);
        assert_eq!(table.lookup(&held(true, true), Keysym::q), None);
        assert_eq!(table.lookup(&alt, Keysym::q), None);
    }

    #[test]
    fn a_mod_is_names_joined_by_plus_in_any_case() {
        assert_eq!(
            parse_mod("Super+alt"),
            Ok(Mods {
                logo: true,
                alt: true,
                ..Mods::default()
            })
        );
        assert_eq!(
            parse_mod("ctrl"),
            Ok(Mods {
                ctrl: true,
                ..Mods::default()
            })
        );
        assert_eq!(
            parse_mod("alt+alt"),
            Ok(Mods {
                alt: true,
                ..Mods::default()
            })
        );
    }

    #[test]
    fn a_mod_refuses_unknown_names_empty_names_and_shift() {
        assert_eq!(parse_mod("meta"), Err(ModError::Unknown("meta".to_owned())));
        assert_eq!(
            parse_mod("super++alt"),
            Err(ModError::Unknown(String::new()))
        );
        assert_eq!(parse_mod("alt+shift"), Err(ModError::Shift));
    }

    #[test]
    fn a_table_with_alt_as_mod_restarts_on_alt_q() {
        let table = ReservedChords::with_mod(Mods {
            alt: true,
            ..Mods::default()
        });
        let alt = ModifiersState {
            alt: true,
            ..ModifiersState::default()
        };
        assert_eq!(
            table.lookup(&alt, Keysym::q),
            Some(ReservedAction::RestartWm(BusyPolicy::Queue))
        );
    }

    #[test]
    fn the_restart_chord_renders_as_a_user_writes_it() {
        assert_eq!(
            ReservedChords::default().restart_chord(),
            Some("super+q".to_owned())
        );
        assert_eq!(
            ReservedChords::nested().restart_chord(),
            Some("super+alt+q".to_owned())
        );
        assert_eq!(
            ReservedChords::with_mod(Mods {
                alt: true,
                ..Mods::default()
            })
            .restart_chord(),
            Some("alt+q".to_owned())
        );
        assert_eq!(
            ReservedChords::with_mod(Mods {
                ctrl: true,
                alt: true,
                ..Mods::default()
            })
            .restart_chord(),
            Some("alt+ctrl+q".to_owned())
        );
        let custom = ReservedChords::new(vec![(
            Chord {
                mods: Mods {
                    alt: true,
                    ..Mods::default()
                },
                key: Keysym::r,
            },
            ReservedAction::RestartWm(BusyPolicy::Abort),
        )]);
        assert_eq!(custom.restart_chord(), Some("alt+r".to_owned()));
        // The first restart entry wins.
        let two = ReservedChords::new(vec![
            (
                Chord {
                    mods: Mods {
                        alt: true,
                        ..Mods::default()
                    },
                    key: Keysym::r,
                },
                ReservedAction::RestartWm(BusyPolicy::Queue),
            ),
            (
                Chord {
                    mods: Mods::default(),
                    key: Keysym::q,
                },
                ReservedAction::RestartWm(BusyPolicy::Queue),
            ),
        ]);
        assert_eq!(two.restart_chord(), Some("alt+r".to_owned()));
    }

    #[test]
    fn a_table_with_no_restart_chord_renders_none() {
        assert_eq!(ReservedChords::new(Vec::new()).restart_chord(), None);
        let quit_only = ReservedChords::new(vec![(
            Chord {
                mods: Mods {
                    logo: true,
                    shift: true,
                    ..Mods::default()
                },
                key: Keysym::q,
            },
            ReservedAction::Quit,
        )]);
        assert_eq!(quit_only.restart_chord(), None);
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
