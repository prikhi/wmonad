//! The keyboard focus and the pointer under a WM that owns the focus: the
//! WM's `Focus` command gives the keyboard, the user's enters and clicks
//! of windows and of an output's empty part reach the WM, and a warp or a
//! layout under a still pointer is no enter (`docs/architecture.md`,
//! section 4.1).

#![expect(
    clippy::expect_used,
    reason = "the test client's helpers are test code and should fail loudly"
)]

use test_assert::{assert_none, assert_some};
use wayland_client::protocol::{wl_seat, wl_surface::WlSurface};
use wmonad_comp::headless::Headless;
use wmonad_proto::generated::input::{
    Clicked, Entered, Focus, OutputClicked, OutputEntered, Point, WarpPointer,
};
use wmonad_proto::generated::outputs::Rect;
use wmonad_proto::generated::session::{Command, Event, ManageFinish, ManageStart};
use wmonad_proto::generated::version::MINOR;
use wmonad_proto::generated::windows::{Closed, SetGeometry};
use wmonad_test_support::client::{Client, DrawnWindow};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::wm::FakeWm;

/// The evdev code of the left button.
const LEFT_BUTTON: u32 = 272;

/// The minor version that brought the `Focus` command.
const FOCUS_SINCE: u32 = Command::Focus(Focus {
    window: None,
    click_just_focuses: false,
})
.since();

/// The first output's name.
const ONE: &str = "headless-1";

/// The second output's name. It sits right of the first, from 1920.
const TWO: &str = "headless-2";

/// The minor version that brought the events of an output's empty part.
fn output_since() -> u32 {
    Event::PointerEnteredOutput(OutputEntered {
        output: String::new(),
    })
    .since()
}

/// A compositor with one output, a fake WM that answered every cycle so
/// far, and a client with two drawn windows of 100 by 100: `left` at 0, 0
/// and `right` at 500, 0. The pointer is at 300, 300, on no window, and
/// the WM heard of that move onto the output's empty part.
struct TwoWindows {
    headless: Headless,
    wm: FakeWm,
    client: Client,
    left: Opened,
    right: Opened,
    /// How many cycles the test started by renaming a window.
    renames: u32,
}

/// A window the client opened, with its id.
struct Opened {
    id: u64,
    window: DrawnWindow,
}

/// [`TwoWindows`], with the fake WM agreed on `minor`.
#[track_caller]
fn two_windows_at(minor: u32) -> TwoWindows {
    two_windows_on(1, minor)
}

/// [`TwoWindows`] with a second output that shows no window, right of the
/// first, with the fake WM agreed on `minor`.
#[track_caller]
fn two_windows_beside_an_empty_output_at(minor: u32) -> TwoWindows {
    two_windows_on(2, minor)
}

/// [`TwoWindows`] on `outputs` outputs side by side, with the fake WM
/// agreed on `minor`. The windows are on the first.
#[track_caller]
fn two_windows_on(outputs: u32, minor: u32) -> TwoWindows {
    let mut headless = Headless::new(outputs).expect("headless");
    let mut wm = FakeWm::join_at(
        &mut headless,
        FakeClock::at(jiff::Timestamp::UNIX_EPOCH),
        minor,
    );
    headless.dispatch().expect("dispatch");
    answer(&mut wm, Vec::new());
    let mut client = Client::connect(&mut headless);
    let _seat: wl_seat::WlSeat = client.bind("wl_seat");
    client.exchange(&mut headless);
    let left = open_at(&mut client, &mut headless, &mut wm, 0, "left");
    let right = open_at(&mut client, &mut headless, &mut wm, 500, "right");
    let mut two = TwoWindows {
        headless,
        wm,
        client,
        left,
        right,
        renames: 0,
    };
    two.move_pointer(300.0, 300.0);
    if minor >= output_since() {
        assert_eq!(
            two.heard(),
            vec![output_entered(ONE)],
            "the move off the left window onto the output's empty part"
        );
    }
    two
}

/// Open a drawn window of the app `app`, and answer its cycle with a place
/// at `x`, 0.
#[track_caller]
fn open_at(
    client: &mut Client,
    headless: &mut Headless,
    wm: &mut FakeWm,
    x: i32,
    app: &str,
) -> Opened {
    let window = client.open_drawn_app(headless, app, (100, 100));
    let start: ManageStart = wm.read_message();
    let id = assert_some!("the window's opening", opened(&start.events));
    wm.send_message(&ManageFinish {
        seq: start.seq,
        commands: vec![place(id, x)],
        saved_state: None,
    });
    client.exchange(headless);
    Opened { id, window }
}

