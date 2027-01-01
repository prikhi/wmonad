//! The globals the compositor advertises to its clients, each tried by a
//! real Wayland client of the headless compositor in the same process.

use std::io::{Read as _, Write as _};
use std::time::Duration;

use jiff::Timestamp;
use test_assert::{assert_elem, assert_err, assert_ok, assert_one, assert_some};
use wayland_client::Proxy as _;
use wayland_client::protocol::{wl_compositor, wl_shm, wl_subcompositor};
use wayland_protocols::wp::presentation_time::client::wp_presentation;
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wmonad_comp::headless::Headless;
use wmonad_comp::protocols::{Backends, ROWS, Row, Scope};
use wmonad_test_support::client::{Client, Clipboard, DrawnWindow, Primary, Selection};
use wmonad_test_support::clock::FakeClock;

/// The MIME type the tests' selections offer.
const TEXT: &str = "text/plain;charset=utf-8";

/// The interface and version of each global that `rows` says a client of
/// the headless backend sees with `outputs` outputs, sorted.
fn advertised(rows: &[Row], outputs: usize) -> Vec<(String, u32)> {
    let mut globals: Vec<(String, u32)> = rows
        .iter()
        .filter(|row| match row.backends {
            Backends::Every => true,
            Backends::Rendering => false,
        })
        .flat_map(|row| {
            let count = match row.scope {
                Scope::Session => 1,
                Scope::EachOutput => outputs,
            };
            std::iter::repeat_n((row.interface.to_owned(), row.version), count)
        })
        .collect();
    globals.sort_unstable();
    globals
}

/// A client of the headless compositor with two outputs sees each row's
/// global at its version, a session row's once and an output row's once for
/// each output, and nothing else: a global with no row fails, and so does
/// a row with no global or a version Smithay changed.
#[test]
fn the_compositor_advertises_each_row_once_per_its_scope_and_nothing_else() {
    let mut headless = Headless::new(2).expect("headless");
    let client = Client::connect(&mut headless);
    let mut seen: Vec<(String, u32)> = client
        .seen()
        .globals
        .iter()
        .map(|(_, interface, version)| (interface.clone(), *version))
        .collect();
    seen.sort_unstable();
    assert_eq!(seen, advertised(&ROWS, 2));
    // Positive control: one output fewer is one `wl_output` fewer.
    assert_ne!(advertised(&ROWS, 2), advertised(&ROWS, 1));
}

/// The selection `S` of the focused client reaches the client that gets the
/// focus next, only the focused client may replace it, the reader reads it
/// through a pipe the owner writes, and it goes with its owner.
fn the_selection_of_the_focused_client_reaches_the_next_one<S: Selection>() {
    let mut headless = assert_ok!("a headless compositor", Headless::new(1));
    let mut owner = Client::connect(&mut headless);
    let owner_device = S::device(&owner);
    // A window takes the keyboard focus as it opens.
    owner.open_window(&mut headless);
    let source = S::source(&owner, TEXT);
    S::set(&owner_device, Some(&source));
    owner.exchange(&mut headless);

    let mut reader = Client::connect(&mut headless);
    let _reader_device = S::device(&reader);
    reader.exchange(&mut headless);
    // Positive control: before it has the focus, the reader is offered nothing.
    assert_eq!(S::seen(reader.seen()).types(), None);
    reader.open_window(&mut headless);
    assert_eq!(
        S::seen(reader.seen()).types(),
        Some([TEXT.to_owned()].as_slice())
    );

    // The owner, no longer focused, cannot replace the selection.
    let other = S::source(&owner, "text/html");
    S::set(&owner_device, Some(&other));
    owner.exchange(&mut headless);
    reader.exchange(&mut headless);
    assert_eq!(
        S::seen(reader.seen()).types(),
        Some([TEXT.to_owned()].as_slice())
    );

    // The reader reads the text through a pipe that the owner writes.
    let offer = assert_some!(
        "the reader's selection offer",
        S::seen(reader.seen()).selection.clone()
    );
    let (mut read_end, write_end) = assert_ok!("a pipe", std::io::pipe());
    S::receive(&offer, TEXT, std::os::fd::AsFd::as_fd(&write_end));
    drop(write_end);
    reader.exchange(&mut headless);
    owner.exchange(&mut headless);
    let (mime, fd) = assert_one!("the owner's requests to send", owner.take_sends::<S>());
    assert_eq!(mime, TEXT);
    let mut sent = std::fs::File::from(fd);
    assert_ok!("write the selection", sent.write_all(b"copied"));
    drop(sent);
    let mut text = String::new();
    assert_ok!("read the selection", read_end.read_to_string(&mut text));
    assert_eq!(text, "copied");

    // Once the owner is gone, so is its selection.
    drop(owner);
    reader.exchange(&mut headless);
    assert_eq!(S::seen(reader.seen()).types(), None);
}

