//! The flight recorder's ring: how it frames each WM's bytes, what each
//! budget keeps, and the order a snapshot gives (`docs/architecture.md`,
//! section 4.6).

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use test_assert::{assert_len, assert_matches, assert_ok, assert_some};
use wmonad_comp::wm::recorder::{
    Budgets, ENTRY_COST, Entry, EntryKind, Moved, Recorder, UNFRAMED_KEEP,
};
use wmonad_comp::wm::tap::{Direction, Marker, Tap};
use wmonad_proto::Framed;
use wmonad_proto::frame::{HELLO_CAP, MAGIC};
use wmonad_proto::generated::log::LogBatch;
use wmonad_proto::generated::session::{FRAME_CAP, ManageStart};
use wmonad_test_support::clock::FakeClock;

const FROM: Direction = Direction::FromWm;
const TO: Direction = Direction::ToWm;

#[test]
fn frames_split_anywhere_across_runs_are_kept_whole_and_in_order() {
    let stream = [MAGIC.to_vec(), frame(5, 3), frame(6, 0), frame(5, 40)].concat();
    for split in 0..=stream.len() {
        let recorder = recorder(Budgets::default());
        recorder.bytes(1, FROM, &stream[..split]);
        recorder.bytes(1, FROM, &stream[split..]);
        assert_eq!(
            moved(&recorder),
            [
                (1, FROM, Moved::Magic, MAGIC.to_vec()),
                (1, FROM, Moved::Frame, frame(5, 3)),
                (1, FROM, Moved::Frame, frame(6, 0)),
                (1, FROM, Moved::Frame, frame(5, 40)),
            ],
            "split at {split}"
        );
    }
}

#[test]
fn two_wms_moving_bytes_at_once_keep_their_streams_apart() {
    // A WM's last bytes can still be read once the next WM moves its own,
    // and a test may join two WMs at once: even byte by byte in turn, each
    // WM's frames stay whole.
    let old = [frame(5, 6), frame(6, 2)].concat();
    let new = [MAGIC.to_vec(), frame(1, 9)].concat();
    let recorder = recorder(Budgets::default());
    recorder.bytes(3, FROM, &MAGIC);
    for index in 0..old.len().max(new.len()) {
        if let Some(byte) = old.get(index) {
            recorder.bytes(3, FROM, &[*byte]);
        }
        if let Some(byte) = new.get(index) {
            recorder.bytes(4, FROM, &[*byte]);
        }
    }
    let kept = moved(&recorder);
    let of = |spawn| -> Vec<_> {
        kept.iter()
            .filter(|entry| entry.0 == spawn)
            .cloned()
            .collect()
    };
    assert_eq!(
        of(3),
        [
            (3, FROM, Moved::Magic, MAGIC.to_vec()),
            (3, FROM, Moved::Frame, frame(5, 6)),
            (3, FROM, Moved::Frame, frame(6, 2)),
        ]
    );
    assert_eq!(
        of(4),
        [
            (4, FROM, Moved::Magic, MAGIC.to_vec()),
            (4, FROM, Moved::Frame, frame(1, 9)),
        ]
    );
}

#[test]
fn the_two_directions_of_one_wm_frame_apart() {
    let recorder = recorder(Budgets::default());
    let to = [MAGIC.to_vec(), frame(2, 4)].concat();
    let from = [MAGIC.to_vec(), frame(1, 4)].concat();
    // Each direction stops part-way through a frame while the other moves.
    recorder.bytes(1, TO, &to[..7]);
    recorder.bytes(1, FROM, &from[..9]);
    recorder.bytes(1, TO, &to[7..]);
    recorder.bytes(1, FROM, &from[9..]);
    assert_eq!(
        moved(&recorder),
        [
            (1, TO, Moved::Magic, MAGIC.to_vec()),
            (1, FROM, Moved::Magic, MAGIC.to_vec()),
            (1, TO, Moved::Frame, frame(2, 4)),
            (1, FROM, Moved::Frame, frame(1, 4)),
        ]
    );
}

