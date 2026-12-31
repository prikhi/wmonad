# Logging

Read this before you add log lines or debug a running build. Names below
are the design. Where the code differs, `wmonad log --help` and the code
are the truth.

## How it fits together

- **One record hub.** The compositor owns one record hub. It merges every
  log record from both processes into one stream.
- **Rust records.** Rust code logs with `tracing`. A hub layer turns each
  event into a log record.
- **Haskell records.** The WM sends its records over the existing socket,
  in the `log` protocol family (`LogBatch`). The hub merges them into the
  same stream.
- **The WM filters before it encodes.** The compositor sends the level
  table to the WM as `LogFilterSet`. It sends the table right after the
  hello and on every change. The flood guard sends it too, when it lowers
  or restores the filter (`docs/architecture.md`, section 9).
- **The filter replays.** The WM treats the level table as input. So the
  flight recorder keeps it, and a replay sees the same filter. The flight
  recorder is the compositor's recording of every byte between it and
  its WMs, both ways, kept for replay.
- **Pure code logs by returning records**, like any other effect. So a
  replay makes the WM's log lines again. A diff against the recorded lines
  finds nondeterminism.
- **Logs never raise banners.** A failure that the user must see goes
  through the typed diagnostic path: a banner with a stable code. Each
  diagnostic also writes one log record with a `code` field.
- **Config log lines** (`user.*`) stay in wmonad's own store by default,
  and `wmonad log` reads them. A config option or `WMONAD_USER_LOG` sends
  them to journald as well, or only to journald.

Where records go:

- a ring buffer, always
- colored stderr and a per-session JSONL file, in nested runs
- journald, with the native protocol and `WMONAD_*` fields, in a real
  session
- event-id links, in `wmonad msg explain`

## Targets

- A target is dotted and lower case: `[a-z][a-z0-9_]*(\.[a-z0-9_]+)*`. It
  has 64 bytes or fewer.
- The roots are:
  - `comp.*`: the compositor
  - `smithay.*`: Smithay and the crates beneath it
  - `wm.*`: the Haskell library and runtime
  - `user.*`: config code, with `user` as the default
  - `wm.stderr`: whatever the WM process writes to stdout or stderr, one
    record per line at `info`. A flood of it can push older records out
    of the ring and the session files (ADR 0038). Debug a config through
    `WMonad.Log`, never through stdout or stderr.
- Matching is on whole segments: `comp.in` does not match `comp.input`.

## Printing

Some programs show things to a person, such as the `wmonad` command and
the `xtask` reports. Such a program prints from its console module:
`console.rs` in Rust, a module named `Console` in Haskell. Adding a
console module to a program needs no ask, though a new crate or package
still does (`AGENTS.md`).

The log hub's stderr sink is the only other code that writes to stdout or
stderr. Everything else logs, and the lints and `xtask check
console-places` refuse printing anywhere else.

## Rust

- Log with `tracing` macros. The hub maps the module path to the
  target: `wmonad_comp::input::keyboard` becomes
  `comp.input.keyboard`. Another wmonad crate `wmonad_x` maps under
  `comp.x`, Smithay under `smithay`, and any other crate `c` under
  `smithay.c`. A target over 64 bytes drops its last segments until it
  fits.
- Put values in fields, not in the message text:
  `debug!(output = %name, "added")`. Never name a field `message`:
  `tracing` takes it as the record's message.
- Work for one manage cycle runs inside the `manage` span
  (`event = seq`). Work for one window runs inside the `window` span
  (`win = id`). Give both ids as numbers: `win = %id` fills no id.
- The hub fills `event` and `windows` from those spans, so do not repeat
  those ids by hand. A `win` or `event` field on a log line fills no id. Replay and `explain` use the same ids.
- Nothing above `trace` on a per-frame path. `trace!` may be compiled out
  of release builds. `debug!` must not be.

The levels:

- `error`: something failed, and the user loses a feature.
- `warn`: something failed, but wmonad recovered.
- `info`: lifecycle events, a few lines per minute at most.
- `debug`: one line per decision.
- `trace`: one line per event or per frame.

## Haskell

- Config code logs with the pure actions in `Act`, the monad that config
  actions run in. The actions are `logError`, `logWarn`, `logInfo`,
  `logDebug`, `logTrace` and `logWith level target fields msg`. They come
  from `WMonad.Log`. `HasCallStack` adds the source location.
