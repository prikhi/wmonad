//! The compositor's diagnostic ring: its bound and drop count, and how a
//! repeat within 30 s bumps the first one's count (ADR 0044).

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use wmonad_comp::clock::Clock;
use wmonad_comp::diag::{
    CUT_MARKER, DiagnosticRing, Kept, REPEAT_WINDOW, RING_DIAGNOSTICS, TEXT_CAP, cut_escaped,
    render_code, restart_next,
};
use wmonad_comp::wm::supervisor::RestartPolicy;
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};
use wmonad_proto::generated::log::LogLocation as Location;
use wmonad_test_support::clock::FakeClock;

/// A diagnostic of `code` about `subject`, at no place.
fn about(code: Code, subject: &str) -> Diagnostic {
    Diagnostic {
        code,
        severity: Severity::Error,
        what: format!("{subject} failed"),
        next: "Fix it.".to_owned(),
        location: None,
        subject: Some(subject.to_owned()),
        output: None,
    }
}

/// A ring of `cap` on a fake clock that starts at 0, and the clock.
fn ring(cap: NonZeroUsize) -> (DiagnosticRing, FakeClock) {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let shared: Arc<dyn Clock> = Arc::new(clock.clone());
    (DiagnosticRing::with_cap(shared, cap), clock)
}

/// The subjects and counts the ring keeps, oldest first.
fn counts(ring: &DiagnosticRing) -> Vec<(String, u64)> {
    ring.kept()
        .map(|kept: &Kept| {
            (
                kept.diagnostic.subject.clone().unwrap_or_default(),
                kept.count,
            )
        })
        .collect()
}

#[test]
fn the_ring_keeps_256_and_counts_the_oldest_it_drops() {
    let (mut ring, _clock) = ring(RING_DIAGNOSTICS);
    for n in 0..260 {
        ring.raise(about(Code::StepThrew, &format!("step {n}")));
    }
    let kept = counts(&ring);
    assert_eq!(kept.len(), 256, "the diagnostics kept");
    assert_eq!(ring.dropped(), 4, "the diagnostics dropped");
    // The oldest four went; the newest is last.
    assert_eq!(kept.first(), Some(&("step 4".to_owned(), 1)));
    assert_eq!(kept.last(), Some(&("step 259".to_owned(), 1)));
}

#[test]
fn a_ring_short_of_its_cap_drops_nothing() {
    let (mut ring, _clock) = ring(RING_DIAGNOSTICS);
    for n in 0..256 {
        ring.raise(about(Code::StepThrew, &format!("step {n}")));
    }
    assert_eq!(counts(&ring).len(), 256, "the diagnostics kept");
    assert_eq!(ring.dropped(), 0, "the diagnostics dropped");
}

#[test]
fn a_repeat_within_30_s_bumps_the_first_ones_count_and_one_after_is_new() {
    let (mut ring, clock) = ring(RING_DIAGNOSTICS);
    ring.raise(about(Code::StepThrew, "a window's opening"));
    // 1 ms short of the window.
    clock.advance(Duration::from_millis(29_999));
    assert_eq!(REPEAT_WINDOW, Duration::from_secs(30));
    ring.raise(about(Code::StepThrew, "a window's opening"));
    assert_eq!(counts(&ring), vec![("a window's opening".to_owned(), 2)]);
    // 30 s after the first, a repeat is a new diagnostic, even though the
    // last repeat came 1 ms ago.
    clock.advance(Duration::from_millis(1));
    ring.raise(about(Code::StepThrew, "a window's opening"));
    assert_eq!(
        counts(&ring),
        vec![
            ("a window's opening".to_owned(), 2),
            ("a window's opening".to_owned(), 1)
        ]
    );
    // A repeat now bumps the newer one.
    ring.raise(about(Code::StepThrew, "a window's opening"));
    assert_eq!(
        counts(&ring),
        vec![
            ("a window's opening".to_owned(), 2),
            ("a window's opening".to_owned(), 2)
        ]
    );
}

#[test]
fn a_repeat_keeps_the_first_ones_text_and_place() {
    let (mut ring, _clock) = ring(RING_DIAGNOSTICS);
    ring.raise(about(Code::StepThrew, "a"));
    ring.raise(about(Code::StepThrew, "b"));
    let mut reworded = about(Code::StepThrew, "a");
    reworded.what = "said otherwise".to_owned();
    ring.raise(reworded);
    let kept: Vec<&Kept> = ring.kept().collect();
    assert_eq!(kept.len(), 2, "the diagnostics kept");
    assert_eq!(kept[0].diagnostic, about(Code::StepThrew, "a"));
    assert_eq!(kept[0].count, 2);
}

