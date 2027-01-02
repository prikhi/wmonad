//! The compositor's diagnostic ring: its bound and drop count, and how a
//! repeat within 30 s bumps the first one's count (ADR 0044). Then the
//! diagnostics of a failed build: the excerpt of its output, and the path
//! of its log as a user reads it. Each next step that restarts the WM
//! names the session's restart chord, or says to restart the session.

use std::ffi::OsStr;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use proptest::prelude::*;
use test_assert::{
    assert_contains, assert_ends_with, assert_not_contains, assert_starts_with, assert_that, hint,
};
use wmonad_comp::clock::Clock;
use wmonad_comp::diag::{
    BuildAt, BuildOutput, CUT_MARKER, DiagnosticRing, Kept, REPEAT_WINDOW, RING_DIAGNOSTICS,
    TEXT_CAP, build_did_not_start, build_excerpt, build_failed, build_no_result, cut_escaped,
    render_code, restart_next, shown_path,
};
use wmonad_comp::wm::rebuild::BuildFailure;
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
fn a_repeat_keeps_the_first_ones_place_and_time_and_shows_the_newest_text() {
    let (mut ring, clock) = ring(RING_DIAGNOSTICS);
    ring.raise(about(Code::StepThrew, "a"));
    ring.raise(about(Code::StepThrew, "b"));
    clock.advance(Duration::from_secs(5));
    let mut reworded = about(Code::StepThrew, "a");
    reworded.what = "said otherwise".to_owned();
    reworded.next = "do otherwise".to_owned();
    reworded.output = Some("the tool said otherwise".to_owned());
    ring.raise(reworded.clone());
    let kept: Vec<&Kept> = ring.kept().collect();
    assert_eq!(kept.len(), 2, "the diagnostics kept");
    // The first one's entry, in its place and with its first time, says
    // what the repeat says.
    assert_eq!(kept[0].diagnostic, reworded);
    assert_eq!((kept[0].count, kept[0].first), (2, Duration::ZERO));
    assert_eq!(kept[1].diagnostic, about(Code::StepThrew, "b"));
}

