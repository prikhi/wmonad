//! Who decides which window has the keyboard, and what the user's pointer
//! tells the WM (`docs/architecture.md`, section 4.1).
//!
//! A WM whose agreed version has the `Focus` command owns the keyboard
//! focus. Each cycle it names the window that has the keyboard, and it
//! hears each window the user moves the pointer into and each window the
//! user clicks. A WM whose agreed version has the output's pointer events
//! also hears each output whose empty part the user moves the pointer onto
//! or clicks: the part where no window is. A warp, or a window that moves
//! under a still pointer, is no enter, so a WM that warps the pointer never
//! hears its own warp. With no
//! such WM joined, the compositor keeps its own rule: a new window and a
//! clicked window take the keyboard, and a click raises its window.

use wmonad_proto::generated::input::{Focus, Point};
use wmonad_proto::generated::session::Command;

use crate::state::Comp;

/// The minor version that brought the `Focus` command, and the pointer's
/// events with it.
pub(crate) const FOCUS_SINCE: u32 = Command::Focus(Focus {
    window: None,
    click_just_focuses: false,
})
.since();

/// What is under the pointer, as the WM hears of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Under {
    /// The window with this id.
    Window(u64),
    /// The empty part of the output with this name: a part where no window
    /// is.
    Output(String),
}

/// What the compositor keeps of the focus and the pointer between events.
#[derive(Debug, Default)]
pub(crate) struct Focusing {
    /// The window the joined WM's last `Focus` command gave the keyboard,
    /// if it named one.
    named: Option<u64>,
    /// Whether that command said that a click on another window only
    /// focuses.
    click_just_focuses: bool,
    /// The window or the empty part of an output under the pointer, as the
    /// user's last move, a warp, the last cycle's layout or a closed window
    /// left it. None when the pointer is on no output.
    under_pointer: Option<Under>,
    /// The buttons whose press stayed from the clients, so that their
    /// release does too.
    swallowed: Vec<u32>,
}

impl Focusing {
    /// Keep what the joined WM's `Focus` command says.
    pub(crate) const fn named_by(&mut self, focus: &Focus) {
        self.named = focus.window;
        self.click_just_focuses = focus.click_just_focuses;
    }

    /// Forget what the WM before said, as a new WM joins. The pointer stays
    /// where it is, and a held button whose press stayed from the clients
    /// keeps its release from them, since no client saw the press.
    pub(crate) const fn wm_joined(&mut self) {
        self.named = None;
        self.click_just_focuses = false;
    }

    /// Whether a press on `window` stays from its program: the WM's last
    /// command says that a click only focuses, and `window` is not the
    /// window it gave the keyboard.
    pub(crate) fn swallows(&self, window: u64) -> bool {
        self.click_just_focuses && self.named != Some(window)
    }

    /// Keep the press of `button` from the clients, so that its release
    /// stays from them too.
    pub(crate) fn swallow(&mut self, button: u32) {
        self.swallowed.push(button);
    }

    /// Whether a button whose press stayed from the clients is held, which
    /// is a drag as a held button that reached them is.
    pub(crate) const fn holds_swallowed(&self) -> bool {
        !self.swallowed.is_empty()
    }

    /// Whether the release of `button` stays from the clients, because its
    /// press did. The press is forgotten then.
    pub(crate) fn release_swallowed(&mut self, button: u32) -> bool {
        let Some(at) = self.swallowed.iter().position(|b| *b == button) else {
            return false;
        };
        self.swallowed.swap_remove(at);
        true
    }

    /// The pointer is over `under` now, or on no output. What it entered,
    /// if that is another window or output part than before.
    pub(crate) fn pointer_over(&mut self, under: Option<Under>) -> Option<Under> {
        let before = std::mem::replace(&mut self.under_pointer, under.clone());
        under.filter(|_| before != self.under_pointer)
    }
}

impl Comp {
    /// Whether the joined WM owns the keyboard focus: one is joined, and its
    /// agreed version has the `Focus` command.
    pub(crate) fn wm_owns_focus(&self) -> bool {
        self.joined_wm()
            .is_some_and(|session| session.ack().minor >= FOCUS_SINCE)
    }
}

/// The point of the protocol nearest to a place in the layout of the
/// outputs, to the whole pixel.
#[expect(
    clippy::cast_possible_truncation,
    reason = "each coordinate is rounded and clamped into the range of i32 first"
)]
pub(crate) fn point_of(x: f64, y: f64) -> Point {
    let whole = |at: f64| at.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
    Point {
        x: whole(x),
        y: whole(y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(window: Option<u64>, click_just_focuses: bool) -> Focusing {
        let mut focusing = Focusing::default();
        focusing.named_by(&Focus {
            window,
            click_just_focuses,
        });
        focusing
    }

    #[test]
    fn a_click_only_focuses_on_another_window_when_the_wm_says_so() {
        assert!(named(Some(1), true).swallows(2), "another window");
        assert!(named(None, true).swallows(2), "no window has the keyboard");
        assert!(
            !named(Some(1), true).swallows(1),
            "the window that has the keyboard"
        );
        assert!(
            !named(Some(1), false).swallows(2),
            "a WM that passes the click"
        );
        assert!(
            !Focusing::default().swallows(2),
            "before the WM said anything"
        );
    }

    #[test]
    fn a_new_wm_forgets_what_the_one_before_said_but_not_a_held_swallowed_button() {
        let mut focusing = named(Some(1), true);
        focusing.swallow(272);
        focusing.wm_joined();
        assert!(!focusing.swallows(2), "the click passes again");
        assert!(
            focusing.release_swallowed(272),
            "the release of a button held through the join, whose press no client saw"
        );
    }

    #[test]
    fn only_the_release_of_a_swallowed_press_stays() {
        let mut focusing = Focusing::default();
        focusing.swallow(272);
        assert!(!focusing.release_swallowed(273), "another button");
        assert!(focusing.release_swallowed(272), "the swallowed button");
        assert!(
            !focusing.release_swallowed(272),
            "its next release, whose press reached the client"
        );
    }

    #[test]
    fn an_enter_is_a_move_into_another_window_or_output_part() {
        let mut focusing = Focusing::default();
        let window = |id| Some(Under::Window(id));
        let output = |name: &str| Some(Under::Output(name.to_owned()));
        assert_eq!(
            focusing.pointer_over(window(1)),
            window(1),
            "the first window"
        );
        assert_eq!(focusing.pointer_over(window(1)), None, "a move inside it");
        assert_eq!(focusing.pointer_over(None), None, "a move off every output");
        assert_eq!(focusing.pointer_over(window(1)), window(1), "back into it");
        assert_eq!(
            focusing.pointer_over(window(2)),
            window(2),
            "another window"
        );
        assert_eq!(
            focusing.pointer_over(output("one")),
            output("one"),
            "an output's empty part"
        );
        assert_eq!(
            focusing.pointer_over(output("one")),
            None,
            "a move inside that part"
        );
        assert_eq!(
            focusing.pointer_over(output("two")),
            output("two"),
            "another output's empty part"
        );
    }

    #[test]
    fn a_place_rounds_to_the_nearest_whole_pixel_and_clamps() {
        assert_eq!(point_of(1.4, 2.6), Point { x: 1, y: 3 });
        assert_eq!(point_of(-1.6, 1e12), Point { x: -2, y: i32::MAX });
    }
}