#[test]
fn the_primary_selection_of_the_focused_client_reaches_the_next_one() {
    the_selection_of_the_focused_client_reaches_the_next_one::<Primary>();
}

#[test]
fn the_clipboard_of_the_focused_client_reaches_the_next_one() {
    the_selection_of_the_focused_client_reaches_the_next_one::<Clipboard>();
}

#[test]
fn a_viewport_takes_a_destination_and_refuses_a_negative_one() {
    let mut headless = Headless::new(1).expect("headless");
    for (width, height, refused) in [(200, 100, false), (-2, 5, true)] {
        let mut client = Client::connect(&mut headless);
        let compositor: wl_compositor::WlCompositor = client.bind("wl_compositor");
        let viewporter: wp_viewporter::WpViewporter = client.bind("wp_viewporter");
        let surface = compositor.create_surface(&client.queue_handle(), ());
        let viewport = viewporter.get_viewport(&surface, &client.queue_handle(), ());
        viewport.set_destination(width, height);
        surface.commit();
        let outcome = client.try_exchange(&mut headless);
        let error = client.protocol_error();
        assert_eq!(outcome.is_err(), refused, "{width}x{height}: {outcome:?}");
        assert_eq!(
            error.map(|error| (error.object_interface, error.code)),
            refused.then(|| (
                wp_viewport::WpViewport::interface().name.to_owned(),
                wp_viewport::Error::BadValue as u32
            )),
            "{width}x{height}"
        );
    }
}

/// Each `wl_output` global names its output and gives its mode, and the
/// xdg output of each places it in the global space: the headless outputs
/// stand side by side, the second to the right of the first.
#[test]
fn each_output_names_itself_and_its_xdg_output_places_it_beside_the_others() {
    let mut headless = Headless::new(2).expect("headless");
    let mut client = Client::connect(&mut headless);
    let outputs = client.bind_outputs();
    assert_eq!(outputs.len(), 2);
    client.ask_xdg_outputs();
    client.exchange(&mut headless);
    let heard: Vec<_> = client
        .seen()
        .outputs_heard
        .iter()
        .map(|o| {
            (
                o.name.clone(),
                o.mode,
                o.logical_position,
                o.logical_size,
                o.done > 0,
            )
        })
        .collect();
    assert_eq!(
        heard,
        [
            (
                Some("headless-1".to_owned()),
                Some((1920, 1080)),
                Some((0, 0)),
                Some((1920, 1080)),
                true
            ),
            (
                Some("headless-2".to_owned()),
                Some((1920, 1080)),
                Some((1920, 0)),
                Some((1920, 1080)),
                true
            ),
        ]
    );
}

/// A surface takes the subsurface role once: the first `get_subsurface`
/// for it is answered, and a second one is a protocol error.
#[test]
fn a_surface_becomes_a_subsurface_once_and_a_second_time_is_refused() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    let compositor: wl_compositor::WlCompositor = client.bind("wl_compositor");
    let subcompositor: wl_subcompositor::WlSubcompositor = client.bind("wl_subcompositor");
    let queue = client.queue_handle();
    let parent = compositor.create_surface(&queue, ());
    let child = compositor.create_surface(&queue, ());
    let _subsurface = subcompositor.get_subsurface(&child, &parent, &queue, ());
    child.commit();
    parent.commit();
    assert_ok!(
        "the exchange after the first",
        client.try_exchange(&mut headless)
    );
    // Positive control: the first one is no error.
    assert_eq!(client.protocol_error().map(|error| error.code), None);
    let _again = subcompositor.get_subsurface(&child, &parent, &queue, ());
    assert_err!(
        "the exchange after the second",
        client.try_exchange(&mut headless)
    );
    assert_eq!(
        client
            .protocol_error()
            .map(|error| (error.object_interface, error.code)),
        Some((
            wl_subcompositor::WlSubcompositor::interface()
                .name
                .to_owned(),
            wl_subcompositor::Error::BadSurface as u32
        ))
    );
}

/// A popup's first configure places it where its positioner says, against
/// its parent, and a reposition moves it there with the request's token.
#[test]
fn a_popup_lands_where_its_positioner_says_and_moves_when_repositioned() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    let positioner = client.positioner((100, 50), (10, 20, 1, 1));
    let opened = client.open_popup(&mut headless, &positioner);
    let moved = client.positioner((100, 50), (30, 40, 1, 1));
    opened.popup.reposition(&moved, 7);
    client.exchange(&mut headless);
    assert_eq!(
        client.seen().popup_places,
        [(11, 21, 100, 50), (31, 41, 100, 50)]
    );
    assert_eq!(client.seen().popup_repositions, [7]);
}