/// The id of the window that `events` open, if one does.
fn opened(events: &[Event]) -> Option<u64> {
    events.iter().find_map(|event| match event {
        Event::WindowOpened(opened) => Some(opened.window),
        _ => None,
    })
}

/// Answer the cycle the fake WM reads next with `commands`, and return it.
#[track_caller]
fn answer(wm: &mut FakeWm, commands: Vec<Command>) -> ManageStart {
    let start: ManageStart = wm.read_message();
    wm.send_message(&ManageFinish {
        seq: start.seq,
        commands,
        saved_state: None,
    });
    start
}

/// A command to place `window` at `x`, 0, the size of its buffer.
const fn place(window: u64, x: i32) -> Command {
    Command::SetGeometry(SetGeometry {
        window,
        rect: Rect {
            x,
            y: 0,
            width: 100,
            height: 100,
        },
    })
}

/// The `Focus` command that gives the keyboard to `window`.
const fn focus(window: Option<u64>, click_just_focuses: bool) -> Command {
    Command::Focus(Focus {
        window,
        click_just_focuses,
    })
}

/// The command that warps the pointer to `x`, `y`.
const fn warp(x: i32, y: i32) -> Command {
    Command::WarpPointer(WarpPointer { to: Point { x, y } })
}

impl TwoWindows {
    /// Send the WM's `commands` as the answer to a cycle that has nothing
    /// to do with the pointer, and let the client see what they did. A
    /// cycle needs an event, so the left window's title changes.
    #[track_caller]
    fn command(&mut self, commands: Vec<Command>) {
        self.renames += 1;
        self.left
            .window
            .toplevel
            .set_title(format!("rename {}", self.renames));
        self.exchange();
        answer(&mut self.wm, commands);
        self.exchange();
    }

    /// Move the pointer as the user does, and let the compositor start the
    /// cycle that tells the WM.
    #[track_caller]
    fn move_pointer(&mut self, x: f64, y: f64) {
        self.headless.pointer_to(x, y);
        self.exchange();
    }

    /// Click the left button where the pointer is, as the user does.
    #[track_caller]
    fn click(&mut self) {
        self.headless.button(LEFT_BUTTON, true);
        self.headless.button(LEFT_BUTTON, false);
        self.exchange();
    }

    #[track_caller]
    fn exchange(&mut self) {
        self.client.exchange(&mut self.headless);
    }

    /// The events of the cycle the WM reads next, which it answers with no
    /// command.
    #[track_caller]
    fn heard(&mut self) -> Vec<Event> {
        answer(&mut self.wm, Vec::new()).events
    }

    /// Whether the compositor started no cycle since the last one the WM
    /// read.
    #[track_caller]
    fn heard_nothing(&mut self) -> bool {
        self.headless.dispatch().expect("dispatch");
        !self.wm.has_input()
    }

    /// Move the pointer into the window at `x`, 50, and press the left
    /// button there, as the user starts a drag: what the WM heard of the
    /// press, after the enter.
    #[track_caller]
    fn press_at(&mut self, x: f64) -> Vec<Event> {
        self.move_pointer(x, 50.0);
        self.heard();
        self.headless.button(LEFT_BUTTON, true);
        self.exchange();
        self.heard()
    }

    /// Release the left button, as the user ends a drag.
    #[track_caller]
    fn release(&mut self) {
        self.headless.button(LEFT_BUTTON, false);
        self.exchange();
    }

    /// Answer a cycle with a warp to 550, 50 during a drag, then end the
    /// drag: where the pointer was after the warp.
    #[track_caller]
    fn warp_then_release(&mut self) -> (f64, f64) {
        self.command(vec![warp(550, 50)]);
        let at = self.headless.pointer();
        self.release();
        at
    }

    /// Move the pointer into the window at `x`, 50, and click it, as the
    /// user does: what the WM heard of the click, after the enter.
    #[track_caller]
    fn click_at(&mut self, x: f64) -> Vec<Event> {
        self.move_pointer(x, 50.0);
        self.heard();
        self.click();
        self.heard()
    }

    /// The buttons the client saw pressed and released, in order.
    fn clicks_seen(&self) -> (Vec<u32>, Vec<u32>) {
        let seen = self.client.seen();
        (seen.buttons.clone(), seen.buttons_released.clone())
    }

