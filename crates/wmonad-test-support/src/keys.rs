//! Keys by name, for tests that press them.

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
/// Q, of the mod+q and mod+shift+q chords.
pub const Q: Key = Key(16);
/// A, a plain key no chord uses.
pub const A: Key = Key(30);
/// Enter.
pub const ENTER: Key = Key(28);
