# Log commands (proposed)

Reference for `logging.md`: the commands that read and steer the logs
of a running build, the default levels and the line format. Names are
the design. Where the code differs, `wmonad log --help` and the code are
the truth.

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
