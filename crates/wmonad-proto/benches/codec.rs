//! Benchmarks of codec encode and decode (`docs/agents/testing.md`,
//! "Measuring"): a manage cycle's two frames, the compositor's
//! `ManageStart` and the WM's `ManageFinish`, each with one window and
//! with many, as `haskell/wmonad/bench/Main.hs` measures them. A frame is
//! encoded whole, and decoded from its bytes into the typed message. Each
//! decode is checked once against the message before it is measured; the
//! Haskell decode, unlike this one, times a comparison too.

use divan::counter::BytesCount;
use divan::{Bencher, black_box};
use wmonad_proto::frame::{encode_frame, take_frame};
use wmonad_proto::generated::outputs::Rect;
use wmonad_proto::generated::session::{Command, Event, FRAME_CAP, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::{Opened, Props, SetBorder, SetGeometry};
use wmonad_proto::wire::Framed;

fn main() {
    divan::main();
}

/// The value of `result`, or a panic that names `what` failed: a
/// benchmark that cannot run fails loudly, never measures nothing.
fn sure<T, E: std::fmt::Display>(what: &str, result: Result<T, E>) -> T {
    result.unwrap_or_else(|err| panic!("{what}: {err}"))
}

/// Windows in a cycle: one, and as many as a busy session opens at once.
const WINDOWS: [u64; 2] = [1, 64];

/// A cycle in which `windows` windows open.
fn start(windows: u64) -> ManageStart {
    ManageStart {
        seq: 9,
        now: 120_000,
        events: (1..=windows)
            .map(|window| {
                Event::WindowOpened(Opened {
                    window,
                    props: Props {
                        title: format!("Terminal {window} - ~/Projects/wmonad"),
                        app_id: "org.wezfurlong.wezterm".to_owned(),
                        x11: None,
                    },
                })
            })
            .collect(),
    }
}

/// The answer that places and borders each of `windows` windows.
fn finish(windows: u64) -> ManageFinish {
    ManageFinish {
        seq: 9,
        commands: (1..=windows)
            .flat_map(|window| {
                let rect = Rect {
                    x: 0,
                    y: sure("a row that fits an i32", i32::try_from(window * 20)),
                    width: 2560,
                    height: 20,
                };
                [
                    Command::SetGeometry(SetGeometry { window, rect }),
                    Command::SetBorder(SetBorder {
                        window,
                        shown: true,
                    }),
                ]
            })
            .collect(),
    }
}

/// Encode `message` into a frame, counting the frame's bytes.
fn encode<M: Framed + Sync>(bencher: Bencher<'_, '_>, message: &M) {
    let bytes = sure("encode the frame", encode_frame(message)).len();
    bencher
        .counter(BytesCount::new(bytes))
        .bench(|| sure("encode the frame", encode_frame(black_box(message))));
}

/// The message in the first frame of `bytes`.
fn decoded<M: Framed>(bytes: &[u8]) -> M {
    let taken = sure("take the frame", take_frame(FRAME_CAP, bytes));
    let (frame, _) = sure("a whole frame", taken.ok_or("only part of a frame"));
    sure("decode the message", frame.message::<M>())
}

/// Decode a frame of `message` back into an `M`, counting its bytes. The
/// decode must give `message` back before it is measured.
fn decode<M: Framed + Sync + PartialEq + std::fmt::Debug>(bencher: Bencher<'_, '_>, message: &M) {
    let bytes = sure("encode the frame", encode_frame(message));
    assert_eq!(&decoded::<M>(&bytes), message, "the frame's round trip");
    bencher
        .counter(BytesCount::of_slice(&bytes))
        .bench(|| decoded::<M>(black_box(&bytes)));
}

#[divan::bench(args = WINDOWS)]
fn encode_manage_start(bencher: Bencher<'_, '_>, windows: u64) {
    encode(bencher, &start(windows));
}

#[divan::bench(args = WINDOWS)]
fn decode_manage_start(bencher: Bencher<'_, '_>, windows: u64) {
    decode(bencher, &start(windows));
}

#[divan::bench(args = WINDOWS)]
fn encode_manage_finish(bencher: Bencher<'_, '_>, windows: u64) {
    encode(bencher, &finish(windows));
}

#[divan::bench(args = WINDOWS)]
fn decode_manage_finish(bencher: Bencher<'_, '_>, windows: u64) {
    decode(bencher, &finish(windows));
}
