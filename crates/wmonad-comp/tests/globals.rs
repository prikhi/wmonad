//! The globals the compositor advertises to its clients, each tried by a
//! real Wayland client of the headless compositor in the same process.

use std::io::{Read as _, Write as _};

use test_assert::{assert_ok, assert_one, assert_some};
use wayland_client::Proxy as _;
use wayland_client::protocol::{wl_compositor, wl_seat};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1 as primary_manager,
    zwp_primary_selection_device_v1 as primary_device,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wmonad_comp::headless::Headless;
use wmonad_comp::protocols::{Backends, ROWS, Row, Scope};
use wmonad_test_support::client::Client;

/// The MIME type the tests' selections offer.
const TEXT: &str = "text/plain;charset=utf-8";

/// A client's primary selection device on its own seat.
fn primary_device_of(client: &Client) -> primary_device::ZwpPrimarySelectionDeviceV1 {
    let seat: wl_seat::WlSeat = client.bind("wl_seat");
    let manager: primary_manager::ZwpPrimarySelectionDeviceManagerV1 =
        client.bind("zwp_primary_selection_device_manager_v1");
    manager.get_device(&seat, &client.queue_handle(), ())
}

/// The interface and version of each global that `rows` says a client of
/// the headless backend sees with `outputs` outputs, sorted.
fn advertised(rows: &[Row], outputs: usize) -> Vec<(String, u32)> {
    let mut globals: Vec<(String, u32)> = rows
        .iter()
        .filter(|row| match row.backends {
            Backends::Every => true,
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

#[test]
fn the_primary_selection_of_the_focused_client_reaches_the_next_one() {
    let mut headless = Headless::new(1).expect("headless");
    let mut owner = Client::connect(&mut headless);
    let owner_device = primary_device_of(&owner);
    // A window takes the keyboard focus as it opens.
    owner.open_window(&mut headless);
    let manager: primary_manager::ZwpPrimarySelectionDeviceManagerV1 =
        owner.bind("zwp_primary_selection_device_manager_v1");
    let source = manager.create_source(&owner.queue_handle(), ());
    source.offer(TEXT.to_owned());
    owner_device.set_selection(Some(&source), 0);
    owner.exchange(&mut headless);

    let mut reader = Client::connect(&mut headless);
    let _reader_device = primary_device_of(&reader);
    reader.exchange(&mut headless);
    // Positive control: before it has the focus, the reader is offered nothing.
    assert_eq!(reader.seen().primary_selection_types(), None);
    reader.open_window(&mut headless);
    assert_eq!(
        reader.seen().primary_selection_types(),
        Some([TEXT.to_owned()].as_slice())
    );

    // The owner, no longer focused, cannot replace the selection.
    let other = manager.create_source(&owner.queue_handle(), ());
    other.offer("text/html".to_owned());
    owner_device.set_selection(Some(&other), 0);
    owner.exchange(&mut headless);
    reader.exchange(&mut headless);
    assert_eq!(
        reader.seen().primary_selection_types(),
        Some([TEXT.to_owned()].as_slice())
    );

    // The reader reads the text through a pipe that the owner writes.
    let offer = assert_some!(
        "the reader's primary selection offer",
        reader.seen().primary_selection.clone()
    );
    let (mut read_end, write_end) = assert_ok!("a pipe", std::io::pipe());
    offer.receive(TEXT.to_owned(), std::os::fd::AsFd::as_fd(&write_end));
    drop(write_end);
    reader.exchange(&mut headless);
    owner.exchange(&mut headless);
    let (mime, fd) = assert_one!("the owner's requests to send", owner.take_primary_sends());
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
    assert_eq!(reader.seen().primary_selection_types(), None);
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