/// A headless compositor on a fake clock at the Unix epoch, with one
/// 60 Hz output, and the clock.
#[track_caller]
fn one_60_hz_output_on_a_fake_clock() -> (Headless, FakeClock) {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let mut headless = assert_ok!(
        "a headless compositor",
        Headless::with_clock(0, clock.clone())
    );
    headless.add_output_at(60_000);
    (headless, clock)
}

/// A client of `headless` that bound `wp_presentation` and opened a
/// drawn window, with the two.
#[track_caller]
fn presenting_client(
    headless: &mut Headless,
) -> (Client, wp_presentation::WpPresentation, DrawnWindow) {
    let mut client = Client::connect(headless);
    let presentation: wp_presentation::WpPresentation = client.bind("wp_presentation");
    let window = client.open_drawn_window_in(headless, (640, 480));
    (client, presentation, window)
}

/// Ask `window` for presentation feedback, draw its next frame, let
/// `present` present it, and hand the client what came back.
#[track_caller]
fn frame_presented_by(
    headless: &mut Headless,
    client: &mut Client,
    presentation: &wp_presentation::WpPresentation,
    window: &DrawnWindow,
    present: impl FnOnce(&mut Headless),
) {
    let _feedback = presentation.feedback(&window.surface, &client.queue_handle(), ());
    client.draw_next_frame(window);
    client.exchange(headless);
    present(headless);
    client.exchange(headless);
}

/// Ask `window` for presentation feedback, draw its next frame, and
/// present it on `output`, handing the client what came back.
#[track_caller]
fn present_once(
    headless: &mut Headless,
    client: &mut Client,
    presentation: &wp_presentation::WpPresentation,
    window: &DrawnWindow,
    output: &str,
) {
    let mut presented = false;
    frame_presented_by(headless, client, presentation, window, |headless| {
        presented = headless.present_output(output);
    });
    assert!(presented, "present a frame on {output}");
}

/// A frame's presentation feedback counts its output's refreshes on the
/// compositor's clock: a frame one refresh after the last is one past
/// it, however soon after it the frame was sent in real time, and a
/// frame three refreshes on is three past it.
#[test]
fn a_frame_s_refresh_count_is_the_output_s_refreshes_since_the_last_on_the_compositor_s_clock() {
    let (mut headless, clock) = one_60_hz_output_on_a_fake_clock();
    let (mut client, presentation, window) = presenting_client(&mut headless);
    let period = Duration::from_nanos(16_666_666);
    let mut counts = Vec::new();
    for refreshes in [1, 1, 3] {
        clock.advance(period * refreshes);
        present_once(
            &mut headless,
            &mut client,
            &presentation,
            &window,
            "headless-1",
        );
        let frame = assert_some!("the presented frame", client.seen().last_presented);
        counts.push(frame.seq);
    }
    assert_eq!(
        [counts[1] - counts[0], counts[2] - counts[1]],
        [1, 3],
        "the refreshes between the frames, from the counts {counts:?}"
    );
}

/// Ask `window` for presentation feedback of its next frame, move
/// `clock` on by `by`, and turn the loop, so the pacing presents the
/// refresh the clock is in; return the frame's refresh count.
#[track_caller]
fn paced_frame(
    headless: &mut Headless,
    client: &mut Client,
    clock: &FakeClock,
    presentation: &wp_presentation::WpPresentation,
    window: &DrawnWindow,
    by: Duration,
) -> u64 {
    let before = client.seen().presented;
    frame_presented_by(headless, client, presentation, window, |_| {
        clock.advance(by);
    });
    assert_eq!(client.seen().presented, before + 1, "one frame presented");
    assert_some!("the presented frame", client.seen().last_presented).seq
}

/// The pacing counts each presented frame's refresh on its output's own
/// grid, whose phase is the moment pacing began: a frame the loop got to
/// 12 ms late keeps its refresh's count, the next on time is one past it,
/// a frame after a stall of a second is past it by the refreshes of the
/// second, and the next is one past again.
#[test]
fn the_pacing_counts_a_late_frame_and_a_stall_by_the_refreshes_between() {
    let period = Duration::from_nanos(16_666_666);
    let (mut headless, clock) = one_60_hz_output_on_a_fake_clock();
    let (mut client, presentation, window) = presenting_client(&mut headless);
    // The grid's first refresh is at 21.667 ms, off the clock's multiples
    // of the period.
    clock.advance(Duration::from_millis(5));
    headless.pace().expect("pace the output");
    let (h, c, p, w) = (&mut headless, &mut client, &presentation, &window);
    let late = paced_frame(h, c, &clock, p, w, period + Duration::from_millis(12));
    let on_time = paced_frame(h, c, &clock, p, w, Duration::from_nanos(4_766_666));
    let after_stall = paced_frame(h, c, &clock, p, w, Duration::from_secs(1));
    let next = paced_frame(h, c, &clock, p, w, period);
    assert_eq!(
        [on_time - late, after_stall - on_time, next - after_stall],
        [1, 60, 1],
        "the refreshes between the frames, from the counts {:?}",
        [late, on_time, after_stall, next]
    );
}

