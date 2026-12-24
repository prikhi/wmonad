//! Each assertion's pass, the exact message of its failure, and the line
//! a failure names. The exact text is compared here, and only here,
//! because the message is what this crate makes.

use std::cell::{Cell, RefCell};
use std::panic::{self, AssertUnwindSafe};
use std::process::Command;
use std::sync::Once;

use proptest::test_runner::{Config, TestError, TestRunner};
use test_assert::{
    Hint, assert_all, assert_contains, assert_distinct, assert_elem, assert_ends_with, assert_err,
    assert_exactly, assert_exit, assert_len, assert_matches, assert_none, assert_not_contains,
    assert_not_elem, assert_ok, assert_one, assert_same_elements, assert_some, assert_starts_with,
    assert_that, checked, hint,
};

/// No elements, of a type that an empty literal alone does not say.
const NO_CHARS: &[char] = &[];
/// No bytes.
const NO_BYTES: &[u8] = &[];

/// A failed assertion: its message, and where it says it failed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    message: String,
    file: String,
    line: u32,
}

thread_local! {
    /// Whether this thread expects the panic it is about to catch. Such a
    /// panic is recorded and not printed.
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// The last panic of this thread, as the panic hook saw it.
    static LAST: RefCell<Option<Failure>> = const { RefCell::new(None) };
}

/// Install, once, a panic hook that records the panic of a thread, and
/// prints it only when the thread did not expect it.
fn record_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let print = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let message = info
                .payload()
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    info.payload()
                        .downcast_ref::<&str>()
                        .map(|text| (*text).to_owned())
                })
                .unwrap_or_default();
            let (file, line) = info.location().map_or_else(
                || (String::new(), 0),
                |place| (place.file().to_owned(), place.line()),
            );
            LAST.with_borrow_mut(|last| {
                *last = Some(Failure {
                    message,
                    file,
                    line,
                });
            });
            // A failure of the test itself still shows, as without the hook.
            if !QUIET.get() {
                print(info);
            }
        }));
    });
}

/// The failure of a body that must fail. The body's panic is caught, and
/// a hook records its message and its place.
#[track_caller]
fn failure<R>(body: impl FnOnce() -> R) -> Failure {
    record_panics();
    LAST.with_borrow_mut(|last| *last = None);
    QUIET.set(true);
    let outcome = panic::catch_unwind(AssertUnwindSafe(body));
    QUIET.set(false);
    assert!(outcome.is_err(), "the body passed, and must fail");
    LAST.with_borrow_mut(Option::take)
        .unwrap_or_else(|| panic!("the body failed, and the hook saw no panic"))
}

/// The message of a body that must fail.
#[track_caller]
fn message<R>(body: impl FnOnce() -> R) -> String {
    failure(body).message
}

#[test]
fn ok_and_err_give_the_inside() {
    assert_eq!(assert_ok!("the parse", Ok::<_, String>(7)), 7);
    assert_eq!(assert_err!("the parse", Err::<u32, _>("no")), "no");
    assert_eq!(
        message(|| assert_ok!("the parse", Err::<u32, _>("no"))),
        r#"the parse: Got Err("no"), Expected an Ok"#
    );
    assert_eq!(
        message(|| assert_err!("the parse", Ok::<_, String>(7))),
        "the parse: Got Ok(7), Expected an Err"
    );
}

#[test]
fn some_gives_the_inside_and_none_passes_on_none() {
    assert_eq!(assert_some!("the first", Some('a')), 'a');
    assert_none!("the rest", None::<char>);
    assert_eq!(
        message(|| assert_some!("the first", None::<char>)),
        "the first: Got None, Expected a Some"
    );
    assert_eq!(
        message(|| assert_none!("the rest", Some('a'))),
        "the rest: Got Some('a'), Expected None"
    );
}

#[test]
fn one_and_exactly_give_the_elements() {
    assert_eq!(assert_one!("the replies", vec!['a']), 'a');
    assert_eq!(assert_one!("the replies", Some('a')), 'a');
    let [first, second] = assert_exactly!("the replies", vec!['a', 'b']);
    assert_eq!([first, second], ['a', 'b']);
    let []: [char; 0] = assert_exactly!("the replies", Vec::new());
    assert_eq!(
        message(|| assert_one!("the replies", Vec::<char>::new())),
        "the replies: Got [] (0 elements), Expected exactly 1 element"
    );
    assert_eq!(
        message(|| assert_one!("the replies", vec![1, 2])),
        "the replies: Got [1, 2] (2 elements), Expected exactly 1 element"
    );
    assert_eq!(
        message(|| -> [u8; 2] { assert_exactly!("the replies", vec![1]) }),
        "the replies: Got [1] (1 element), Expected exactly 2 elements"
    );
}

