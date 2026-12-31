//! What the control socket logs, read as typed records through the shared
//! capture. It is a test binary of its own: tracing caches whether a log
//! line is wanted across all threads, so a line that other tests reach at
//! the same moment with no subscriber could be missed by a scoped capture.

use std::ffi::OsStr;

use test_assert::{assert_one, hint};
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{Level, Value};
use wmonad_test_support::log::capture;
use wmonad_test_support::socket::short_temp_dir;

/// The record a client or a test waits for: it names the socket's path in
/// a field, not only in its text.
#[test]
fn control_logs_where_it_listens_as_a_record() {
    let runtime = short_temp_dir();
    let mut headless = Headless::new(1).expect("headless");
    let mut path = None;
    let records = capture("info", || {
        path = Some(
            headless
                .listen_control(runtime.path(), OsStr::new("wayland-test"))
                .expect("control socket"),
        );
    });
    let path = path.expect("listening");
    let listening: Vec<_> = records
        .iter()
        .map(|record| record.draft())
        .filter(|draft| draft.message == "control socket listening")
        .collect();
    let listening = assert_one(
        &hint!("the records that the socket listens, among").with(format_args!("{records:?}")),
        listening,
    );
    assert_eq!(
        (listening.level, listening.target.as_str()),
        (Level::Info, "comp.control")
    );
    assert_eq!(
        listening.fields,
        [("path".to_owned(), Value::Text(path.display().to_string()))]
    );
}