#[test]
fn a_log_flood_evicts_the_oldest_log_frames_and_keeps_the_cycles() {
    let cycle = frame(ManageStart::FRAME_TYPE, 20);
    let log = frame(LogBatch::FRAME_TYPE, 6);
    let recorder = recorder(Budgets {
        frames: 1000,
        logs: 3 * (log.len() + ENTRY_COST),
    });
    recorder.bytes(1, FROM, &MAGIC);
    recorder.bytes(1, TO, &MAGIC);
    recorder.bytes(1, TO, &cycle);
    for _ in 0..50 {
        recorder.bytes(1, FROM, &log);
    }
    let kept = moved(&recorder);
    assert_eq!(
        kept.iter().filter(|entry| entry.3 == cycle).count(),
        1,
        "the cycle stays: {kept:?}"
    );
    assert_eq!(
        kept.iter().filter(|entry| entry.3 == log).count(),
        3,
        "the newest log frames that fit their budget stay: {kept:?}"
    );
}

#[test]
fn a_frame_flood_evicts_the_oldest_frames_and_keeps_the_log_frames() {
    let log = frame(LogBatch::FRAME_TYPE, 6);
    let recorder = recorder(Budgets {
        frames: 4 + ENTRY_COST + 2 * (frame(5, 10).len() + ENTRY_COST),
        logs: 1000,
    });
    recorder.bytes(1, FROM, &MAGIC);
    recorder.bytes(1, FROM, &log);
    for pad in 0..20 {
        recorder.bytes(
            1,
            TO,
            &[
                if pad == 0 { MAGIC.to_vec() } else { Vec::new() },
                frame(5, 10),
            ]
            .concat(),
        );
    }
    let kept = moved(&recorder);
    assert_eq!(
        kept.iter().filter(|entry| entry.3 == log).count(),
        1,
        "the log frame stays: {kept:?}"
    );
    assert_eq!(
        kept.iter()
            .filter(|entry| entry.2 == Moved::Frame && entry.3 != log)
            .count(),
        2,
        "the newest frames that fit their budget stay: {kept:?}"
    );
}

#[test]
fn a_log_frame_to_the_wm_counts_with_the_frames() {
    // Only the WM's log batches have a budget of their own: the
    // compositor never sends one, and a frame of that type to the WM is
    // a frame like any other.
    let log = frame(LogBatch::FRAME_TYPE, 6);
    let recorder = recorder(Budgets {
        frames: 1000,
        logs: 1,
    });
    recorder.bytes(1, TO, &[MAGIC.to_vec(), log.clone()].concat());
    assert_eq!(
        moved(&recorder),
        [
            (1, TO, Moved::Magic, MAGIC.to_vec()),
            (1, TO, Moved::Frame, log)
        ]
    );
}

#[test]
fn a_frame_bigger_than_its_budget_keeps_only_its_type_and_length() {
    let recorder = recorder(Budgets {
        // The magic, and the note, which counts against the frames' budget.
        frames: MAGIC.len() + 2 * ENTRY_COST,
        logs: 30 + ENTRY_COST,
    });
    recorder.bytes(1, FROM, &MAGIC);
    recorder.bytes(1, FROM, &frame(LogBatch::FRAME_TYPE, 40));
    // Its positive control: one that fits keeps its bytes.
    recorder.bytes(1, FROM, &frame(LogBatch::FRAME_TYPE, 10));
    let kinds: Vec<EntryKind> = recorder
        .snapshot()
        .into_iter()
        .map(|entry| entry.kind)
        .collect();
    assert_eq!(
        kinds[1],
        EntryKind::Oversized {
            spawn: 1,
            direction: FROM,
            number: LogBatch::FRAME_TYPE,
            length: 43,
        }
    );
    assert_matches!(
        "the frame that fits",
        &kinds[2],
        EntryKind::Moved {
            what: Moved::Frame,
            ..
        }
    );
}

