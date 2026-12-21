//! Repository tasks: the schema code generator and repository checks.

#![forbid(unsafe_code)]

// Only the test build fires the lint: there `main` is an ordinary
// function, while the real `main` cannot be const.
#[cfg_attr(
    test,
    expect(
        clippy::missing_const_for_fn,
        reason = "the test build's main is not the entry point"
    )
)]
fn main() {}