    /// The surface that has the keyboard, as the client heard it.
    const fn keyboard(&self) -> Option<&WlSurface> {
        self.client.seen().keyboard_focus.as_ref()
    }
}

/// The event of the user's move into `window`.
const fn entered(window: u64) -> Event {
    Event::PointerEntered(Entered { window })
}

/// The event of the user's click on `window`.
const fn clicked(window: u64) -> Event {
    Event::PointerClicked(Clicked { window })
}

/// The event of the user's move onto the empty part of the output `name`.
fn output_entered(name: &str) -> Event {
    Event::PointerEnteredOutput(OutputEntered {
        output: name.to_owned(),
    })
}

/// The event of the user's click on the empty part of the output `name`.
fn output_clicked(name: &str) -> Event {
    Event::PointerClickedOutput(OutputClicked {
        output: name.to_owned(),
    })
}

#[test]
fn waits_a_new_window_takes_the_keyboard_only_without_a_wm_that_owns_the_focus() {
    let owned = two_windows_at(FOCUS_SINCE);
    assert_none!(
        "the keyboard's surface under a WM that owns the focus",
        owned.keyboard()
    );
    // Positive control: under a WM whose version lacks the command, the
    // compositor keeps its own rule, and the newest window has the keyboard.
    let older = two_windows_at(FOCUS_SINCE - 1);
    assert_eq!(older.keyboard(), Some(&older.right.window.surface));
}

#[test]
fn waits_the_wm_s_focus_command_gives_the_keyboard_to_its_window_or_to_none() {
    let mut two = two_windows_at(MINOR);
    two.command(vec![focus(Some(two.left.id), false)]);
    assert_eq!(two.keyboard(), Some(&two.left.window.surface));
    insta::assert_snapshot!(two.headless.snapshot());
    two.command(vec![focus(Some(two.right.id), false)]);
    assert_eq!(two.keyboard(), Some(&two.right.window.surface));
    two.command(vec![focus(None, false)]);
    assert_none!(
        "the keyboard's surface after a focus on no window",
        two.keyboard()
    );
}

#[test]
fn waits_the_wm_hears_each_move_of_the_pointer_into_another_window_and_where_it_is() {
    let mut two = two_windows_at(MINOR);
    two.headless.pointer_to(50.0, 50.0);
    two.exchange();
    let start = answer(&mut two.wm, Vec::new());
    assert_eq!(start.events, vec![entered(two.left.id)]);
    assert_eq!(start.pointer, Some(Point { x: 50, y: 50 }));
    two.move_pointer(60.0, 70.0);
    assert!(two.heard_nothing(), "a move inside the window is no enter");
    two.move_pointer(300.0, 300.0);
    assert_eq!(
        two.heard(),
        vec![output_entered(ONE)],
        "a move off every window onto the output's empty part"
    );
    two.move_pointer(550.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.right.id)]);
}

#[test]
fn waits_an_older_wm_hears_no_pointer() {
    let mut older = two_windows_at(FOCUS_SINCE - 1);
    older.move_pointer(50.0, 50.0);
    older.click();
    assert!(older.heard_nothing(), "an enter and a click it cannot read");
}

#[test]
fn waits_a_move_with_a_button_held_is_no_enter() {
    let mut two = two_windows_at(MINOR);
    assert_eq!(two.press_at(50.0), vec![clicked(two.left.id)]);
    two.move_pointer(550.0, 50.0);
    assert!(two.heard_nothing(), "a drag into the other window");
    two.release();
    two.move_pointer(560.0, 60.0);
    assert!(
        two.heard_nothing(),
        "a move inside the window the drag ended in"
    );
    // Positive control: with no button held, the move back is an enter.
    two.move_pointer(50.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.left.id)]);
}

#[test]
fn waits_a_warp_puts_the_pointer_in_a_window_with_no_enter() {
    let mut two = two_windows_at(MINOR);
    two.command(vec![warp(550, 50)]);
    assert_eq!(two.headless.pointer(), (550.0, 50.0));
    assert!(two.heard_nothing(), "the warp's own move into a window");
    two.move_pointer(560.0, 60.0);
    assert!(
        two.heard_nothing(),
        "a move inside the window the warp put it in"
    );
    // Positive control: a move from there into the other window is one.
    two.move_pointer(50.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.left.id)]);
}

#[test]
fn waits_a_warp_off_every_output_leaves_the_pointer_where_it_is() {
    let mut two = two_windows_at(MINOR);
    two.command(vec![warp(5000, 5000)]);
    assert_eq!(two.headless.pointer(), (300.0, 300.0));
    // Positive control: a warp onto the output moves it.
    two.command(vec![warp(10, 20)]);
    assert_eq!(two.headless.pointer(), (10.0, 20.0));
}

