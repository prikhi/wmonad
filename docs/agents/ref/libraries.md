# Default libraries

The live list of wmonad's default libraries. Its ADR:
`docs/adr/0029-default-libraries-with-json-for-tools.md`.

**Core, hot-path and architecture-shaping libraries** are chosen only by
an ADR that argues the choice with evidence: measurements, sources and
the simplest alternative at its strongest. The owner's preference is not
evidence for them. These are the libraries that
shape every module or sit on the manage cycle's path:

- the compositor base: Smithay (ADR 0003, ADR 0017)
- the protocol codecs (ADR 0007)
- effects in the WM (ADR 0021)
- shared state and concurrency in the WM: `stm`
- logging: `tracing` and `WMonad.Log`

**Every other library** takes the default below. A pull request that picks
another says why in its body. A Rust default is the closest match to the
Haskell one. Without a close match, it is the library that best keeps
invalid states out of the types and gives each operation its own error
type. A new need adds its row in a rule-file pull request.

| Need                          | Haskell                                    | Rust                                                                        |
| ----------------------------- | ------------------------------------------ | --------------------------------------------------------------------------- |
| Command line                  | cmdargs                                    | clap, with derive                                                           |
| Error helpers                 | an error type per operation, with `errors` | an error enum per operation, derived with thiserror                         |
| JSON for the control socket   | aeson                                      | serde_json                                                                  |
| Child processes in tools      | typed-process, `process` for a supervisor  | std                                                                         |
| Unix sockets and system calls | network, unix                              | std, rustix                                                                 |
| Regular expressions in tools  | no need yet                                | regex                                                                       |
| TOML in tools                 | no need yet                                | toml                                                                        |
| JSON in tools                 | no need yet                                | serde_json, reading into types derived with serde                           |
| Wall time and time zones      | no need yet                                | jiff, with default features off and `std`, `tz-system`, `tzdb-zoneinfo` on |
| Tests                         | tasty, tasty-hunit, tasty-hedgehog         | nextest, proptest, insta                                                    |
| Temporary files in tests      | temporary                                  | tempfile                                                                    |
| Benchmarks                    | tasty-bench                                | tango-bench (ADR 0039)                                                      |