#[test]
fn len_counts_the_elements() {
    assert_len!("the tags", 2, &['a', 'b']);
    assert_len!("the tags", 0, NO_CHARS);
    assert_eq!(
        message(|| assert_len!("the tags", 3, &['a', 'b'])),
        "the tags: Got ['a', 'b'] (2 elements), Expected 3 elements"
    );
    assert_eq!(
        message(|| assert_len!("the tags", 1, &['a', 'b'])),
        "the tags: Got ['a', 'b'] (2 elements), Expected 1 element"
    );
    assert_eq!(
        message(|| assert_len!("the tags", 0, &['a'])),
        "the tags: Got ['a'] (1 element), Expected 0 elements"
    );
}

#[test]
fn elem_and_not_elem_look_for_an_element() {
    assert_elem!("the outputs", &2, &[1, 2, 3]);
    // The element and the collection's own may be of two types that compare.
    assert_elem!("the names", "b", &["a".to_owned(), "b".to_owned()]);
    assert_not_elem!("the names", "c", &["a".to_owned(), "b".to_owned()]);
    assert_not_elem!("the outputs", &4, &[1, 2, 3]);
    assert_eq!(
        message(|| assert_elem!("the outputs", &4, &[1, 2, 3])),
        "the outputs: Got [1, 2, 3], Expected the element 4 among them"
    );
    assert_eq!(
        message(|| assert_not_elem!("the outputs", &2, &[1, 2, 3])),
        "the outputs: Got [1, 2, 3], Expected no element 2 among them"
    );
}

#[test]
fn same_elements_ignores_the_order_and_counts_each_element() {
    assert_same_elements!("the windows", &[1, 2, 2], &[2, 1, 2]);
    assert_same_elements!("the windows", NO_BYTES, &[]);
    assert_eq!(
        message(|| assert_same_elements!("the windows", &[1, 2], &[3, 1])),
        "the windows: Got [3, 1], Expected the elements of [1, 2] in any order (missing [2], extra [3])"
    );
    // An element that is there once is not there twice.
    assert_eq!(
        message(|| assert_same_elements!("the windows", &[1, 2, 2], &[1, 2])),
        "the windows: Got [1, 2], Expected the elements of [1, 2, 2] in any order (missing [2], extra [])"
    );
    assert_eq!(
        message(|| assert_same_elements!("the windows", &[1], &[1, 1])),
        "the windows: Got [1, 1], Expected the elements of [1] in any order (missing [], extra [1])"
    );
}

#[test]
fn distinct_names_the_elements_that_are_there_twice() {
    assert_distinct!("the windows", &[2, 1, 3]);
    // Elements that only compare for equality, such as floats, will do.
    assert_distinct!("the ratios", &[0.5, 0.66]);
    assert_same_elements!("the ratios", &[0.5, 0.66], &[0.66, 0.5]);
    assert_distinct!("the windows", NO_BYTES);
    assert_eq!(
        message(|| assert_distinct!("the windows", &[2, 1, 2, 3, 1, 2])),
        "the windows: Got [2, 1, 2, 3, 1, 2], Expected no element twice (repeated [2, 1])"
    );
}

#[test]
fn all_shows_the_elements_that_fail() {
    assert_all!("the counts", "every count even", &[2, 4], |count| count % 2
        == 0);
    assert_all!("the counts", "every count even", NO_BYTES, |count| count
        % 2
        == 0);
    assert_eq!(
        message(
            || assert_all!("the counts", "every count even", &[2, 3, 5], |count| count
                % 2
                == 0)
        ),
        "the counts: Got [3, 5] among 3 elements, Expected every count even"
    );
}