#[test]
fn waits_a_window_the_layout_moves_under_a_still_pointer_is_no_enter() {
    let mut two = two_windows_at(MINOR);
    two.move_pointer(50.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.left.id)]);
    two.command(vec![place(two.left.id, 500), place(two.right.id, 0)]);
    assert!(
        two.heard_nothing(),
        "the right window moved under the pointer"
    );
    two.move_pointer(55.0, 55.0);
    assert!(two.heard_nothing(), "a move inside the window now under it");
    // Positive control: the move into the left window's new place is one.
    two.move_pointer(550.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.left.id)]);
}

#[test]
fn waits_a_click_that_only_focuses_stays_from_its_window_and_reaches_the_wm() {
    let mut two = two_windows_at(MINOR);
    two.command(vec![focus(Some(two.left.id), true)]);
    assert_eq!(two.click_at(550.0), vec![clicked(two.right.id)]);
    assert_eq!(two.clicks_seen(), (vec![], vec![]));
    assert_eq!(
        two.keyboard(),
        Some(&two.left.window.surface),
        "the click moved no keyboard focus: the WM gives it"
    );
    // Positive control: a click on the window that has the keyboard
    // reaches its program.
    assert_eq!(two.click_at(50.0), vec![clicked(two.left.id)]);
    assert_eq!(two.clicks_seen(), (vec![LEFT_BUTTON], vec![LEFT_BUTTON]));
}

#[test]
fn waits_a_click_on_another_window_reaches_its_program_when_the_wm_passes_it() {
    let mut two = two_windows_at(MINOR);
    two.command(vec![focus(Some(two.left.id), false)]);
    assert_eq!(two.click_at(550.0), vec![clicked(two.right.id)]);
    assert_eq!(two.clicks_seen(), (vec![LEFT_BUTTON], vec![LEFT_BUTTON]));
    assert_eq!(two.keyboard(), Some(&two.left.window.surface));
}

#[test]
fn waits_without_a_wm_that_owns_the_focus_a_click_gives_its_window_the_keyboard() {
    let mut older = two_windows_at(FOCUS_SINCE - 1);
    older.move_pointer(50.0, 50.0);
    older.click();
    assert_eq!(older.keyboard(), Some(&older.left.window.surface));
    assert_eq!(older.client.seen().buttons, vec![LEFT_BUTTON]);
}

#[test]
fn waits_a_window_that_grows_under_a_still_pointer_after_the_layout_is_no_enter() {
    let mut two = two_windows_at(MINOR);
    two.move_pointer(150.0, 50.0);
    assert!(two.heard_nothing(), "a move beside the left window");
    two.command(vec![Command::SetGeometry(SetGeometry {
        window: two.left.id,
        rect: Rect {
            x: 0,
            y: 0,
            width: 200,
            height: 100,
        },
    })]);
    // The client draws the new size after the configure, as clients do.
    two.client
        .draw_at_size(&mut two.headless, &two.left.window, (200, 100));
    assert!(
        two.heard_nothing(),
        "the left window grew under the pointer"
    );
    two.move_pointer(151.0, 51.0);
    assert!(
        two.heard_nothing(),
        "a move inside the window that grew under it"
    );
    // Positive control: a move off it and back is an enter.
    two.move_pointer(300.0, 300.0);
    assert_eq!(two.heard(), vec![output_entered(ONE)]);
    two.move_pointer(150.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.left.id)]);
}

#[test]
fn waits_a_warp_during_a_drag_is_dropped() {
    let mut two = two_windows_at(MINOR);
    assert_eq!(two.press_at(50.0), vec![clicked(two.left.id)]);
    assert_eq!(
        two.warp_then_release(),
        (50.0, 50.0),
        "a warp during the drag"
    );
    // Positive control: with no button held, the warp moves it.
    two.command(vec![warp(550, 50)]);
    assert_eq!(two.headless.pointer(), (550.0, 50.0));
}

#[test]
fn waits_a_drag_from_a_click_that_only_focuses_is_a_drag() {
    let mut two = two_windows_at(MINOR);
    two.command(vec![focus(Some(two.left.id), true)]);
    assert_eq!(two.press_at(550.0), vec![clicked(two.right.id)]);
    two.move_pointer(50.0, 50.0);
    assert!(two.heard_nothing(), "a drag into the other window");
    assert_eq!(
        two.warp_then_release(),
        (50.0, 50.0),
        "a warp during the drag"
    );
    assert_eq!(two.clicks_seen(), (vec![], vec![]), "the swallowed click");
    // Positive control: with no button held, the move back is an enter.
    two.move_pointer(550.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.right.id)]);
}

