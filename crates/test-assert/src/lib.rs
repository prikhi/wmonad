//! Assertions that name what failed.
//!
//! A test often looks at a value through a function before it goes on.
//! It takes the value apart on the assumption that it has one shape, or
//! it checks a property of it. Each assertion here does one of the two.
//! A failure shows your hint, the value the test got, what the assertion
//! expected, and the line of the test that called it.
//!
//! ```should_panic
//! use test_assert::assert_ok;
//!
//! let reply: Result<u32, String> = Err("no verb".to_owned());
//! // Panics with: the parsed reply: Got Err("no verb"), Expected an Ok
//! let count = assert_ok!("the parsed reply", reply);
//! assert_eq!(count, 3);
//! ```
//!
//! Each assertion is a macro and a function of the same name. The macro
//! takes the hint as a string literal and checks it while the test
//! compiles. The function takes a [`Hint`], for a hint that carries what
//! only the running test knows:
//!
//! ```
//! use test_assert::{assert_ok, hint};
//!
//! for input in ["1", "2"] {
//!     let number: u32 = assert_ok(&hint!("the number parsed from").with(input), input.parse());
//!     assert!(number > 0);
//! }
//! ```
//!
//! Two assertions are general. [`assert_matches!`] takes a value apart
//! with any pattern, and [`assert_that!`] checks any property. The others
//! are one of the two with the pattern or the check fixed, so that the
//! failure can say what was expected.
//!
//! A helper of your own that calls an assertion needs `#[track_caller]`.
//! Without it, a failure names the line inside the helper. A closure
//! cannot carry the attribute. An assertion that is passed as a function,
//! such as `.map(assert_some)`, loses its caller too. Call it from the
//! test itself.

#![forbid(unsafe_code)]

pub mod bytes;
mod hint;

use std::fmt::Debug;
use std::process::Output;

pub use hint::{Hint, checked};

/// Fail the test: the hint, what the value was, and what was expected.
#[track_caller]
fn failed(hint: &Hint, got: &str, expected: &str) -> ! {
    panic!("{hint}: Got {got}, Expected {expected}");
}

/// How many elements, in words: `1 element`, `2 elements`.
fn element_count(count: usize) -> String {
    if count == 1 {
        "1 element".to_owned()
    } else {
        format!("{count} elements")
    }
}

/// The value inside an `Ok`. An `Err` fails the test.
#[track_caller]
pub fn assert_ok<T, E: Debug>(hint: &Hint, result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => failed(hint, &format!("Err({error:?})"), "an Ok"),
    }
}

/// The error inside an `Err`. An `Ok` fails the test.
#[track_caller]
pub fn assert_err<T: Debug, E>(hint: &Hint, result: Result<T, E>) -> E {
    match result {
        Ok(value) => failed(hint, &format!("Ok({value:?})"), "an Err"),
        Err(error) => error,
    }
}

/// The value inside a `Some`. A `None` fails the test.
#[track_caller]
#[expect(
    clippy::option_if_let_else,
    reason = "a closure does not track its caller, so the failure would name a line of this file"
)]
pub fn assert_some<T>(hint: &Hint, option: Option<T>) -> T {
    match option {
        Some(value) => value,
        None => failed(hint, "None", "a Some"),
    }
}

/// The value is `None`. A `Some` fails the test.
#[track_caller]
pub fn assert_none<T: Debug>(hint: &Hint, option: Option<T>) {
    if let Some(value) = option {
        failed(hint, &format!("Some({value:?})"), "None");
    }
}

/// The only element of a collection that holds exactly one.
#[track_caller]
pub fn assert_one<I>(hint: &Hint, elements: I) -> I::Item
where
    I: IntoIterator,
    I::Item: Debug,
{
    let [only] = assert_exactly(hint, elements);
    only
}

