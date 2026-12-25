//! Keys by name, for tests that press them, and a chord pressed on the
//! headless compositor.

use wmonad_comp::chords::ReservedAction;
use wmonad_comp::headless::Headless;

/// A key, by its evdev code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(u32);

impl Key {
    /// The evdev code, as `wl_keyboard` reports the key to a client.
    #[must_use]
    pub const fn evdev(self) -> u32 {
        self.0
    }

    /// The xkb keycode, the evdev code plus 8, as
    /// `Headless::key` takes it.
    #[must_use]
    pub const fn xkb(self) -> u32 {
        self.0 + 8
    }
}

/// The left Meta (Super) key, wmonad's default modifier.
pub const LEFT_META: Key = Key(125);
/// The left Shift key.
pub const LEFT_SHIFT: Key = Key(42);
/// The left Control key.
pub const LEFT_CTRL: Key = Key(29);
/// The left Alt key.
pub const LEFT_ALT: Key = Key(56);
/// Q, of the mod+q and mod+shift+q chords.
pub const Q: Key = Key(16);
/// R, for a chord a test binds.
pub const R: Key = Key(19);
/// A, a plain key no chord uses.
pub const A: Key = Key(30);
/// Enter.
pub const ENTER: Key = Key(28);

/// Press each of `mods` in turn, then `key`, and release them all in
/// reverse order, on `headless`. Returns the reserved action that the
/// press of `key` matched.
///
/// # Panics
///
/// When a press of a modifier, or a release, matches a reserved chord.
#[track_caller]
pub fn chord(headless: &mut Headless, mods: &[Key], key: Key) -> Option<ReservedAction> {
    for held in mods {
        assert_eq!(headless.key(held.xkb(), true), None, "a modifier's press");
    }
    let action = headless.key(key.xkb(), true);
    assert_eq!(headless.key(key.xkb(), false), None, "the key's release");
    for held in mods.iter().rev() {
        assert_eq!(
            headless.key(held.xkb(), false),
            None,
            "a modifier's release"
        );
    }
    action
}
