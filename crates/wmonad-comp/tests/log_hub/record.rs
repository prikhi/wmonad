//! Targets, numbering and the ring.

use test_assert::{assert_matches, assert_ok, assert_one, assert_that, hint};
use wmonad_comp::log::{Caps, Hub, Process, QueueCaps, TARGET_MAX, Target, TargetError};

use wmonad_test_support::clock::FakeClock;

use crate::{draft, messages, wall0};

#[test]
fn targets_from_module_paths() {
    let cases = [
        ("wmonad_comp", "comp"),
        ("wmonad_comp::input::keyboard", "comp.input.keyboard"),
        ("wmonad_compositor", "comp"),
        ("wmonad_backend::drm", "comp.backend.drm"),
        ("smithay::wayland::seat", "smithay.wayland.seat"),
        ("calloop::loop_logic", "smithay.calloop.loop_logic"),
        ("Weird-Crate::Mod", "smithay.weird_crate.mod"),
    ];
    for (path, target) in cases {
        assert_eq!(Target::from_module_path(path).as_str(), target, "{path}");
    }
}

#[test]
fn a_long_module_path_is_cut_at_a_whole_segment() {
    let path = format!("wmonad_comp::{}::{}", "a".repeat(40), "b".repeat(30));
    let target = Target::from_module_path(&path);
    assert_eq!(target.as_str(), format!("comp.{}", "a".repeat(40)));
    assert_that!(
        "the target cut from a long module path",
        "at most TARGET_MAX bytes",
        target.as_str(),
        |target| target.len() <= TARGET_MAX
    );
}

#[test]
fn a_long_middle_segment_ends_the_target() {
    let path = format!("wmonad_comp::input::{}::keyboard", "m".repeat(60));
    assert_eq!(Target::from_module_path(&path).as_str(), "comp.input");
}

#[test]
fn every_mapped_target_is_a_valid_target() {
    for path in ["wmonad_comp::x", "Odd::9lives", "a::b::c", "wmonad_::x"] {
        let mapped = Target::from_module_path(path);
        assert_eq!(Target::new(mapped.as_str().to_owned()), Ok(mapped));
    }
}

#[test]
fn malformed_targets_are_refused() {
    for bad in [
        "",
        "Comp",
        "comp.",
        ".comp",
        "comp..x",
        "9comp",
        "comp.in put",
    ] {
        assert_matches!(
            hint: hint!("the target made from").with(format_args!("{bad:?}")),
            Target::new(bad),
            Err(TargetError::Malformed(_))
        );
    }
    assert_eq!(
        Target::new("c".repeat(TARGET_MAX + 1)),
        Err(TargetError::TooLong(TARGET_MAX + 1))
    );
}

#[test]
fn well_formed_targets_are_taken() {
    for good in ["comp", "comp.input", "wm.stderr", "user", "comp.x_1.9"] {
        assert_ok(&hint!("the target made from").with(good), Target::new(good));
    }
    assert_ok!(
        "the target of the longest length",
        Target::new("c".repeat(TARGET_MAX))
    );
}

#[test]
fn records_are_numbered_from_one() {
    let hub = Hub::new(FakeClock::at(wall0()));
    assert_eq!(hub.record(Process::Comp, draft("a")), Some(1));
    assert_eq!(hub.record(Process::Wm, draft("b")), Some(2));
    let ring = hub.ring();
    assert_eq!(
        ring.iter()
            .map(|r| (r.seq(), r.process()))
            .collect::<Vec<_>>(),
        [(1, Process::Comp), (2, Process::Wm)]
    );
}

const fn caps(ring_records: usize, ring_bytes: usize) -> Caps {
    Caps {
        ring_records,
        ring_bytes,
        queue: QueueCaps {
            records: 8,
            bytes: 1 << 20,
        },
    }
}

#[test]
fn the_ring_drops_the_oldest_past_its_record_cap() {
    let hub = Hub::with_caps(FakeClock::at(wall0()), caps(3, 1 << 20));
    for m in ["a", "b", "c", "d", "e"] {
        hub.record(Process::Comp, draft(m));
    }
    assert_eq!(messages(&hub.ring()), ["c", "d", "e"]);
}

#[test]
fn the_ring_drops_the_oldest_past_its_byte_cap() {
    let sizer = Hub::with_caps(FakeClock::at(wall0()), caps(100, 1 << 20));
    sizer.record(Process::Comp, draft("probe"));
    let one = assert_one!("the ring after one record", sizer.ring()).size();
    let hub = Hub::with_caps(FakeClock::at(wall0()), caps(100, one * 2));
    for m in ["a1", "b1", "c1"] {
        hub.record(Process::Comp, draft(m));
    }
    assert_eq!(messages(&hub.ring()), ["b1", "c1"]);
}

#[test]
fn the_ring_keeps_the_newest_record_even_when_it_is_too_big() {
    let hub = Hub::with_caps(FakeClock::at(wall0()), caps(100, 10));
    hub.record(Process::Comp, draft("small"));
    hub.record(Process::Comp, draft(&"x".repeat(1000)));
    let kept = assert_one!("the ring after a record over its byte cap", hub.ring());
    assert_eq!(kept.seq(), 2);
}