/// The elements of a collection that holds exactly `N`, as an array to
/// take apart: `let [first, second] = assert_exactly(hint, replies);`.
#[track_caller]
pub fn assert_exactly<const N: usize, I>(hint: &Hint, elements: I) -> [I::Item; N]
where
    I: IntoIterator,
    I::Item: Debug,
{
    let elements: Vec<I::Item> = elements.into_iter().collect();
    match <[I::Item; N]>::try_from(elements) {
        Ok(exactly) => exactly,
        Err(elements) => failed(
            hint,
            &format!("{elements:?} ({})", element_count(elements.len())),
            &format!("exactly {}", element_count(N)),
        ),
    }
}

/// The collection holds this many elements. A failure shows the elements.
#[track_caller]
pub fn assert_len<T: Debug>(hint: &Hint, count: usize, elements: &[T]) {
    if elements.len() != count {
        failed(
            hint,
            &format!("{elements:?} ({})", element_count(elements.len())),
            &element_count(count),
        );
    }
}

/// The collection holds the element. Elements compare with `==`.
#[track_caller]
pub fn assert_elem<T, E>(hint: &Hint, element: &E, elements: &[T])
where
    T: Debug + PartialEq<E>,
    E: Debug + ?Sized,
{
    if !elements.iter().any(|held| held == element) {
        failed(
            hint,
            &format!("{elements:?}"),
            &format!("the element {element:?} among them"),
        );
    }
}

/// The collection does not hold the element. Elements compare with `==`.
#[track_caller]
pub fn assert_not_elem<T, E>(hint: &Hint, element: &E, elements: &[T])
where
    T: Debug + PartialEq<E>,
    E: Debug + ?Sized,
{
    if elements.iter().any(|held| held == element) {
        failed(
            hint,
            &format!("{elements:?}"),
            &format!("no element {element:?} among them"),
        );
    }
}

/// The collection holds the expected elements, each as many times, in any
/// order.
///
/// A failure also names the elements that are missing and the ones that
/// are extra. Elements compare with `==`, so a `NaN` equals nothing, not
/// even itself.
#[track_caller]
pub fn assert_same_elements<T: Debug + PartialEq>(hint: &Hint, expected: &[T], elements: &[T]) {
    let mut missing: Vec<&T> = expected.iter().collect();
    let mut extra = Vec::new();
    for element in elements {
        match missing.iter().position(|wanted| *wanted == element) {
            Some(found) => drop(missing.remove(found)),
            None => extra.push(element),
        }
    }
    if !(missing.is_empty() && extra.is_empty()) {
        failed(
            hint,
            &format!("{elements:?}"),
            &format!(
                "the elements of {expected:?} in any order (missing {missing:?}, extra {extra:?})"
            ),
        );
    }
}

/// No element is in the collection twice. A failure names the ones that
/// are. Elements compare with `==`.
#[track_caller]
pub fn assert_distinct<T: Debug + PartialEq>(hint: &Hint, elements: &[T]) {
    let mut seen: Vec<&T> = Vec::new();
    let mut repeated: Vec<&T> = Vec::new();
    for element in elements {
        if !seen.contains(&element) {
            seen.push(element);
        } else if !repeated.contains(&element) {
            repeated.push(element);
        }
    }
    if !repeated.is_empty() {
        failed(
            hint,
            &format!("{elements:?}"),
            &format!("no element twice (repeated {repeated:?})"),
        );
    }
}

/// Every element passes the check. A failure shows the elements that do
/// not.
#[track_caller]
pub fn assert_all<T: Debug>(
    hint: &Hint,
    expected: &Hint,
    elements: &[T],
    check: impl Fn(&T) -> bool,
) {
    let failing: Vec<&T> = elements.iter().filter(|element| !check(element)).collect();
    if !failing.is_empty() {
        failed(
            hint,
            &format!("{failing:?} among {}", element_count(elements.len())),
            &expected.to_string(),
        );
    }
}

/// The text holds the fragment.
#[track_caller]
pub fn assert_contains(hint: &Hint, fragment: &str, text: &str) {
    if !text.contains(fragment) {
        failed(
            hint,
            &format!("{text:?}"),
            &format!("it to contain {fragment:?}"),
        );
    }
}