#[test]
fn a_second_build_error_at_one_place_within_30_s_shows_its_own_output() {
    let (mut ring, _clock) = ring(RING_DIAGNOSTICS);
    let log = |error: &str| format!("wmonad.hs:3:1: error: [GHC-88464]\n    {error}\n");
    let first = build_failed(
        BuildFailure::StepFailed,
        "ghc failed.",
        None,
        Some(&BuildOutput::whole(log("Variable not in scope: tal"))),
        Some("super+q"),
        BuildAt::Rebuild,
    );
    let second = build_failed(
        BuildFailure::StepFailed,
        "ghc failed again.",
        None,
        Some(&BuildOutput::whole(log("Couldn't match type"))),
        Some("super+q"),
        BuildAt::Rebuild,
    );
    assert_eq!(first.location, second.location, "one place");
    ring.raise(first);
    ring.raise(second.clone());
    let kept: Vec<&Kept> = ring.kept().collect();
    assert_eq!(kept.len(), 1, "the diagnostics kept");
    assert_eq!((&kept[0].diagnostic, kept[0].count), (&second, 2));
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

/// A supervisor's policy of 5 failures within 12 s.
const POLICY: RestartPolicy = RestartPolicy {
    failures: 5,
    within: Duration::from_secs(12),
};

#[test]
fn a_failures_next_step_reads_the_supervisors_policy_and_names_the_restart_chord() {
    assert_eq!(
        restart_next(POLICY, Some("super+alt+q")),
        "wmonad starts the WM again until it fails 5 times within 12 s, then stops starting it. Run wmonad log --last 300 to see why, fix the cause, then press super+alt+q."
    );
}

#[test]
fn a_failures_next_step_with_no_restart_chord_says_to_restart_the_session() {
    assert_eq!(
        restart_next(POLICY, None),
        "wmonad starts the WM again until it fails 5 times within 12 s, then stops starting it. Run wmonad log --last 300 to see why, fix the cause, then restart the session."
    );
}

/// The bytes `text` takes once JSON escapes it, its quotes left out.
fn escaped(text: &str) -> usize {
    serde_json::to_string(text).map_or(0, |json| json.len() - 2)
}

/// GHC's first error in the synthetic build log below.
const FIRST_ERROR: &str = "wmonad.hs:5:9: error: [GHC-88464]
    Variable not in scope: tal :: Layout
    Suggested fix:
      Perhaps use \u{2018}tall\u{2019} (imported from WMonad)
  |
5 |  , tal
  |    ^^^";

/// A synthetic build log: the step's command, GHC's progress, then two
/// errors, the second one repeated past the ring's cut.
fn ghc_log() -> String {
    let second = "wmonad.hs:9:17: error: [GHC-83865]
    \u{2022} Couldn't match expected type \u{2018}Text\u{2019} with actual type \u{2018}[Char]\u{2019}
    \u{2022} In the first argument of \u{2018}named\u{2019}, namely \"grille\"
";
    format!(
        "$ ghc --make wmonad.hs -threaded -fno-omit-yields -outputdir /state/build -o /state/wmonad
[1 of 2] Compiling Main             ( wmonad.hs, /state/build/Main.o )

{FIRST_ERROR}

{}",
        second.repeat(8)
    )
}

#[test]
fn a_build_excerpt_starts_at_the_first_ghc_error_keeps_it_whole_and_cuts_at_a_line() {
    let log = ghc_log();
    assert!(escaped(&log) > TEXT_CAP, "the log is longer than the cut");
    let (excerpt, place) = build_excerpt(&log);
    assert_starts_with!("the excerpt", FIRST_ERROR, &excerpt);
    assert_ends_with!("the cut excerpt", &format!("\n{CUT_MARKER}"), &excerpt);
    assert!(
        escaped(&excerpt) <= TEXT_CAP,
        "the excerpt fits the ring's cut"
    );
    // Whole lines only: every line but the marker is a line of the log.
    let body = excerpt
        .strip_suffix(&format!("\n{CUT_MARKER}"))
        .unwrap_or_default();
    let from_first = log
        .split_once(FIRST_ERROR)
        .map_or_default(|(_, rest)| format!("{FIRST_ERROR}{rest}"));
    assert_starts_with!("the log from its first error", body, &from_first);
    // No room for the next whole line of the log.
    let next = from_first
        .strip_prefix(body)
        .and_then(|after| after.lines().nth(1))
        .unwrap_or_default();
    assert!(
        escaped(body) + 2 + escaped(next) + 2 + CUT_MARKER.len() > TEXT_CAP,
        "the excerpt is not shorter than it must be"
    );
    assert_eq!(
        place,
        Some(Location {
            file: "wmonad.hs".to_owned(),
            line: 5
        })
    );
}

#[test]
fn a_cut_excerpt_keeps_every_whole_line_that_fits_the_cut_exactly() {
    // Lines of 151 bytes: five of them, their five newlines and the marker
    // take the cut's 768 bytes to the byte.
    assert_eq!(5 * (151 + 2) + CUT_MARKER.len(), TEXT_CAP);
    let error = format!("wmonad.hs:1:1: error: {}", "e".repeat(151 - 22));
    let lines: Vec<String> = std::iter::once(error)
        .chain((0..9).map(|n| format!("{n}{}", "x".repeat(150))))
        .collect();
    let (excerpt, _) = build_excerpt(&lines.join("\n"));
    assert_eq!(escaped(&excerpt), TEXT_CAP);
    assert_eq!(excerpt, format!("{}\n{CUT_MARKER}", lines[..5].join("\n")));
    // Lines of 57 bytes: thirteen with their newlines and the marker would
    // take 770 bytes, two past the cut, so twelve are kept.
    assert_eq!(13 * (57 + 2) + CUT_MARKER.len(), TEXT_CAP + 2);
    let short: Vec<String> =
        std::iter::once(format!("wmonad.hs:1:1: error: {}", "e".repeat(57 - 22)))
            .chain((0..19).map(|n| format!("{n:02}{}", "x".repeat(55))))
            .collect();
    assert_eq!(
        build_excerpt(&short.join("\n")).0,
        format!("{}\n{CUT_MARKER}", short[..12].join("\n"))
    );
    // The same from the end, when no GHC error starts the excerpt.
    let tail: Vec<String> = (0..10).map(|n| format!("{n}{}", "y".repeat(150))).collect();
    let (from_end, _) = build_excerpt(&tail.join("\n"));
    assert_eq!(from_end, format!("{CUT_MARKER}\n{}", tail[5..].join("\n")));
}

#[test]
fn a_short_build_excerpt_is_the_output_from_its_first_error_uncut() {
    let log = format!("[1 of 1] Compiling Main\n{FIRST_ERROR}\n");
    assert_eq!(build_excerpt(&log).0, FIRST_ERROR);
}

#[test]
fn output_with_no_ghc_error_keeps_its_last_lines() {
    assert_eq!(
        build_excerpt("stack: resolving\nError: no snapshot").0,
        "stack: resolving\nError: no snapshot"
    );
    let lines: Vec<String> = (0..200).map(|n| format!("line {n}")).collect();
    let (excerpt, place) = build_excerpt(&lines.join("\n"));
    assert_starts_with!(
        "the excerpt of the tail",
        &format!("{CUT_MARKER}\n"),
        &excerpt
    );
    assert_ends_with!("the excerpt of the tail", "\nline 199", &excerpt);
    assert!(
        escaped(&excerpt) <= TEXT_CAP,
        "the excerpt fits the ring's cut"
    );
    // No room for the line before the first one kept.
    let first_kept: usize = excerpt
        .lines()
        .nth(1)
        .and_then(|line| line.strip_prefix("line "))
        .and_then(|n| n.parse().ok())
        .unwrap_or_default();
    assert!(
        escaped(&excerpt) + escaped(&lines[first_kept - 1]) + 2 > TEXT_CAP,
        "the excerpt is not shorter than it must be"
    );
    assert_eq!(place, None);
}

#[test]
fn a_last_line_longer_than_the_cut_keeps_its_end_with_the_marker_in_front() {
    let log = format!(
        "first line\nsecond line\nThe real reason: disk exploded {}",
        "y".repeat(900)
    );
    let (excerpt, _) = build_excerpt(&log);
    assert_starts_with!("the cut last line", CUT_MARKER, &excerpt);
    assert_ends_with!("the cut last line", "yyyy", &excerpt);
    assert!(
        escaped(&excerpt) <= TEXT_CAP,
        "the excerpt fits the ring's cut"
    );
    // Not shorter than it must be: one more character would not fit.
    assert_eq!(escaped(&excerpt), TEXT_CAP);
    assert_not_contains!("the cut last line", "first line", &excerpt);
}

#[test]
fn a_log_read_in_two_parts_takes_its_first_error_from_the_head_then_the_tail() {
    let error = "wmonad.hs:7:2: error: [GHC-88464]\n    Variable not in scope: tal";
    let early = BuildOutput {
        head: format!("noise\n{error}\n"),
        tail: Some("wmonad.hs:9:1: error: later\nend".to_owned()),
    };
    let (excerpt, place) = early.excerpt();
    assert_starts_with!(
        "the excerpt of the head's error",
        "wmonad.hs:7:2: error:",
        &excerpt
    );
    assert_eq!(place.map(|at| at.line), Some(7));
    let late = BuildOutput {
        head: "noise\nmore noise\n".to_owned(),
        tail: Some(format!("tail noise\n{error}\n")),
    };
    assert_eq!(late.excerpt(), (error.to_owned(), build_excerpt(error).1));
    let none = BuildOutput {
        head: "start\n".to_owned(),
        tail: Some("near the end\nthe end".to_owned()),
    };
    // The tail starts inside the log, so the excerpt shows the cut.
    assert_eq!(
        none.excerpt(),
        (format!("{CUT_MARKER}\nnear the end\nthe end"), None)
    );
}

#[test]
fn a_first_error_line_too_long_beside_the_marker_at_a_reads_end_is_marked_cut() {
    // Error lines of 763 to 769 bytes end the first read: none fits beside
    // the marker's line, and each is cut at a character, marked.
    for length in 763..=769 {
        let hint = hint!("the excerpt").with(format_args!("of an error line of {length} bytes"));
        let error = format!("wmonad.hs:1:1: error: {}", "e".repeat(length - 22));
        let read = BuildOutput {
            head: format!("{error}\n"),
            tail: Some("the end".to_owned()),
        };
        let (excerpt, _) = read.excerpt();
        assert_starts_with(&hint, "wmonad.hs:1:1: error: eee", &excerpt);
        assert_ends_with(&hint, CUT_MARKER, &excerpt);
        assert_that(
            &hint,
            &hint!("at most the cut's bytes"),
            &excerpt,
            |excerpt| escaped(excerpt) <= TEXT_CAP,
        );
    }
}

#[test]
fn a_long_last_line_before_blank_lines_keeps_its_end() {
    let log = format!("first\nsecond\n{}\n\n \n", "y".repeat(900));
    let (excerpt, _) = build_excerpt(&log);
    assert_starts_with!("the cut last line", CUT_MARKER, &excerpt);
    assert_ends_with!("the cut last line", "yyyy", &excerpt);
    assert_eq!(escaped(&excerpt), TEXT_CAP);
    // Blank lines after a short last line go too.
    assert_eq!(build_excerpt("first\nlast\n\n\n").0, "first\nlast");
}

#[test]
fn an_indented_error_mark_starts_no_excerpt() {
    let log = "note\n    inner: error: quoted\nlast";
    assert_eq!(build_excerpt(log), (log.to_owned(), None));
}

#[test]
fn a_first_error_longer_than_the_cut_is_cut_at_a_character() {
    let log = format!("wmonad.hs:1:1: error: {}", "\u{1}".repeat(TEXT_CAP));
    let (excerpt, _) = build_excerpt(&log);
    assert_ends_with!("the cut error", CUT_MARKER, &excerpt);
    assert_starts_with!("the cut error", "wmonad.hs:1:1: error: ", &excerpt);
    assert!(
        escaped(&excerpt) <= TEXT_CAP,
        "the excerpt fits the ring's cut"
    );
}

#[test]
fn an_error_place_reads_from_each_form_ghc_writes() {
    let place = |line: &str| build_excerpt(line).1;
    let at = |file: &str, line| {
        Some(Location {
            file: file.to_owned(),
            line,
        })
    };
    assert_eq!(place("wmonad.hs:12:3: error: x"), at("wmonad.hs", 12));
    assert_eq!(
        place("lib/Keys.hs:(3,17)-(4,2): error: x"),
        at("lib/Keys.hs", 3)
    );
    assert_eq!(place("wmonad.hs:7:3-9: error: x"), at("wmonad.hs", 7));
    assert_eq!(place("<no location info>: error: x"), None);
    assert_eq!(place(":3:1: error: x"), None);
    assert_eq!(place("wmonad.hs:x: error: x"), None);
}

proptest! {
    #[test]
    fn a_build_excerpt_always_fits_the_rings_cut(output in ".{0,3000}") {
        let (excerpt, _) = build_excerpt(&output);
        prop_assert!(escaped(&excerpt) <= TEXT_CAP);
    }
}

#[test]
fn a_failed_steps_diagnostic_names_the_kept_log_and_carries_the_excerpt_at_its_place() {
    let log = ghc_log();
    let d = build_failed(
        BuildFailure::StepFailed,
        "ghc --make wmonad.hs: failed with exit code 1 after 2s300ms.",
        Some("~/.local/state/wmonad/logs/build-error.log"),
        Some(&BuildOutput::whole(log.clone())),
        Some("super+q"),
        BuildAt::Rebuild,
    );
    let (excerpt, place) = build_excerpt(&log);
    assert_eq!(
        d,
        Diagnostic {
            code: Code::BuildStepFailed,
            severity: Severity::Error,
            what: "The config's build failed, so the WM that runs keeps running: ghc --make wmonad.hs: failed with exit code 1 after 2s300ms.".to_owned(),
            next: "Fix the first error in the build's output, then press super+q to build again. The build's whole output is in ~/.local/state/wmonad/logs/build-error.log.".to_owned(),
            location: place,
            subject: None,
            output: Some(excerpt),
        }
    );
}

#[test]
fn each_kind_of_build_failure_has_a_code_of_its_own() {
    let codes: Vec<Code> = [
        BuildFailure::StepFailed,
        BuildFailure::LeftNoWm,
        BuildFailure::ToolMissing,
        BuildFailure::CannotWrite,
        BuildFailure::CheckFoundErrors,
        BuildFailure::CheckUnreadable,
        BuildFailure::CheckGaveNoReport,
        BuildFailure::CheckTimedOut,
    ]
    .into_iter()
    .map(|failure| build_failed(failure, "m", None, None, None, BuildAt::Rebuild).code)
    .chain([
        build_no_result(None, None).code,
        build_did_not_start("no such file", None).code,
    ])
    .collect();
    assert_eq!(
        codes,
        [
            Code::BuildStepFailed,
            Code::BuildLeftNoWm,
            Code::BuildToolMissing,
            Code::BuildCannotWrite,
            Code::BuildCheckFailed,
            Code::BuildCheckFailed,
            Code::BuildCheckFailed,
            Code::BuildCheckTimedOut,
            Code::BuildNoResult,
            Code::BuildDidNotStart
        ]
    );
    let missing = build_failed(
        BuildFailure::ToolMissing,
        "ghc is not on PATH.",
        None,
        Some(&BuildOutput::whole(String::new())),
        None,
        BuildAt::Rebuild,
    );
    assert_eq!((missing.output, missing.location), (None, None));
    assert_contains!(
        "a missing tool's next step",
        "Install the tool",
        &missing.next
    );
    assert_contains!(
        "a full disk's next step",
        "Make room",
        &build_failed(
            BuildFailure::CannotWrite,
            "m",
            None,
            None,
            None,
            BuildAt::Rebuild
        )
        .next
    );
    assert_contains!(
        "no WM's next step",
        "leave the WM",
        &build_failed(
            BuildFailure::LeftNoWm,
            "m",
            None,
            None,
            None,
            BuildAt::Rebuild
        )
        .next
    );
    assert_contains!(
        "no WM's what",
        "made no WM",
        &build_failed(
            BuildFailure::LeftNoWm,
            "m",
            None,
            None,
            None,
            BuildAt::Rebuild
        )
        .what
    );
}

#[test]
fn a_failed_check_and_a_build_without_a_result_say_what_went_wrong() {
    let unchecked = build_failed(
        BuildFailure::CheckGaveNoReport,
        "it exited with code 3",
        Some("~/build-error.log"),
        None,
        None,
        BuildAt::Rebuild,
    );
    assert_contains!(
        "a failed check's what",
        "check of its config ended without a report, so the WM that runs keeps running: it exited with code 3",
        &unchecked.what
    );
    assert_contains!(
        "a failed check's next step",
        "The build's whole output is in ~/build-error.log.",
        &unchecked.next
    );
    assert_contains!(
        "a reaped build with no result",
        "exit status: 3",
        &build_no_result(
            Some(std::os::unix::process::ExitStatusExt::from_raw(3 << 8)),
            None
        )
        .what
    );
    assert_contains!(
        "a lost build with no result",
        "could not be reaped",
        &build_no_result(None, None).what
    );
    assert_contains!(
        "a build that did not start",
        ": no such file.",
        &build_did_not_start("no such file", None).what
    );
}

#[test]
fn each_kind_of_failed_check_says_what_it_is_apart_from_the_others() {
    for (at, ending) in [
        (BuildAt::Rebuild, " the WM that runs keeps running: m"),
        (BuildAt::Start, " the last WM that built starts: m"),
    ] {
        let whats = [
            BuildFailure::CheckFoundErrors,
            BuildFailure::CheckUnreadable,
            BuildFailure::CheckGaveNoReport,
            BuildFailure::CheckTimedOut,
        ]
        .map(|failure| build_failed(failure, "m", None, None, None, at).what);
        assert_contains!("errors it could not read", "could not read them", &whats[0]);
        assert_contains!(
            "a report that does not read",
            "a report that wmonad could not read",
            &whats[1]
        );
        assert_contains!("no report", "ended without a report", &whats[2]);
        assert_contains!(
            "no time left",
            "did not finish in time, so wmonad stopped it, and",
            &whats[3]
        );
        // Each says what follows from where the build ran.
        for what in &whats {
            assert_ends_with!("what a failed check says", ending, what);
        }
    }
}

/// Each diagnostic of a build that failed, of each kind, in a session
/// whose restart chord is `restart`.
fn each_failed_build(restart: Option<&str>) -> [Diagnostic; 10] {
    [
        build_failed(
            BuildFailure::StepFailed,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_failed(
            BuildFailure::LeftNoWm,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_failed(
            BuildFailure::ToolMissing,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_failed(
            BuildFailure::CannotWrite,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_failed(
            BuildFailure::CheckFoundErrors,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_failed(
            BuildFailure::CheckUnreadable,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_failed(
            BuildFailure::CheckGaveNoReport,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_failed(
            BuildFailure::CheckTimedOut,
            "m",
            None,
            None,
            restart,
            BuildAt::Rebuild,
        ),
        build_no_result(None, restart),
        build_did_not_start("no such file", restart),
    ]
}

#[test]
fn each_failed_builds_next_step_names_the_sessions_restart_chord() {
    for d in each_failed_build(Some("super+alt+q")) {
        assert_contains!(
            "a failed build's next step",
            "then press super+alt+q to build again.",
            &d.next
        );
    }
}

#[test]
fn each_failed_builds_next_step_with_no_restart_chord_says_to_restart_the_session() {
    for d in each_failed_build(None) {
        assert_contains!(
            "a failed build's next step",
            "then restart the session to build again.",
            &d.next
        );
        assert_not_contains!("a failed build's next step", "press", &d.next);
    }
}

#[test]
fn a_failed_build_at_start_says_the_last_wm_starts() {
    for failure in [
        BuildFailure::StepFailed,
        BuildFailure::LeftNoWm,
        BuildFailure::ToolMissing,
        BuildFailure::CannotWrite,
    ] {
        let d = build_failed(
            failure,
            "m",
            Some("~/.local/state/wmonad/logs/build-error.log"),
            None,
            Some("super+q"),
            BuildAt::Start,
        );
        assert_contains!(
            "a failed build at the session's start",
            "the last WM that built starts",
            &d.what
        );
        assert_not_contains!(
            "a failed build at the session's start",
            "keeps running",
            &d.what
        );
        assert_contains!(
            "a failed build at the session's start",
            "then press super+q to build again.",
            &d.next
        );
        assert_contains!(
            "a failed build at the session's start",
            "The build's whole output is in ~/.local/state/wmonad/logs/build-error.log.",
            &d.next
        );
    }
}

#[test]
fn a_path_under_home_shows_with_a_tilde() {
    let home = Some(OsStr::new("/home/u"));
    assert_eq!(
        shown_path("/home/u/.local/state/wmonad/logs/build-error.log", home),
        "~/.local/state/wmonad/logs/build-error.log"
    );
    assert_eq!(shown_path("/home/u", home), "~");
    assert_eq!(shown_path("/home/u/x", Some(OsStr::new("/home/u/"))), "~/x");
    assert_eq!(shown_path("/home/user/x", home), "/home/user/x");
    assert_eq!(shown_path("/tmp/x", home), "/tmp/x");
    assert_eq!(shown_path("/home/u/x", None), "/home/u/x");
    assert_eq!(shown_path("/x", Some(OsStr::new(""))), "/x");
}