#[test]
fn waits_a_commit_during_a_drag_sends_the_dragged_client_no_motion() {
    let mut two = two_windows_at(MINOR);
    assert_eq!(two.press_at(50.0), vec![clicked(two.left.id)]);
    let before = two.client.seen().motions;
    two.move_pointer(300.0, 300.0);
    let dragged = two.client.seen().motions;
    // Positive control: the drag's own move reaches the dragged client.
    assert!(dragged > before, "the drag's move sent no motion");
    for _ in 0..10 {
        two.client
            .draw_at_size(&mut two.headless, &two.right.window, (100, 100));
    }
    assert_eq!(
        two.client.seen().motions,
        dragged,
        "the motions after ten commits of the other window during the drag"
    );
    two.release();
}

#[test]
fn waits_a_window_that_opens_under_a_still_pointer_is_no_enter() {
    let mut two = two_windows_at(MINOR);
    two.move_pointer(300.0, 50.0);
    assert!(two.heard_nothing(), "a move between the two windows");
    let third = open_at(
        &mut two.client,
        &mut two.headless,
        &mut two.wm,
        250,
        "third",
    );
    assert!(
        two.heard_nothing(),
        "the third window opened under the pointer"
    );
    two.move_pointer(301.0, 51.0);
    assert!(
        two.heard_nothing(),
        "a move inside the window that opened under it"
    );
    // Positive control: a move off it and back is an enter.
    two.move_pointer(300.0, 300.0);
    assert_eq!(two.heard(), vec![output_entered(ONE)]);
    two.move_pointer(300.0, 50.0);
    assert_eq!(two.heard(), vec![entered(third.id)]);
}

#[test]
fn waits_a_click_after_a_drag_reaches_the_window_the_drag_ended_over() {
    let mut two = two_windows_at(MINOR);
    assert_eq!(two.press_at(50.0), vec![clicked(two.left.id)]);
    two.move_pointer(550.0, 50.0);
    two.release();
    assert!(
        two.heard_nothing(),
        "the release over the window the drag ended in"
    );
    assert_eq!(
        two.client.seen().pointer_focus.as_ref(),
        Some(&two.right.window.surface),
        "the pointer's surface after the release"
    );
    two.click();
    assert_eq!(two.heard(), vec![clicked(two.right.id)]);
    assert_eq!(
        two.client.seen().pressed_on.last(),
        Some(&Some(two.right.window.surface.clone())),
        "the surface the click after the drag reached"
    );
}

#[test]
fn waits_a_click_after_a_drag_whose_window_moved_away_reaches_no_window() {
    let mut two = two_windows_at(MINOR);
    assert_eq!(two.press_at(50.0), vec![clicked(two.left.id)]);
    two.move_pointer(550.0, 50.0);
    two.command(vec![place(two.right.id, 800)]);
    two.release();
    assert!(two.heard_nothing(), "the release over no window");
    assert_none!(
        "the pointer's surface after the release",
        two.client.seen().pointer_focus.as_ref()
    );
    let presses = two.client.seen().buttons.len();
    two.click();
    assert_eq!(
        two.heard(),
        vec![output_clicked(ONE)],
        "a click on no window, on the output's empty part"
    );
    assert_eq!(
        two.client.seen().buttons.len(),
        presses,
        "the presses the client saw after a click on no window"
    );
}

#[test]
fn waits_a_move_onto_another_output_s_empty_part_enters_that_output_once() {
    let mut wide = two_windows_beside_an_empty_output_at(MINOR);
    wide.move_pointer(50.0, 50.0);
    assert_eq!(wide.heard(), vec![entered(wide.left.id)]);
    wide.move_pointer(2500.0, 500.0);
    assert_eq!(wide.heard(), vec![output_entered(TWO)]);
    wide.move_pointer(2600.0, 600.0);
    assert!(
        wide.heard_nothing(),
        "a move within that output's empty part"
    );
    // Positive control: the move back onto the first output's empty part is
    // one.
    wide.move_pointer(300.0, 300.0);
    assert_eq!(wide.heard(), vec![output_entered(ONE)]);
}