#[test]
fn bytes_that_do_not_frame_keep_their_start_and_end_that_stream() {
    let cases = [
        ("a bad magic", b"wmnx".to_vec()),
        (
            "a zero length",
            [MAGIC.to_vec(), vec![0, 0, 0, 0, 9]].concat(),
        ),
        (
            "a length over the cap",
            [MAGIC.to_vec(), (FRAME_CAP + 1).to_be_bytes().to_vec()].concat(),
        ),
        (
            "a body that is no frame",
            [MAGIC.to_vec(), vec![0, 0, 0, 1, 0x00]].concat(),
        ),
    ];
    for (what, bad) in cases {
        let recorder = recorder(Budgets::default());
        recorder.bytes(2, FROM, &bad);
        // Nothing after the bytes that broke the stream is kept, not even
        // a whole frame.
        recorder.bytes(2, FROM, &frame(5, 1));
        // The positive control: the other direction still frames.
        recorder.bytes(2, TO, &[MAGIC.to_vec(), frame(4, 1)].concat());
        let unframed = if bad.starts_with(&MAGIC) {
            bad[4..].to_vec()
        } else {
            bad.clone()
        };
        let mut expected = Vec::new();
        if bad.starts_with(&MAGIC) {
            expected.push((2, FROM, Moved::Magic, MAGIC.to_vec()));
        }
        expected.extend([
            (2, FROM, Moved::Unframed, unframed),
            (2, TO, Moved::Magic, MAGIC.to_vec()),
            (2, TO, Moved::Frame, frame(4, 1)),
        ]);
        assert_eq!(moved(&recorder), expected, "{what}");
    }
}

#[test]
fn a_first_frame_over_the_hello_s_cap_does_not_frame_and_a_later_one_does() {
    let over = (HELLO_CAP + 1).to_be_bytes().to_vec();
    let recorder = recorder(Budgets::default());
    recorder.bytes(1, FROM, &[MAGIC.to_vec(), over.clone()].concat());
    assert_eq!(
        moved(&recorder),
        [
            (1, FROM, Moved::Magic, MAGIC.to_vec()),
            (1, FROM, Moved::Unframed, over.clone()),
        ]
    );
    // The positive control: past the hello, the session's cap applies, so
    // a frame of that length only waits for the rest of its body.
    let after = recorder_past_hello();
    after.bytes(1, FROM, &over);
    assert_eq!(
        moved(&after),
        [
            (1, FROM, Moved::Magic, MAGIC.to_vec()),
            (1, FROM, Moved::Frame, frame(1, 0)),
            (1, FROM, Moved::Partial, over),
        ]
    );
}

#[test]
fn a_snapshot_ends_with_the_start_of_each_frame_not_all_here() {
    let whole = frame(5, 10);
    let recorder = recorder(Budgets::default());
    recorder.bytes(2, TO, &[MAGIC.to_vec(), whole[..6].to_vec()].concat());
    recorder.bytes(3, FROM, &MAGIC[..2]);
    assert_eq!(
        moved(&recorder),
        [
            (2, TO, Moved::Magic, MAGIC.to_vec()),
            (2, TO, Moved::Partial, whole[..6].to_vec()),
            (3, FROM, Moved::Partial, MAGIC[..2].to_vec()),
        ]
    );
    // Once the rest comes, the frame is whole and nothing is partial.
    recorder.bytes(2, TO, &whole[6..]);
    recorder.bytes(3, FROM, &MAGIC[2..]);
    assert_eq!(
        moved(&recorder),
        [
            (2, TO, Moved::Magic, MAGIC.to_vec()),
            (2, TO, Moved::Frame, whole),
            (3, FROM, Moved::Magic, MAGIC.to_vec()),
        ]
    );
}

#[test]
fn a_partial_frame_is_timed_by_its_first_byte() {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let recorder = Recorder::new(Budgets::default(), clock.clone());
    let first = frame(5, 10);
    let second = frame(6, 10);
    recorder.bytes(1, TO, &MAGIC);
    clock.advance(Duration::from_millis(5));
    recorder.bytes(1, TO, &first[..3]);
    clock.advance(Duration::from_millis(5));
    recorder.bytes(1, TO, &first[3..8]);
    clock.advance(Duration::from_millis(5));
    // More of the same frame keeps the time its first byte came.
    let growing = assert_some!("the last entry", recorder.snapshot().pop());
    assert_eq!(growing.at, Duration::from_millis(5));
    // The rest of the first frame and the start of the second: the part
    // left began in this run.
    recorder.bytes(1, TO, &[first[8..].to_vec(), second[..2].to_vec()].concat());
    clock.advance(Duration::from_millis(5));
    let partial = assert_some!("the last entry", recorder.snapshot().pop());
    assert_eq!(partial.at, Duration::from_millis(15));
    assert_eq!(name(&partial), "partial");
}