/// The text does not hold the fragment.
#[track_caller]
pub fn assert_not_contains(hint: &Hint, fragment: &str, text: &str) {
    if text.contains(fragment) {
        failed(
            hint,
            &format!("{text:?}"),
            &format!("it not to contain {fragment:?}"),
        );
    }
}

/// The text starts with the fragment.
#[track_caller]
pub fn assert_starts_with(hint: &Hint, fragment: &str, text: &str) {
    if !text.starts_with(fragment) {
        failed(
            hint,
            &format!("{text:?}"),
            &format!("it to start with {fragment:?}"),
        );
    }
}

/// The text ends with the fragment.
#[track_caller]
pub fn assert_ends_with(hint: &Hint, fragment: &str, text: &str) {
    if !text.ends_with(fragment) {
        failed(
            hint,
            &format!("{text:?}"),
            &format!("it to end with {fragment:?}"),
        );
    }
}

/// The value passes the check. `expected` says what the check expects.
#[track_caller]
pub fn assert_that<T: Debug + ?Sized>(
    hint: &Hint,
    expected: &Hint,
    value: &T,
    check: impl FnOnce(&T) -> bool,
) {
    if !check(value) {
        failed(hint, &format!("{value:?}"), &expected.to_string());
    }
}

/// The process ended with this exit code. A failure shows what the
/// process wrote to its standard output and its standard error.
#[track_caller]
pub fn assert_exit(hint: &Hint, code: i32, output: &Output) {
    if output.status.code() != Some(code) {
        failed(
            hint,
            &format!(
                "{} with stdout {:?} and stderr {:?}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            ),
            &format!("exit code {code}"),
        );
    }
}

/// Fail an [`assert_matches!`] whose pattern did not match. The macro
/// calls this. Call the macro, not this function.
#[doc(hidden)]
#[track_caller]
pub fn no_match<T: Debug + ?Sized>(hint: &Hint, value: &T, pattern: &str) -> ! {
    failed(hint, &format!("{value:?}"), pattern)
}

/// What a pattern takes from the value. A value that the pattern does
/// not match fails the test, and the failure shows the pattern.
///
/// The hint comes first, as a string literal or, after `hint:`, as a
/// [`Hint`]. A pattern alone checks the shape. With `=> expression`, the
/// assertion gives what the expression makes of the pattern's bindings.
///
/// ```
/// use test_assert::assert_matches;
///
/// #[derive(Debug)]
/// enum Reply {
///     Answered(u32),
///     Refused(String),
/// }
///
/// let reply = Reply::Answered(3);
/// let count = assert_matches!("the reply", reply, Reply::Answered(count) => count);
/// assert_eq!(count, 3);
/// assert_matches!("the reply", Reply::Refused("busy".to_owned()), Reply::Refused(why) if why == "busy");
/// ```
#[macro_export]
macro_rules! assert_matches {
    (hint: $hint:expr, $value:expr, $pattern:pat $(if $guard:expr)? => $taken:expr $(,)?) => {
        match $value {
            $pattern $(if $guard)? => $taken,
            ref other => $crate::no_match(&$hint, other, stringify!($pattern $(if $guard)?)),
        }
    };
    (hint: $hint:expr, $value:expr, $pattern:pat $(if $guard:expr)? $(,)?) => {
        match $value {
            $pattern $(if $guard)? => (),
            ref other => $crate::no_match(&$hint, other, stringify!($pattern $(if $guard)?)),
        }
    };
    ($hint:literal, $($rest:tt)+) => {
        $crate::assert_matches!(hint: $crate::hint!($hint), $($rest)+)
    };
}

/// The macro form of each assertion: the same name as the function, with
/// the hint as a string literal that is checked while the test compiles.
macro_rules! literal_forms {
    ($dollar:tt $($(#[$doc:meta])* $name:ident;)+) => {
        $(
            $(#[$doc])*
            #[macro_export]
            macro_rules! $name {
                ($dollar hint:literal, $dollar ($dollar rest:tt)+) => {
                    $crate::$name(&$crate::hint!($dollar hint), $dollar ($dollar rest)+)
                };
                ($dollar ($dollar rest:tt)*) => {
                    compile_error!(concat!(
                        "`",
                        stringify!($name),
                        "!` takes a string literal as its hint, then its other arguments. For a hint built with `hint!(..).with(..)`, call the function `",
                        stringify!($name),
                        "`."
                    ))
                };
            }
        )+
    };
}

literal_forms! { $
    /// The value inside an `Ok`: [`assert_ok`](fn@crate::assert_ok) with a literal hint.
    assert_ok;
    /// The error inside an `Err`: [`assert_err`](fn@crate::assert_err) with a literal hint.
    assert_err;
    /// The value inside a `Some`: [`assert_some`](fn@crate::assert_some) with a literal hint.
    assert_some;
    /// The value is `None`: [`assert_none`](fn@crate::assert_none) with a literal hint.
    assert_none;
    /// The only element: [`assert_one`](fn@crate::assert_one) with a literal hint.
    assert_one;
    /// Exactly `N` elements: [`assert_exactly`](fn@crate::assert_exactly) with a literal hint.
    assert_exactly;
    /// This many elements: [`assert_len`](fn@crate::assert_len) with a literal hint.
    assert_len;
    /// The element is there: [`assert_elem`](fn@crate::assert_elem) with a literal hint.
    assert_elem;
    /// The element is not there: [`assert_not_elem`](fn@crate::assert_not_elem) with a literal hint.
    assert_not_elem;
    /// The same elements in any order: [`assert_same_elements`](fn@crate::assert_same_elements) with a literal hint.
    assert_same_elements;
    /// No element twice: [`assert_distinct`](fn@crate::assert_distinct) with a literal hint.
    assert_distinct;
    /// The text holds the fragment: [`assert_contains`](fn@crate::assert_contains) with a literal hint.
    assert_contains;
    /// The text lacks the fragment: [`assert_not_contains`](fn@crate::assert_not_contains) with a literal hint.
    assert_not_contains;
    /// The text starts with the fragment: [`assert_starts_with`](fn@crate::assert_starts_with) with a literal hint.
    assert_starts_with;
    /// The text ends with the fragment: [`assert_ends_with`](fn@crate::assert_ends_with) with a literal hint.
    assert_ends_with;
    /// The process's exit code: [`assert_exit`](fn@crate::assert_exit) with a literal hint.
    assert_exit;
}

/// The value passes the check: [`assert_that`](fn@crate::assert_that)
/// with the hint and what is expected as string literals, both checked
/// while the test compiles.
///
/// ```
/// use test_assert::assert_that;
///
/// assert_that!("the count", "an even number", &4, |count| count % 2 == 0);
/// ```
#[macro_export]
macro_rules! assert_that {
    ($hint:literal, $expected:literal, $($rest:tt)+) => {
        $crate::assert_that(&$crate::hint!($hint), &$crate::hint!($expected), $($rest)+)
    };
    ($($rest:tt)*) => {
        compile_error!(
            "`assert_that!` takes two string literals, the hint and what is expected, then its other arguments. For a hint built with `hint!(..).with(..)`, call the function `assert_that`."
        )
    };
}

/// Every element passes the check: [`assert_all`](fn@crate::assert_all)
/// with the hint and what is expected as string literals, both checked
/// while the test compiles.
#[macro_export]
macro_rules! assert_all {
    ($hint:literal, $expected:literal, $($rest:tt)+) => {
        $crate::assert_all(&$crate::hint!($hint), &$crate::hint!($expected), $($rest)+)
    };
    ($($rest:tt)*) => {
        compile_error!(
            "`assert_all!` takes two string literals, the hint and what is expected, then its other arguments. For a hint built with `hint!(..).with(..)`, call the function `assert_all`."
        )
    };
}
