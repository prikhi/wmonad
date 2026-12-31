//! A client's disconnect is logged: a protocol error at warn, with what
//! the client broke, and a connection it closed at debug. A test binary of
//! its own, since it captures the log (`wmonad_test_support::log::capture`).

use test_assert::{assert_err, assert_len, assert_matches, assert_none, assert_one, assert_some};
use wayland_client::protocol::wl_compositor;
use wayland_protocols::wp::viewporter::client::wp_viewporter;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{Level, Value};
use wmonad_test_support::client::Client;
use wmonad_test_support::log::{capture, field};

#[test]
fn a_client_that_breaks_the_protocol_is_logged_at_warn_with_what_it_broke() {
    let mut received = None;
    let records = capture("debug", || {
        let mut headless = Headless::new(1).expect("headless");
        let mut client = Client::connect(&mut headless);
        let compositor: wl_compositor::WlCompositor = client.bind("wl_compositor");
        let viewporter: wp_viewporter::WpViewporter = client.bind("wp_viewporter");
        let queue = client.queue_handle();
        let surface = compositor.create_surface(&queue, ());
        // A negative destination is the error (wp_viewport.bad_value). A
        // second get_toplevel on one xdg_surface is none: Smithay refuses a
        // role only when the surface holds another.
        viewporter
            .get_viewport(&surface, &queue, ())
            .set_destination(-2, 5);
        surface.commit();
        // The client's dispatch fails with the error it was sent; that is
        // the point here.
        let refused = client.try_exchange(&mut headless);
        assert_err!("the bad destination was refused", refused);
        received = client.protocol_error();
        drop(client);
        headless
            .dispatch()
            .expect("the dispatch after the client left");
    });
    let error = assert_some!("the protocol error the client was sent", received);
    let warnings: Vec<_> = records
        .iter()
        .map(|record| record.draft())
        .filter(|draft| {
            draft.level == Level::Warn
                && draft.message == "a client broke the protocol and was disconnected"
        })
        .collect();
    let warning = assert_one!("the warnings of the broken protocol", &warnings);
    assert_eq!(
        assert_some!("the warning's interface", field(warning, "interface")),
        &Value::Text("wp_viewport".to_owned())
    );
    assert_eq!(
        assert_some!("the warning's code", field(warning, "code")),
        &Value::Uint(u64::from(error.code))
    );
    assert_matches!(
        "the warning's client",
        assert_some!("the warning's client", field(warning, "client")),
        Value::Text(_) => ()
    );
    // The error text is a field of its own, not the record's message.
    assert_eq!(
        assert_some!("the warning's error", field(warning, "error")),
        &Value::Text("negative or zero values in width or height".to_owned())
    );
    assert_none!("the warning's message field", field(warning, "message"));
    assert_eq!(
        assert_some!("the warning's object", field(warning, "object")),
        &Value::Uint(u64::from(error.object_id))
    );
}

#[test]
fn a_client_that_closes_its_connection_is_logged_at_debug_only() {
    let records = capture("debug", || {
        let mut headless = Headless::new(1).expect("headless");
        let mut client = Client::connect(&mut headless);
        client.exchange(&mut headless);
        drop(client);
        headless
            .dispatch()
            .expect("the dispatch after the client left");
    });
    // Positive control for the warning above: a clean close warns of nothing.
    let warnings: Vec<_> = records
        .iter()
        .filter(|record| record.draft().level == Level::Warn)
        .collect();
    assert_len!("the warnings of a clean close", 0, &warnings);
    let closed: Vec<_> = records
        .iter()
        .map(|record| record.draft())
        .filter(|draft| draft.message == "a client disconnected")
        .collect();
    let closed = assert_one!("the records of the closed connection", &closed);
    let _client = assert_some!("the closed record's client", field(closed, "client"));
}
