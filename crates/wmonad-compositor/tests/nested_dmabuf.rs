//! The global that only a backend that draws offers: the nested
//! compositor, on Xvfb with Mesa's software renderer, advertises
//! `zwp_linux_dmabuf_v1` at version 3 with its renderer's formats,
//! since the software renderer names no render node for a default
//! feedback, and logs why. The headless backend, with no renderer,
//! never offers it.

use std::time::Duration;

use rustix::process::Signal;
use test_assert::{assert_ok, assert_one, assert_some, assert_that, hint};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1;
use wmonad_comp::log::{Level, Value};
use wmonad_test_support::binary::{Binary, START_DEADLINE, wayland_socket};
use wmonad_test_support::clock::Budget;
use wmonad_test_support::log::{field, read_session_log, session_log_file};
use wmonad_test_support::xvfb::Xvfb;

/// How long a start, a reply or a Wayland round trip may take: far above
/// what each takes. Each wait is cut to what is left of the test's
/// [`Budget`]. Those waits and the exit wait after a failed one end below
/// the harness's 30 s for a `waits_` test.
const WAIT: Duration = Duration::from_secs(10);

/// How long a compositor whose wait failed may take to exit and say why,
/// before the test reads its stderr anyway.
const EXIT_WAIT: Duration = Duration::from_secs(5);

#[test]
fn waits_the_nested_compositor_offers_dmabufs_in_its_renderer_s_formats() {
    let scratch = assert_ok!("a scratch folder", tempfile::tempdir());
    let state = scratch.path().join("state");
    let budget = Budget::start();
    let xvfb = Xvfb::start(budget.up_to(WAIT));
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.env("XDG_STATE_HOME", &state);
        command.env("LIBGL_ALWAYS_SOFTWARE", "1");
        command.env("DISPLAY", xvfb.display());
        command.arg("--nested");
    });
    // Both sockets appear only once the window is open and the event
    // loop runs, so the Wayland connection is answered at once.
    let socket = compositor.socket(budget.up_to(START_DEADLINE));
    let mut client = compositor.connect_waiting(
        &wayland_socket(&socket),
        budget.up_to(WAIT),
        Budget::exit(EXIT_WAIT),
        String::new,
    );
    let (_, version) = client.seen().global("zwp_linux_dmabuf_v1");
    assert_eq!(
        version, 3,
        "the software renderer names no render node, so no default feedback"
    );
    let _dmabuf: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 = client.bind("zwp_linux_dmabuf_v1");
    compositor.with_failure_report(
        Budget::exit(EXIT_WAIT),
        || "the client bound zwp_linux_dmabuf_v1 and waits for its formats".to_owned(),
        || client.roundtrip_within(budget.up_to(WAIT)),
    );
    assert_that(
        &hint!("the formats the compositor imports"),
        &hint!("one or more"),
        &client.seen().dmabuf_formats.len(),
        |count| *count > 0,
    );
    drop(client);

    assert_ok!(
        "send SIGTERM to the compositor",
        compositor.signal(Signal::TERM)
    );
    let status = compositor
        .exited_within(budget.up_to(WAIT))
        .unwrap_or_else(|| {
            panic!(
                "the compositor did not exit after SIGTERM:\n{}",
                compositor.stderr()
            )
        });
    assert_that(
        &hint!("the compositor's exit, with its stderr").with(compositor.stderr()),
        &hint!("success"),
        &status,
        std::process::ExitStatus::success,
    );

    let records = read_session_log(&session_log_file(&state));
    let warnings: Vec<_> = records
        .iter()
        .filter(|draft| {
            draft.level == Level::Warn
                && draft.target.as_str() == "comp.protocols.linux_dmabuf"
                && draft.message == "offering dmabuf at version 3, with no default feedback"
        })
        .collect();
    let warning = assert_one!("one dmabuf fallback warning", warnings);
    let reason = assert_some!("the warning's reason", field(warning, "reason"));
    // On Xvfb with Mesa's llvmpipe, EGL names a device for the display
    // but its device extensions lack EGL_EXT_device_drm_render_node,
    // so the render node path step is the one that gives none.
    assert_eq!(
        reason,
        &Value::Text("the EGL device gave no render node path".to_owned()),
        "the software renderer names no render node path"
    );
    assert_some!("the warning's detail", field(warning, "detail"));
}