- Pure library code outside `Act`, such as layouts and rules, logs through
  `LogW`, a pure writer of log records. WM code names the window a record
  is about with a `WindowValue` field, which the runtime sends as a number and lists in `windows`.
- Runtime code makes records through the pure writer `LogW`, and
  `WMonad.Runtime.LogQueue` queues them for sending.
- Never write to the WM's `stdout` or `stderr` handles. The compositor
  owns them. A blocked or closed pipe must never stall or kill the WM.
  The one exception is a socket that cannot carry a log record: before
  the hello succeeds, or after the socket fails. Only then may the runtime
  write one line to `stderr` that says why the WM exits, through
  `WMonad.Runtime.Console`.

## Privacy

- Never log clipboard or data-control contents, typed text or prompt
  input.
- Log window titles at `debug` or lower.

## Both languages

- A message that is filtered out costs one comparison. Do not force or
  format it before the level check. In Haskell, put no `seq` or bang on a
  log argument. In Rust, call no `format!` outside the macro.
- Logging never changes behavior. Never branch on whether a level is on.
- The WM gets its filter only from `LogFilterSet`. It never reads
  `WMONAD_LOG` or another environment variable.
- The compositor applies the levels in this order, lowest first: the
  built-in default, the config's default option, `WMONAD_LOG`, and live
  `wmonad msg log-level`.
- Give no log source a share of the ring or of a sink's queue, and no
  size cap of its own: the caps of `docs/architecture.md` section 4.7
  bound every source (ADR 0038). Bound a new source that obeys a filter
  where it listens, as the flood guard does for the WM's records. Read one
  that obeys none, as the WM's stdout and stderr, whole.
- No logging call can block or throw into the WM or the event loop. Never
  add an unbounded or blocking sink. Ask first before you change a cap.
- The WM's queue holds at most 4096 records. It drops the
  oldest records and counts the drops.
- A batch is at most 16 KiB, and a manage cycle sends at most 64 KiB.
  Each follower has its own bounded queue.
- A log record never stops the event it belongs to. If a message throws
  when it is forced, a guard replaces it with `<log message threw>` and a
  warning diagnostic. The guard keeps the other effects. Do not remove
  that guard.
- Log messages on the wire belong to the `log` family. A change to the
  protocol's major version is ask-first (`AGENTS.md`).

## Commands (proposed)

```sh
wmonad log --follow --json                 # merged stream of the live session,
                                           # or the last session's file after a crash
wmonad log --last 300 --json               # recent history
wmonad log --event 1234                    # one manage cycle, both processes
wmonad log --follow --filter wm.layout=trace
                                           # raises tracing only while you watch
wmonad msg log-level                       # print the effective directives
wmonad msg log-level comp.input=debug wm=trace
wmonad msg log-level --reset
```

- Directives use dotted targets. Regex directives are refused.
- A follower's `--filter` adds interest. It raises output for that
  follower only while it is connected. It never changes what the file or
  journald keep.
- `wmonad msg log-level` changes the levels live in the compositor. The
  change survives mod+q but not a logout. Never restart the session to
  change a level.
- No file saves the levels. To start at a different level, set
  `WMONAD_LOG` in the service environment, or the config's default-level
  option.
- Every nested run writes `$XDG_STATE_HOME/wmonad/logs/latest.jsonl`. You
  can grep it without a session socket.
- Under the systemd session, `journalctl --user WMONAD_EVENT_ID=1234`
  finds one cycle across both processes.

The default levels:

- session: `warn,comp=info,wm=info,user=info,smithay=warn`
- nested dev runs: `info,comp=debug,wm=debug,user=debug,smithay=info`

Lines on stderr and in `wmonad log` look like this:
`12:01:02.345 DEBUG comp.input ev=1234 win=42 key press`. Replay,
`explain` and the CLI accept the same `ev=` and `win=` tokens.

Stderr shows the local time of day, and the JSONL file's `wall` field is
UTC in RFC 3339. Convert the zone before you match a stderr line with the
file. Both are fixed. A person reads stderr against a local clock, and
UTC sorts the same across time zones and clock changes.

## When you debug

1. Raise the level for the area: `wmonad msg log-level wm.layout=trace`.
2. Reproduce the bug, then read `wmonad log --last 300 --json`.
3. Find the event id (`ev=`) of the bad decision, and read
   `wmonad log --event N`.
4. Turn it into a test. See "Turning a bug into a test" in `testing.md`.
5. Put the levels back: `wmonad msg log-level --reset`.