#[test]
fn text_assertions_look_for_a_fragment() {
    assert_contains!("the message", "b", "abc");
    assert_not_contains!("the message", "ac", "abc");
    assert_starts_with!("the line", "ab", "abc");
    assert_ends_with!("the line", "bc", "abc");
    assert_eq!(
        message(|| assert_contains!("the message", "ac", "abc")),
        r#"the message: Got "abc", Expected it to contain "ac""#
    );
    assert_eq!(
        message(|| assert_not_contains!("the message", "bc", "abc")),
        r#"the message: Got "abc", Expected it not to contain "bc""#
    );
    assert_eq!(
        message(|| assert_starts_with!("the line", "bc", "abc")),
        r#"the line: Got "abc", Expected it to start with "bc""#
    );
    assert_eq!(
        message(|| assert_ends_with!("the line", "ab", "abc")),
        r#"the line: Got "abc", Expected it to end with "ab""#
    );
}

#[test]
fn that_checks_any_property() {
    assert_that!("the count", "an even number", &4, |count| count % 2 == 0);
    assert_eq!(
        message(|| assert_that!("the count", "an even number", &5, |count| count % 2 == 0)),
        "the count: Got 5, Expected an even number"
    );
}

/// A reply, to take apart by pattern.
#[derive(Debug)]
enum Reply {
    Answered(u32),
    Refused(String),
}

#[test]
fn matches_gives_what_the_pattern_takes() {
    assert_eq!(
        assert_matches!("the reply", Reply::Answered(3), Reply::Answered(count) => count),
        3
    );
    assert_matches!(
        "the reply",
        Reply::Refused("busy".to_owned()),
        Reply::Refused(_)
    );
    assert_matches!("the reply", Reply::Answered(3), Reply::Answered(count) if count > 2);
    // By reference: the value is still the test's afterwards.
    let reply = Reply::Refused("busy".to_owned());
    let why = assert_matches!("the reply", &reply, Reply::Refused(why) => why.as_str());
    assert_eq!((why, matches!(reply, Reply::Refused(_))), ("busy", true));
    assert_eq!(
        message(
            || assert_matches!("the reply", Reply::Refused("busy".to_owned()), Reply::Answered(count) => count)
        ),
        r#"the reply: Got Refused("busy"), Expected Reply::Answered(count)"#
    );
    assert_eq!(
        message(
            || assert_matches!("the reply", Reply::Answered(1), Reply::Answered(count) if count > 2)
        ),
        "the reply: Got Answered(1), Expected Reply::Answered(count) if count > 2"
    );
    // A pattern that matches every value only takes the value apart.
    assert_eq!(
        assert_matches!("the pair", (1, 2), (first, second) => first + second),
        3
    );
    assert_matches!("the pair", (1, 2), _);
    // A built hint goes after `hint:`.
    assert_eq!(
        message(
            || assert_matches!(hint: hint!("the reply to request").with(3), Reply::Answered(1), Reply::Refused(_))
        ),
        "the reply to request 3: Got Answered(1), Expected Reply::Refused(_)"
    );
}

#[test]
fn waits_exit_shows_what_the_process_wrote() {
    let run = |script: &str| {
        Command::new("sh")
            .args(["-c", script])
            .output()
            .unwrap_or_else(|error| panic!("sh did not start: {error}"))
    };
    assert_exit!("the run of a script", 3, &run("exit 3"));
    let failed = message(|| {
        assert_exit!(
            "the run of a script",
            0,
            &run("echo out; echo oops >&2; exit 3")
        );
    });
    assert_eq!(
        failed,
        r#"the run of a script: Got exit status: 3 with stdout "out\n" and stderr "oops\n", Expected exit code 0"#
    );
}

#[test]
fn a_built_hint_carries_a_detail_without_the_spaces_at_its_ends() {
    assert_eq!(hint!("the reply").to_string(), "the reply");
    assert_eq!(
        hint!("the reply to").with("request 3").to_string(),
        "the reply to request 3"
    );
    assert_eq!(
        hint!("the reply to").with(" request 3\n").to_string(),
        "the reply to request 3"
    );
    // Each of the seven characters that count as a space is trimmed.
    assert_eq!(
        hint!("the reply to")
            .with(" \t\n\r\u{b}\u{c}\u{a0}3\u{a0}\u{c}\u{b}\r\n\t ")
            .to_string(),
        "the reply to 3"
    );
    // Characters near them are kept.
    for near in ["\u{2003}3", "\u{85}3", "\u{1f}3", "3\u{2003}", "_3_"] {
        assert_eq!(
            hint!("the reply to").with(near).to_string(),
            format!("the reply to {near}")
        );
    }
    assert_eq!(
        hint!("the reply to").with("\u{a0}3\u{c}").to_string(),
        "the reply to 3"
    );
    assert_eq!(hint!("the reply").with("  ").to_string(), "the reply");
    assert_eq!(hint!("the reply").with("").to_string(), "the reply");
    assert_eq!(
        message(|| assert_ok(
            &hint!("the number parsed from").with("x7"),
            "x7".parse::<u32>()
        )),
        "the number parsed from x7: Got Err(ParseIntError { kind: InvalidDigit }), Expected an Ok"
    );
}