#[test]
fn diagnostics_differing_in_code_place_or_subject_are_kept_apart() {
    let (mut ring, _clock) = ring(RING_DIAGNOSTICS);
    let base = about(Code::StepThrew, "a");
    let mut placed = base.clone();
    placed.location = Some(Location {
        file: "Config.hs".to_owned(),
        line: 12,
    });
    let mut moved = placed.clone();
    if let Some(location) = &mut moved.location {
        location.line = 13;
    }
    let mut unnamed = base.clone();
    unnamed.subject = None;
    let other_code = about(Code::WmExited, "a");
    for diagnostic in [&base, &placed, &moved, &unnamed, &other_code] {
        ring.raise(diagnostic.clone());
    }
    assert_eq!(ring.kept().count(), 5, "the diagnostics kept");
    // Positive control: each again bumps its own count.
    for diagnostic in [&base, &placed, &moved, &unnamed, &other_code] {
        ring.raise(diagnostic.clone());
    }
    let all: Vec<u64> = ring.kept().map(|kept| kept.count).collect();
    assert_eq!(all, vec![2; 5]);
}

#[test]
fn a_ring_of_one_keeps_the_newest() {
    let (mut ring, _clock) = ring(NonZeroUsize::MIN);
    ring.raise(about(Code::StepThrew, "a"));
    ring.raise(about(Code::StepThrew, "b"));
    assert_eq!(counts(&ring), vec![("b".to_owned(), 1)]);
    assert_eq!(ring.dropped(), 1, "the diagnostics dropped");
}

#[test]
fn a_code_shows_as_wmonad_and_its_number_in_four_digits() {
    assert_eq!(
        [Code::StepThrew, Code::WmExited, Code::HelloRefused].map(render_code),
        ["WMONAD-0000", "WMONAD-0001", "WMONAD-0002"]
    );
}

#[test]
fn a_ring_starts_empty() {
    let (ring, _clock) = ring(RING_DIAGNOSTICS);
    assert_eq!(ring.kept().count(), 0, "the diagnostics kept");
    assert_eq!(ring.dropped(), 0, "the diagnostics dropped");
}

/// `text` after [`cut_escaped`].
fn cut(text: &str) -> String {
    let mut cut = text.to_owned();
    cut_escaped(&mut cut);
    cut
}

#[test]
fn a_text_at_the_cap_once_escaped_stays_whole_and_one_past_it_is_cut() {
    // Each quote takes two bytes once escaped.
    let at_cap = "\"".repeat(TEXT_CAP / 2);
    assert_eq!(cut(&at_cap), at_cap);
    let past = format!("{at_cap}x");
    let shorter = cut(&past);
    assert!(
        shorter.ends_with(CUT_MARKER),
        "a cut text ends in the marker"
    );
    assert_eq!(
        shorter,
        format!(
            "{}{CUT_MARKER}",
            "\"".repeat((TEXT_CAP - CUT_MARKER.len()) / 2)
        )
    );
}

#[test]
fn a_cut_keeps_whole_characters_counted_as_json_escapes_them() {
    // A control character takes six bytes, an emoji four, a letter one.
    let text = "\u{1}😀a".repeat(TEXT_CAP);
    let shorter = cut(&text);
    let body = shorter.strip_suffix(CUT_MARKER).unwrap_or_default();
    let escaped: usize = serde_json::to_string(body).map_or(0, |json| json.len() - 2);
    assert!(
        escaped + CUT_MARKER.len() <= TEXT_CAP,
        "the cut fits the cap"
    );
    // No room for one more whole character of the run is left.
    assert!(
        escaped + CUT_MARKER.len() + 6 > TEXT_CAP,
        "the cut is not shorter than it must be"
    );
}

#[test]
fn the_ring_cuts_every_text_it_keeps() {
    let (mut ring, _clock) = ring(RING_DIAGNOSTICS);
    let long = "x".repeat(TEXT_CAP + 1);
    ring.raise(Diagnostic {
        code: Code::StepThrew,
        severity: Severity::Error,
        what: long.clone(),
        next: long.clone(),
        location: Some(Location {
            file: long.clone(),
            line: 1,
        }),
        subject: Some(long.clone()),
        output: Some(long),
    });
    let kept: Vec<&Kept> = ring.kept().collect();
    let d = &kept[0].diagnostic;
    let texts = [
        Some(&d.what),
        Some(&d.next),
        d.subject.as_ref(),
        d.output.as_ref(),
        d.location.as_ref().map(|at| &at.file),
    ];
    for text in texts {
        assert_eq!(
            text.map(String::len),
            Some(TEXT_CAP),
            "each text is cut to the cap"
        );
    }
}

#[test]
fn a_failures_next_step_reads_the_supervisors_policy() {
    let next = restart_next(RestartPolicy {
        failures: 5,
        within: Duration::from_secs(12),
    });
    assert_eq!(
        next,
        "wmonad starts the WM again until it fails 5 times within 12 s, then stops starting it. Run wmonad log --last 300 to see why, fix the cause, then press mod+q."
    );
}