#[test]
fn a_partial_frame_keeps_at_most_its_first_four_kib() {
    let big = frame(5, UNFRAMED_KEEP + 100);
    let recorder = recorder(Budgets::default());
    recorder.bytes(
        1,
        TO,
        &[MAGIC.to_vec(), big[..UNFRAMED_KEEP + 50].to_vec()].concat(),
    );
    let kept = moved(&recorder);
    let last = assert_some!("the last entry", kept.last());
    assert_eq!(
        (last.2, last.3.as_slice()),
        (Moved::Partial, &big[..UNFRAMED_KEEP])
    );
}

#[test]
fn bytes_that_do_not_frame_keep_at_most_their_first_four_kib() {
    let recorder = recorder(Budgets::default());
    let bad = vec![0xff; UNFRAMED_KEEP + 100];
    recorder.bytes(1, FROM, &bad);
    let kept = moved(&recorder);
    let only = assert_matches!("the kept entries", &kept[..], [only] => only);
    assert_eq!(only.2, Moved::Unframed);
    assert_eq!(only.3, bad[..UNFRAMED_KEEP]);
}

#[test]
fn markers_count_against_the_frames_budget_and_leave_the_log_frames() {
    const KEPT: usize = 8;
    let log = frame(LogBatch::FRAME_TYPE, 6);
    let recorder = recorder(Budgets {
        frames: KEPT * ENTRY_COST,
        logs: 1000,
    });
    recorder.bytes(1, FROM, &[MAGIC.to_vec(), log.clone()].concat());
    let count = u64::try_from(KEPT).expect("the count fits a u64") + 5;
    for seq in 0..count {
        recorder.marker(Marker::DeadlineMiss {
            spawn: 1,
            seq,
            hard: false,
        });
    }
    let entries = recorder.snapshot();
    let markers: Vec<&EntryKind> = entries
        .iter()
        .map(|entry| &entry.kind)
        .filter(|kind| matches!(kind, EntryKind::Marker(_)))
        .collect();
    assert_len!(
        "the newest markers the frames' budget holds",
        KEPT,
        &markers
    );
    assert_eq!(
        markers[0],
        &EntryKind::Marker(Marker::DeadlineMiss {
            spawn: 1,
            seq: 5,
            hard: false,
        })
    );
    // The markers pushed the magic out of the frames' lane, but the log
    // frame keeps under its own budget.
    assert_eq!(moved(&recorder), [(1, FROM, Moved::Frame, log)]);
}

#[test]
fn a_third_wm_forgets_the_oldest_wms_part_frame() {
    // Two WMs' streams are kept at once; a third drops the oldest, so the
    // rest of its frame no longer frames.
    let part = [MAGIC.to_vec(), frame(5, 8)].concat();
    let recorder = recorder(Budgets::default());
    recorder.bytes(1, FROM, &part[..8]);
    recorder.bytes(2, FROM, &MAGIC);
    recorder.bytes(3, FROM, &MAGIC);
    recorder.bytes(1, FROM, &part[8..]);
    let of_first: Vec<Moved> = moved(&recorder)
        .into_iter()
        .filter(|entry| entry.0 == 1)
        .map(|entry| entry.2)
        .collect();
    assert_eq!(of_first, [Moved::Magic, Moved::Unframed]);
}