#[test]
fn a_hint_that_says_nothing_is_refused() {
    // Positive controls: a hint that says something is its own text.
    assert_eq!(checked("the first"), "the first");
    assert_eq!(checked("a"), "a");
    assert_eq!(checked("two  words"), "two  words");
    // 80 characters, the most a hint may have, also when one is two bytes.
    let longest =
        "the reply that the compositor sends back once the first session start has passed";
    assert_eq!((checked(longest).chars().count(), longest.len()), (80, 80));
    let accented =
        "the r\u{e9}ply that the compositor sends back once the first session start has passed";
    assert_eq!(
        (checked(accented).chars().count(), accented.len()),
        (80, 81)
    );
    // Characters near the spaces are no spaces.
    // The copyright sign shares its first byte with the no-break space.
    for near in [
        "a_",
        "_a",
        "a\u{2003}",
        "\u{2003}a",
        "a\u{1f}",
        "a\u{85}",
        "\u{a9}",
    ] {
        assert_eq!(checked(near), near);
    }
    let refused: &[(&'static str, &str)] = &[
        ("", "This hint is empty."),
        (" ", "This hint is only spaces."),
        (" \t\n ", "This hint is only spaces."),
        ("\u{a0}", "This hint is only spaces."),
        (" the first", "This hint starts with a space."),
        ("\tthe first", "This hint starts with a space."),
        ("\u{a0}the first", "This hint starts with a space."),
        ("the first ", "This hint ends with a space."),
        ("the first\n", "This hint ends with a space."),
        ("the first\r", "This hint ends with a space."),
        ("the first\u{b}", "This hint ends with a space."),
        ("the first\u{c}", "This hint ends with a space."),
        ("the first\u{a0}", "This hint ends with a space."),
        (
            "the reply that the compositor sends back once the first session start has passed!",
            "This hint is longer than 80 characters.",
        ),
    ];
    for (text, why) in refused {
        let said = message(|| checked(text));
        assert_starts_with(
            &hint!("the refusal of the hint").with(format!("{text:?}")),
            why,
            &said,
        );
    }
}

#[test]
fn a_failure_names_the_line_of_the_test() {
    let here = line!();
    let failures = [
        failure(|| assert_ok!("x", Err::<u8, _>('a'))),
        failure(|| assert_err!("x", Ok::<_, u8>('a'))),
        failure(|| assert_some!("x", None::<u8>)),
        failure(|| assert_none!("x", Some('a'))),
        failure(|| assert_one!("x", vec![1, 2])),
        failure(|| -> [u8; 2] { assert_exactly!("x", vec![1]) }),
        failure(|| assert_len!("x", 1, &[1, 2])),
        failure(|| assert_elem!("x", &4, &[1])),
        failure(|| assert_not_elem!("x", &1, &[1])),
        failure(|| assert_same_elements!("x", &[1], &[2])),
        failure(|| assert_distinct!("x", &[1, 1])),
        failure(|| assert_all!("x", "y", &[1], |_| false)),
        failure(|| assert_contains!("x", "d", "abc")),
        failure(|| assert_not_contains!("x", "b", "abc")),
        failure(|| assert_starts_with!("x", "b", "abc")),
        failure(|| assert_ends_with!("x", "b", "abc")),
        failure(|| assert_that!("x", "y", &5, |_| false)),
        failure(|| assert_matches!("x", Some(1), None)),
        failure(|| assert_ok(&hint!("x").with(1), Err::<u8, _>('a'))),
        failure(|| test_assert::bytes::unhex("0")),
        failure(|| test_assert::bytes::unhex("zz")),
    ];
    let end = line!();
    // Each failure names a line of this test, and the calls above sit in
    // order, so the lines rise. A failure that lost its caller would name
    // a line of the crate's own source.
    let lines: Vec<u32> = failures.iter().map(|failed| failed.line).collect();
    assert_that!(
        "the lines of the failures",
        "rising lines inside the test",
        &lines,
        |lines| lines.is_sorted_by(|before, after| before < after)
            && lines.iter().all(|line| (here..end).contains(line))
    );
    assert_len!("the failures", 21, &failures);
    assert_all!(
        "the files of the failures",
        "every one this file",
        &failures,
        |failed| failed.file.ends_with("tests/assertions.rs")
    );
}

#[test]
fn a_call_over_several_lines_names_its_first_line() {
    let here = line!();
    #[rustfmt::skip]
    let spread = failure(|| assert_ok!(
        "x",
        Err::<u8, _>('a'),
    ));
    #[rustfmt::skip]
    let matched = failure(|| assert_matches!(
        "x",
        Some(1),
        None,
    ));
    assert_eq!((spread.line, matched.line), (here + 2, here + 7));
}

/// A helper of a test, as a test would write one: it tracks its caller.
#[track_caller]
fn even(count: u32) {
    assert_that!("the count", "an even number", &count, |count| count % 2
        == 0);
}

/// The same helper without the attribute.
fn even_untracked(count: u32) {
    assert_that!("the count", "an even number", &count, |count| count % 2
        == 0);
}

#[test]
fn a_helper_that_tracks_its_caller_names_the_line_of_the_test() {
    let here = line!();
    let tracked = failure(|| even(5));
    let untracked = failure(|| even_untracked(5));
    assert_eq!(tracked.line, here + 1);
    // Without the attribute the failure names the line inside the helper.
    assert_that!(
        "the line of a failure through a helper that does not track",
        "a line above the test",
        &untracked.line,
        |line| *line < here
    );
}

#[test]
fn a_failing_property_still_shrinks() {
    let mut runner = TestRunner::new(Config {
        failure_persistence: None,
        ..Config::default()
    });
    // The assertion panics inside the property, as it would in `proptest!`.
    // The runner takes the panic as a failed case and shrinks the number.
    record_panics();
    QUIET.set(true);
    let outcome = runner.run(&(0_u32..1000), |number| {
        assert_that!("the number", "a number under 50", &number, |small| *small
            < 50);
        Ok(())
    });
    QUIET.set(false);
    // The smallest number that fails, with the assertion's message as the reason.
    let (reason, smallest) = assert_matches!(
        "the outcome of a property that must fail",
        outcome,
        Err(TestError::Fail(reason, smallest)) => (reason.to_string(), smallest)
    );
    assert_eq!(smallest, 50);
    assert_contains!(
        "the reason the property failed",
        "the number: Got 50, Expected a number under 50",
        &reason
    );
}

#[test]
fn hex_and_unhex_undo_each_other() {
    assert_eq!(test_assert::bytes::hex(&[0x00, 0xa1, 0xff]), "00a1ff");
    assert_eq!(test_assert::bytes::hex(&[]), "");
    assert_eq!(test_assert::bytes::unhex("00a1FF"), [0x00, 0xa1, 0xff]);
    assert_eq!(test_assert::bytes::unhex(""), Vec::<u8>::new());
    let all: Vec<u8> = (0..=u8::MAX).collect();
    assert_eq!(
        test_assert::bytes::unhex(&test_assert::bytes::hex(&all)),
        all
    );
    // A character of several bytes is named whole, whatever the length.
    assert_eq!(
        message(|| test_assert::bytes::unhex("aéb")),
        r#"the hexadecimal text: Got "aéb", Expected hexadecimal digits only, and found 'é'"#
    );
    // A text that breaks both rules names the stray character first.
    assert_eq!(
        message(|| test_assert::bytes::unhex("zzz")),
        r#"the hexadecimal text: Got "zzz", Expected hexadecimal digits only, and found 'z'"#
    );
    // Bytes that a test dropped without a word would let it pass for another reason.
    assert_eq!(
        message(|| test_assert::bytes::unhex("0a1")),
        r#"the hexadecimal text: Got "0a1", Expected two digits for each byte, and found an odd digit at the end"#
    );
    assert_eq!(
        message(|| test_assert::bytes::unhex("zz0b")),
        r#"the hexadecimal text: Got "zz0b", Expected hexadecimal digits only, and found 'z'"#
    );
}

/// The type of a hint is public, so a helper of a test can take one.
#[test]
fn a_hint_is_a_value_a_helper_can_take() {
    #[track_caller]
    fn parsed(hint: &Hint, text: &str) -> u32 {
        assert_ok(hint, text.parse())
    }
    assert_eq!(parsed(&hint!("the count"), "7"), 7);
}
