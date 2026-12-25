//! The text snapshot of what the compositor holds, which tests compare
//! (`docs/agents/testing.md`): each output, then the windows on it, with
//! their places and the keyboard focus.
//!
//! ```text
//! output headless-1 1920x1080
//!   win term#1 [0,0 960x1080]
//!   win term#2 [960,0 960x1080] focused
//! ```
//!
//! A window shows under the first output, in the compositor's order, that
//! holds its top-left corner, with its place inside that output, in
//! reading order: top to bottom, then left to right, and from the bottom of
//! the stack for windows at one place. Its size is the one the compositor
//! last sent its client, as the WM's layout set it, or the size it drew
//! when none was sent. Its name is its app id, `?` before the client sets
//! one, and its number counts the windows of this snapshot from 1, so the
//! compositor's own window ids never show. A window on no output shows
//! under `no output`, with its place in the global space. Each fact the
//! compositor learns later, such as tags, the layout or borders, adds its
//! own text.

use std::fmt::Write as _;

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle};

use crate::held::{HeldWindow, configured_size};
use crate::state::Comp;

/// The snapshot of what `comp` holds.
pub(crate) fn snapshot(comp: &Comp) -> String {
    let focus = comp
        .seat
        .get_keyboard()
        .and_then(|keyboard| keyboard.current_focus());
    let outputs: Vec<(String, Rectangle<i32, Logical>)> = comp
        .held_outputs()
        .into_iter()
        .filter_map(|output| output.place.map(|place| (output.name, place)))
        .collect();
    let mut placed: Vec<Vec<Shown<'_>>> = outputs.iter().map(|_| Vec::new()).collect();
    let mut unplaced = Vec::new();
    for held in comp.held_windows() {
        let Some(place) = held.place else {
            continue;
        };
        let shown = Shown { held, place };
        match outputs
            .iter()
            .position(|(_, output)| output.contains(place.loc))
        {
            Some(index) => placed[index].push(shown),
            None => unplaced.push(shown),
        }
    }
    let mut text = String::new();
    let mut number = 0;
    for ((name, output), windows) in outputs.iter().zip(placed) {
        // Writing to a `String` cannot fail.
        writeln!(text, "output {name} {}x{}", output.size.w, output.size.h).unwrap_or_default();
        write_windows(&mut text, &mut number, windows, output.loc, focus.as_ref());
    }
    if !unplaced.is_empty() {
        text.push_str("no output\n");
        write_windows(
            &mut text,
            &mut number,
            unplaced,
            Point::default(),
            focus.as_ref(),
        );
    }
    text
}

/// A window with a place in the global space.
struct Shown<'a> {
    held: HeldWindow<'a>,
    place: Rectangle<i32, Logical>,
}

/// Write one line for each of `windows`, in reading order, with places
/// from `origin`, numbered on from `number`.
fn write_windows(
    text: &mut String,
    number: &mut usize,
    mut windows: Vec<Shown<'_>>,
    origin: Point<i32, Logical>,
    focus: Option<&WlSurface>,
) {
    // A stable sort, so windows at one place keep their stacking order.
    windows.sort_by_key(|shown| (shown.place.loc.y, shown.place.loc.x));
    for Shown { held, place } in windows {
        *number += 1;
        let at = place.loc - origin;
        let size = configured_size(held.window).unwrap_or(place.size);
        let focused = held
            .window
            .toplevel()
            .is_some_and(|toplevel| focus == Some(toplevel.wl_surface()));
        writeln!(
            text,
            "  win {}#{number} [{},{} {}x{}]{}",
            held.app_id.as_deref().unwrap_or("?"),
            at.x,
            at.y,
            size.w,
            size.h,
            if focused { " focused" } else { "" }
        )
        .unwrap_or_default();
    }
}