#[test]
fn entries_keep_the_order_they_came_in_and_their_times() {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let recorder = Recorder::new(
        Budgets {
            frames: 1000,
            logs: 1000,
        },
        clock.clone(),
    );
    recorder.marker(Marker::WmSpawned { spawn: 1 });
    clock.advance(Duration::from_millis(5));
    recorder.bytes(
        1,
        FROM,
        &[MAGIC.to_vec(), frame(LogBatch::FRAME_TYPE, 1)].concat(),
    );
    clock.advance(Duration::from_millis(5));
    recorder.bytes(1, TO, &[MAGIC.to_vec(), frame(5, 1)].concat());
    recorder.marker(Marker::Fallback);
    let summary: Vec<(u128, &str)> = recorder
        .snapshot()
        .iter()
        .map(|entry| (entry.at.as_millis(), name(entry)))
        .collect();
    assert_eq!(
        summary,
        [
            (0, "spawned"),
            (5, "magic"),
            (5, "log frame"),
            (10, "magic"),
            (10, "frame"),
            (10, "fallback"),
        ]
    );
}

#[test]
fn a_snapshot_shares_the_ring_s_bytes() {
    let recorder = recorder(Budgets::default());
    recorder.bytes(1, FROM, &[MAGIC.to_vec(), frame(5, 1000)].concat());
    let (first, second) = (recorder.snapshot(), recorder.snapshot());
    let bytes = |entries: &[Entry]| {
        assert_matches!(
            "the frame entry",
            entries[1].kind.clone(),
            EntryKind::Moved { bytes, .. } => bytes
        )
    };
    assert!(Arc::ptr_eq(&bytes(&first), &bytes(&second)));
}

/// A recorder that heard WM 1's magic and hello from it.
fn recorder_past_hello() -> Recorder {
    let recorder = recorder(Budgets::default());
    recorder.bytes(1, FROM, &[MAGIC.to_vec(), frame(1, 0)].concat());
    recorder
}

/// A recorder on a clock that stands still.
fn recorder(budgets: Budgets) -> Recorder {
    Recorder::new(budgets, FakeClock::at(Timestamp::UNIX_EPOCH))
}

/// A frame of type `number`: the length, the body's array head, the type
/// and an empty map, then `pad` bytes the recorder keeps as they are.
#[track_caller]
fn frame(number: u32, pad: usize) -> Vec<u8> {
    let number = assert_ok!("a type number of one byte", u8::try_from(number));
    assert!(number < 24, "a type number that fits the head's byte");
    let mut body = vec![0x82, number, 0xa0];
    body.extend(std::iter::repeat_n(0x5a, pad));
    let length = assert_ok!("a small frame's length", u32::try_from(body.len()));
    [length.to_be_bytes().to_vec(), body].concat()
}

/// Each entry of bytes that moved: its spawn, direction, kind and bytes.
fn moved(recorder: &Recorder) -> Vec<(u32, Direction, Moved, Vec<u8>)> {
    recorder
        .snapshot()
        .into_iter()
        .filter_map(|entry| match entry.kind {
            EntryKind::Moved {
                spawn,
                direction,
                what,
                bytes,
            } => Some((spawn, direction, what, bytes.to_vec())),
            EntryKind::Oversized { .. } | EntryKind::Marker(_) => None,
        })
        .collect()
}

/// A short name for what an entry is.
const fn name(entry: &Entry) -> &'static str {
    match &entry.kind {
        EntryKind::Moved {
            what: Moved::Magic, ..
        } => "magic",
        EntryKind::Moved {
            what: Moved::Frame,
            direction: Direction::FromWm,
            ..
        } => "log frame",
        EntryKind::Moved {
            what: Moved::Frame, ..
        } => "frame",
        EntryKind::Moved {
            what: Moved::Unframed,
            ..
        } => "unframed",
        EntryKind::Moved {
            what: Moved::Partial,
            ..
        } => "partial",
        EntryKind::Oversized { .. } => "oversized",
        EntryKind::Marker(Marker::WmSpawned { .. }) => "spawned",
        EntryKind::Marker(Marker::WmExited { .. }) => "exited",
        EntryKind::Marker(Marker::Fallback) => "fallback",
        EntryKind::Marker(Marker::DeadlineMiss { .. }) => "deadline miss",
    }
}
