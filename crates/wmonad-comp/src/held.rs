//! What the compositor holds of its outputs and windows, as the control
//! socket's `dump-state` and the tests' text snapshot both read it, in
//! wmonad's own types. The protocols' adapters fill them in.

use smithay::utils::{Logical, Rectangle, Size};

/// An output and its place in the global space, which it lacks while it is
/// out of the space.
pub(crate) struct HeldOutput {
    pub(crate) name: String,
    pub(crate) place: Option<Rectangle<i32, Logical>>,
}

/// A window's names, as its client set them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WindowNames {
    /// The app id, absent until the client sets it.
    pub(crate) app_id: Option<String>,
    /// The title, absent until the client sets it.
    pub(crate) title: Option<String>,
}

/// A window, its client's names for it, its place in the global space, the
/// size the compositor last configured, and whether it has the keyboard.
pub(crate) struct HeldWindow {
    pub(crate) names: WindowNames,
    pub(crate) place: Option<Rectangle<i32, Logical>>,
    /// The size of the last configure the compositor sent, if that
    /// configure gave one.
    pub(crate) configured: Option<Size<i32, Logical>>,
    pub(crate) focused: bool,
}