/// An output's refresh reaches clients twice: in its `wl_output` mode,
/// and as the refresh period of the presentation feedback of a frame on it.
#[test]
fn an_output_s_refresh_reaches_its_mode_and_its_frames_presentation_feedback() {
    // 144 Hz, then a 60 Hz output as the positive control.
    for (refresh, period) in [(144_000, 6_944_444), (60_000, 16_666_666)] {
        let mut headless = Headless::new(0).expect("headless");
        headless.add_output_at(refresh);
        let mut client = Client::connect(&mut headless);
        let _outputs = client.bind_outputs();
        let presentation: wp_presentation::WpPresentation = client.bind("wp_presentation");
        let window = client.open_drawn_window_in(&mut headless, (640, 480));
        present_once(
            &mut headless,
            &mut client,
            &presentation,
            &window,
            "headless-1",
        );
        let heard = assert_one!(
            "the output the client heard of",
            &client.seen().outputs_heard
        );
        assert_eq!(
            heard.refresh,
            Some(refresh),
            "the output's mode at {refresh} mHz"
        );
        let frame = assert_some!("the presented frame", client.seen().last_presented);
        assert_eq!(
            frame.refresh,
            Duration::from_nanos(period),
            "the refresh at {refresh} mHz"
        );
    }
}

/// A frame of an output sends a frame callback only to the windows
/// on that output: a frame on the second output sends the window on
/// the first none, and a frame on the first sends it one. The
/// presentation feedback follows the output the window sits on, at
/// that output's period.
#[test]
fn each_output_presents_its_frames_at_its_own_rate() {
    let mut headless = Headless::new(0).expect("headless");
    headless.add_output_at(144_000);
    headless.add_output_at(60_000);
    let (mut client, presentation, window) = presenting_client(&mut headless);
    // Drain the first buffer's frame callback, so the presents below
    // send only the one callback each asks for.
    assert!(headless.present_output("headless-1"), "present headless-1");
    client.exchange(&mut headless);
    let frames_before = client.seen().frames;
    let presented_before = client.seen().presented;
    // Ask for feedback and draw one frame. Presenting only the
    // second output sends neither: the window sits on the first.
    let _feedback = presentation.feedback(&window.surface, &client.queue_handle(), ());
    client.draw_next_frame(&window);
    client.exchange(&mut headless);
    assert!(headless.present_output("headless-2"), "present headless-2");
    client.exchange(&mut headless);
    assert_eq!(
        client.seen().frames,
        frames_before,
        "a frame on the second output sends the window on the first no callback"
    );
    assert_eq!(
        client.seen().presented,
        presented_before,
        "a frame on the second output sends the window on the first no feedback"
    );
    // A frame on the first output sends it that one callback, and
    // its feedback is at that output's period.
    assert!(headless.present_output("headless-1"), "present headless-1");
    client.exchange(&mut headless);
    assert_eq!(
        client.seen().frames,
        frames_before + 1,
        "a frame on the first output sends the window on the first one callback"
    );
    assert_eq!(
        client.seen().presented,
        presented_before + 1,
        "a frame on the first output sends the window one feedback"
    );
    let first = assert_some!(
        "the feedback of the window on the first output",
        client.seen().presented_frames.get(presented_before)
    );
    assert_eq!(first.refresh, Duration::from_nanos(6_944_444));
    // With the first output gone the window's primary is the second
    // output, and a frame on the second sends it one callback, with
    // feedback at that output's period.
    assert!(headless.remove_output("headless-1"));
    present_once(
        &mut headless,
        &mut client,
        &presentation,
        &window,
        "headless-2",
    );
    assert_eq!(
        client.seen().frames,
        frames_before + 2,
        "a frame on the second output sends the window one callback once it is its primary"
    );
    let second = assert_some!(
        "the feedback of the window on the second output",
        client.seen().presented_frames.get(presented_before + 1)
    );
    assert_eq!(second.refresh, Duration::from_nanos(16_666_666));
    assert_eq!(
        client.seen().presented,
        presented_before + 2,
        "one feedback per frame on the window's primary output"
    );
}

/// `wl_shm` names the two pixel formats every compositor must take, the
/// ones a client's buffers in memory use.
#[test]
fn shared_memory_takes_the_two_formats_every_compositor_must() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    let _shm: wl_shm::WlShm = client.bind("wl_shm");
    client.exchange(&mut headless);
    for format in [wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888] {
        assert_elem!(
            "the formats wl_shm takes",
            &format,
            &client.seen().shm_formats
        );
    }
}
