# Which edits make a test count

These are the tests that `xtask changed-tests` lists for the stress
loop (`testing.md`, "Stress runs").

- A Rust test counts when the branch edits its function, its attributes
  or the comments right above it. A helper that a Rust test calls does
  not count. An ignored Rust test is not run.
- A tasty test counts when the branch edits its entry, or a top-level
  binding named on the line of its label. The entry applies a function to
  the label, such as `testCase`. That function's name starts with `test`
  or `golden`, or ends in `Golden`, `Test` or `Property`, or the test
  does not count. Neither does a tasty test whose label is built at run
  time.