#[test]
fn waits_a_window_that_closes_under_a_still_pointer_enters_no_output() {
    let mut wide = two_windows_beside_an_empty_output_at(MINOR);
    wide.move_pointer(50.0, 50.0);
    assert_eq!(wide.heard(), vec![entered(wide.left.id)]);
    wide.left.window.toplevel.destroy();
    wide.exchange();
    // The user moves the pointer within where the window was, before the
    // WM answers the close.
    wide.move_pointer(51.0, 51.0);
    assert_eq!(
        wide.heard(),
        vec![Event::WindowClosed(Closed {
            window: wide.left.id
        })]
    );
    assert!(
        wide.heard_nothing(),
        "a move over the empty part the closed window left"
    );
    // Positive control: a move onto the other output's empty part is one.
    wide.move_pointer(2500.0, 500.0);
    assert_eq!(wide.heard(), vec![output_entered(TWO)]);
}

#[test]
fn waits_a_warp_onto_another_output_s_empty_part_is_no_enter() {
    let mut wide = two_windows_beside_an_empty_output_at(MINOR);
    wide.command(vec![warp(2500, 500)]);
    assert_eq!(wide.headless.pointer(), (2500.0, 500.0));
    assert!(
        wide.heard_nothing(),
        "the warp's own move onto the other output"
    );
    wide.move_pointer(2510.0, 510.0);
    assert!(
        wide.heard_nothing(),
        "a move within the empty part the warp put it on"
    );
    // Positive control: a move back onto the first output's empty part is
    // one.
    wide.move_pointer(300.0, 300.0);
    assert_eq!(wide.heard(), vec![output_entered(ONE)]);
}

#[test]
fn waits_a_drag_onto_another_output_s_empty_part_is_no_enter() {
    let mut wide = two_windows_beside_an_empty_output_at(MINOR);
    assert_eq!(wide.press_at(50.0), vec![clicked(wide.left.id)]);
    wide.move_pointer(2500.0, 500.0);
    assert!(wide.heard_nothing(), "a drag onto the other output");
    wide.release();
    wide.move_pointer(2510.0, 510.0);
    assert!(
        wide.heard_nothing(),
        "a move within the empty part the drag ended on"
    );
    // Positive control: with no button held, the move into the window is
    // an enter.
    wide.move_pointer(50.0, 50.0);
    assert_eq!(wide.heard(), vec![entered(wide.left.id)]);
}

#[test]
fn waits_a_click_on_an_output_s_empty_part_tells_the_wm() {
    let mut wide = two_windows_beside_an_empty_output_at(MINOR);
    wide.move_pointer(2500.0, 500.0);
    assert_eq!(wide.heard(), vec![output_entered(TWO)]);
    wide.click();
    assert_eq!(wide.heard(), vec![output_clicked(TWO)]);
    assert_eq!(wide.clicks_seen(), (vec![], vec![]), "no window to reach");
    // Positive control: a click on a window tells the WM of that window.
    assert_eq!(wide.click_at(50.0), vec![clicked(wide.left.id)]);
}

#[test]
fn waits_an_older_wm_hears_of_no_output_s_empty_part() {
    let mut older = two_windows_beside_an_empty_output_at(output_since() - 1);
    older.move_pointer(2500.0, 500.0);
    older.click();
    assert!(
        older.heard_nothing(),
        "an enter and a click of an output's empty part it cannot read"
    );
    // Positive control: it hears the enter of a window, which its version
    // has.
    older.move_pointer(50.0, 50.0);
    assert_eq!(older.heard(), vec![entered(older.left.id)]);
}

#[test]
fn waits_a_window_that_closes_over_another_under_a_still_pointer_is_no_enter_of_it() {
    let mut two = two_windows_at(MINOR);
    // The right window, mapped last, goes over the left one.
    two.command(vec![place(two.right.id, 0)]);
    two.move_pointer(50.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.right.id)]);
    two.right.window.toplevel.destroy();
    two.exchange();
    // The user moves the pointer within where the window was, before the
    // WM answers the close.
    two.move_pointer(51.0, 51.0);
    assert_eq!(
        two.heard(),
        vec![Event::WindowClosed(Closed {
            window: two.right.id
        })]
    );
    assert!(
        two.heard_nothing(),
        "a move over the window the closed one covered"
    );
    // Positive control: a move off it and back is an enter.
    two.move_pointer(300.0, 300.0);
    assert_eq!(two.heard(), vec![output_entered(ONE)]);
    two.move_pointer(50.0, 50.0);
    assert_eq!(two.heard(), vec![entered(two.left.id)]);
}
