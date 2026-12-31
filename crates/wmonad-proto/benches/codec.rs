//! Benchmarks of codec encode and decode (`docs/agents/testing.md`,
//! "Measuring"): a manage cycle's two frames, the compositor's
//! `ManageStart` and the WM's `ManageFinish`, each with one window and
//! with many, as `haskell/wmonad/bench/Main.hs` measures them. A frame is
//! encoded whole, and decoded from its bytes into the typed message. Each
//! decode is checked once against the message before it is measured; the
//! Haskell decode, unlike this one, times a comparison too.
//!
//! A benchmark that cannot run fails loudly, never measures nothing: its
//! setup and each measured call go through `test-assert`. A hint that a
//! measured call uses is made once, before the measuring, so that no
//! measured call allocates one.

use std::hint::black_box;

use tango_bench::{Benchmark, IntoBenchmarks, benchmark_fn, tango_benchmarks};
use test_assert::{assert_ok, hint};
use wmonad_proto::frame::{encode_frame, take_frame};
use wmonad_proto::generated::outputs::Rect;
use wmonad_proto::generated::session::{Command, Event, FRAME_CAP, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::{Opened, Props, SetBorder, SetGeometry};
use wmonad_proto::wire::Framed;

tango_benchmarks!(benchmarks());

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
        saved_state: None,
        pointer: None,
    }
}

/// The answer that places and borders each of `windows` windows.
#[track_caller]
fn finish(windows: u64) -> ManageFinish {
    ManageFinish {
        seq: 9,
        commands: (1..=windows)
            .flat_map(|window| {
                let rect = Rect {
                    x: 0,
                    y: assert_ok!("a row that fits an i32", i32::try_from(window * 20)),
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
        saved_state: None,
    }
}

/// Encode `message` into a frame. tango may build a benchmark more than
/// once, so each build takes its own copy of the message.
#[track_caller]
fn encode<M: Framed + Clone + 'static>(name: String, message: M) -> Benchmark {
    benchmark_fn(name, move |bencher| {
        let message = message.clone();
        let encoded = hint!("the encoded frame");
        assert_ok(&encoded, encode_frame(&message));
        bencher.iter(move || assert_ok(&encoded, encode_frame(black_box(&message))))
    })
}

/// The message in the first frame of `bytes`, or why there is none.
fn decoded<M: Framed>(bytes: &[u8]) -> Result<M, String> {
    let taken = take_frame(FRAME_CAP, bytes).map_err(|err| err.to_string())?;
    let (frame, _) = taken.ok_or_else(|| "only part of a frame".to_owned())?;
    frame.message::<M>().map_err(|err| err.to_string())
}

/// Decode a frame of `message` back into an `M`. The decode must give
/// `message` back before it is measured.
#[track_caller]
fn decode<M: Framed + PartialEq + std::fmt::Debug + 'static>(
    name: String,
    message: M,
) -> Benchmark {
    let bytes = assert_ok!("the encoded frame", encode_frame(&message));
    benchmark_fn(name, move |bencher| {
        let bytes = bytes.clone();
        let message_back = hint!("the message decoded from the frame");
        assert_eq!(
            assert_ok(&message_back, decoded::<M>(&bytes)),
            message,
            "the frame's round trip"
        );
        bencher.iter(move || assert_ok(&message_back, decoded::<M>(black_box(&bytes))))
    })
}

/// Each frame's encode and decode, at each count of [`WINDOWS`].
fn benchmarks() -> impl IntoBenchmarks {
    WINDOWS
        .into_iter()
        .flat_map(|windows| {
            [
                encode(format!("encode_manage_start/{windows}"), start(windows)),
                decode(format!("decode_manage_start/{windows}"), start(windows)),
                encode(format!("encode_manage_finish/{windows}"), finish(windows)),
                decode(format!("decode_manage_finish/{windows}"), finish(windows)),
            ]
        })
        .collect::<Vec<_>>()
}
