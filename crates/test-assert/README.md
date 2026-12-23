# test-assert

Assertions for Rust tests that name what failed.

A test often looks at a value through a function before it goes on. It
takes the value apart on the assumption that it has one shape, or it
checks a property of it. Written by hand, that is an
`assert!(matches!(..))`, a length compared to a number, or an `unwrap`
inside a helper. The failure then shows neither the value nor what the
test wanted.

Each assertion here does one of the two, and a failure shows four things:

- your hint, which says what the value is
- the value the test got
- what the assertion expected
- the line of the test that called the assertion

## Example

```rust
use test_assert::{assert_matches, assert_ok};

#[derive(Debug)]
enum Reply {
    Answered(u32),
    Refused(String),
}

#[test]
fn answers() {
    let reply = assert_ok!("the parsed reply", parse_reply("answer 3"));
    let count =
        assert_matches!("the parsed reply", reply, Reply::Answered(n) => n);
    assert_eq!(count, 3);
}
```

When `parse_reply` returns `Err("no verb")`, the test fails at the line of
`assert_ok!` with this message:

```text
the parsed reply: Got Err("no verb"), Expected an Ok
```

## The assertions

Two assertions are general.

| Assertion | Gives | Fails on |
| --- | --- | --- |
| `assert_matches!` | what the pattern takes from the value | a value the pattern does not match |
| `assert_that!` | nothing | a value your check refuses |

`assert_matches!` shows the pattern as what it expected. `assert_that!`
takes a second text that says what the check expects.

The others are one of the two with the pattern or the check fixed, so
that the failure can say what was expected.

| Assertion | Gives | Fails on |
| --- | --- | --- |
| `assert_ok!` | the value in an `Ok` | an `Err` |
| `assert_err!` | the error in an `Err` | an `Ok` |
| `assert_some!` | the value in a `Some` | `None` |
| `assert_none!` | nothing | a `Some` |
| `assert_one!` | the only element | a collection with none or with several |
| `assert_exactly!` | an array of exactly `N` elements | another count of elements |
| `assert_len!` | nothing | another count of elements |
| `assert_elem!`, `assert_not_elem!` | nothing | a collection without, or with, the element |
| `assert_same_elements!` | nothing | other elements, whatever the order |
| `assert_distinct!` | nothing | an element that is there twice |
| `assert_all!` | nothing | an element your check refuses |
| `assert_contains!`, `assert_not_contains!` | nothing | a text without, or with, the fragment |
| `assert_starts_with!`, `assert_ends_with!` | nothing | a text with another start, or end |
| `assert_exit!` | nothing | a process that ended with another exit code |

A statement that ends in `;` drops what an assertion gives, so one
assertion serves a test that uses the value and a test that only checks
the shape.

## Hints

The hint of a macro is a string literal, and the compiler checks it. A
hint that is empty, only spaces, longer than 80 characters, or has a
space at either end stops the build. A space is the space, the tab, a
line break, the vertical tab, the form feed or the no-break space. The
compiler's error holds a line that says which rule the hint broke:

```text
This hint starts with a space. Take the space away.
```

A literal cannot hold what only the running test knows, such as the input
of one turn of a loop. Each assertion is also a function of the same
name, which takes a `Hint`. Make one with `hint!`, and add the rest with
`with`:

```rust
use test_assert::{assert_ok, hint};

for input in inputs {
    let hint = hint!("the reply parsed from").with(&input);
    let reply = assert_ok(&hint, parse_reply(input));
}
```

```text
the reply parsed from answer: Got Err("no count"), Expected an Ok
```

`assert_matches!` takes a built hint after `hint:`.

## Your own helpers

A failure names the line of the test only when every function between the
test and the assertion carries `#[track_caller]`. Give the attribute to
each helper of your own that calls an assertion:

```rust
#[track_caller]
fn answer_count(text: &str) -> u32 {
    let reply = assert_ok!("the parsed reply", parse_reply(text));
    assert_matches!("the parsed reply", reply, Reply::Answered(count) => count)
}
```

Without it, the failure names the line inside `answer_count`. A closure
cannot carry the attribute, so an assertion inside a closure that a
helper calls names the closure's line. An assertion that is passed as a
function, such as `.map(assert_some)`, loses its caller in the same way.

## Properties

The assertions panic, and proptest takes a panic as a failed case. The
property still shrinks to the smallest input that fails, and its report
holds the assertion's message.

## Bytes

`bytes::hex` and `bytes::unhex` write bytes as hexadecimal and read them
back, for tests that hold a wire format to known bytes. `unhex` refuses a
text that is not hexadecimal, where a test that dropped the bad part
would pass for another reason.

## Status

This crate lives inside the wmonad repository and depends on nothing of
wmonad's. It is not on crates.io yet.

The limit of 80 characters on a hint is there only to match wmonad's
Haskell assertion library, which needs a limit. It goes when this crate
leaves the repository.

## License

GPL-3.0-or-later, as the rest of wmonad.
