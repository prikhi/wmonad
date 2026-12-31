//! The global that only a backend that draws offers: the nested
//! compositor, on Xvfb with Mesa's software renderer, advertises
//! `zwp_linux_dmabuf_v1` at its row's version with its renderer's formats,
//! which the headless backend, with no renderer, never does.

use std::time::Duration;

use test_assert::{assert_that, hint};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1;
use wmonad_comp::protocols::ROWS;
use wmonad_test_support::binary::{Binary, wayland_socket};
use wmonad_test_support::xvfb::Xvfb;

/// How long a start or a reply may take: far above what each takes, and
/// all of them together below the harness's 30 s for a `waits_` test.
const WAIT: Duration = Duration::from_secs(10);

#[test]
fn waits_the_nested_compositor_offers_dmabufs_in_its_renderer_s_formats() {
    let xvfb = Xvfb::start(WAIT);
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .arg("--nested")
            .env("DISPLAY", xvfb.display())
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
    });
    let socket = compositor.socket(WAIT);
    let mut client =
        compositor.connect_waiting(&wayland_socket(&socket), WAIT, WAIT, || String::new());
    let row = ROWS
        .iter()
        .find(|row| row.interface == "zwp_linux_dmabuf_v1")
        .copied();
    let (_, version) = client.seen().global("zwp_linux_dmabuf_v1");
    assert_eq!(Some(version), row.map(|row| row.version));
    let _dmabuf: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 = client.bind("zwp_linux_dmabuf_v1");
    client.roundtrip();
    assert_that(
        &hint!("the formats the compositor imports"),
        &hint!("one or more"),
        &client.seen().dmabuf_formats.len(),
        |count| *count > 0,
    );
    drop(compositor);
}
