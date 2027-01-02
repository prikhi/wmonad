//! A strategy and a round trip for every message and enum of the schema
//! in `protocol`, for the crate's tests.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

/// How many lists or maps of messages deep a value goes before they are
/// empty.
pub(crate) const DEPTH: u32 = 3;

/// The `diagnostics` family's strategies and round trips.
pub(crate) mod diagnostics {
    use proptest::prelude::*;

    /// Any `Code`.
    pub(crate) fn any_code(_depth: u32) -> BoxedStrategy<crate::generated::diagnostics::Code> {
        prop::sample::select(vec![
            crate::generated::diagnostics::Code::StepThrew,
            crate::generated::diagnostics::Code::WmExited,
            crate::generated::diagnostics::Code::HelloRefused,
            crate::generated::diagnostics::Code::WmDidNotStart,
            crate::generated::diagnostics::Code::WmEnded,
            crate::generated::diagnostics::Code::StepOverBudget,
            crate::generated::diagnostics::Code::FaultBudgetSpent,
            crate::generated::diagnostics::Code::LogRecordThrew,
            crate::generated::diagnostics::Code::BuildStepFailed,
            crate::generated::diagnostics::Code::BuildLeftNoWm,
            crate::generated::diagnostics::Code::BuildToolMissing,
            crate::generated::diagnostics::Code::BuildCannotWrite,
            crate::generated::diagnostics::Code::BuildNoResult,
            crate::generated::diagnostics::Code::BuildDidNotStart,
            crate::generated::diagnostics::Code::LogRecordOverBudget,
            crate::generated::diagnostics::Code::KeyNotAKey,
            crate::generated::diagnostics::Code::KeyUnknownName,
            crate::generated::diagnostics::Code::KeyBoundTwice,
            crate::generated::diagnostics::Code::KeyReserved,
            crate::generated::diagnostics::Code::ConfigValueThrew,
            crate::generated::diagnostics::Code::BuildCheckFailed,
            crate::generated::diagnostics::Code::ConfigValueRanPast,
            crate::generated::diagnostics::Code::BuildCheckTimedOut,
        ])
        .boxed()
    }

    /// Any `Severity`.
    pub(crate) fn any_severity(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::diagnostics::Severity> {
        prop::sample::select(vec![
            crate::generated::diagnostics::Severity::Error,
            crate::generated::diagnostics::Severity::Warning,
        ])
        .boxed()
    }

    /// Any `Diagnostic`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_diagnostic(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::diagnostics::Diagnostic> {
        (
            any_code(depth),
            any_severity(depth),
            "(?s).{0,32}",
            "(?s).{0,32}",
            prop::option::of(super::log::any_log_location(depth)),
            prop::option::of("(?s).{0,32}"),
            prop::option::of("(?s).{0,32}"),
        )
            .prop_map(|(code, severity, what, next, location, subject, output)| {
                crate::generated::diagnostics::Diagnostic {
                    code,
                    severity,
                    what,
                    next,
                    location,
                    subject,
                    output,
                }
            })
            .boxed()
    }

    /// Any `SpawnFailed`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_spawn_failed(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::diagnostics::SpawnFailed> {
        ("(?s).{0,32}", "(?s).{0,32}")
            .prop_map(
                |(program, error)| crate::generated::diagnostics::SpawnFailed { program, error },
            )
            .boxed()
    }

    proptest! {
        #[test]
        fn code_round_trips(value in any_code(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::diagnostics::Code>(&bytes).unwrap(), value);
        }

        #[test]
        fn severity_round_trips(value in any_severity(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::diagnostics::Severity>(&bytes).unwrap(), value);
        }

        #[test]
        fn diagnostic_round_trips(value in any_diagnostic(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::diagnostics::Diagnostic>(&bytes).unwrap(), value);
        }

        #[test]
        fn spawn_failed_round_trips(value in any_spawn_failed(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::diagnostics::SpawnFailed>(&bytes).unwrap(), value);
        }

    }
}

/// The `input` family's strategies and round trips.
pub(crate) mod input {
    use proptest::prelude::*;

    /// Any `Point`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_point(_depth: u32) -> BoxedStrategy<crate::generated::input::Point> {
        (any::<i32>(), any::<i32>())
            .prop_map(|(x, y)| crate::generated::input::Point { x, y })
            .boxed()
    }

    /// Any `Entered`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_entered(_depth: u32) -> BoxedStrategy<crate::generated::input::Entered> {
        (any::<u64>(),)
            .prop_map(|(window,)| crate::generated::input::Entered { window })
            .boxed()
    }

    /// Any `Clicked`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_clicked(_depth: u32) -> BoxedStrategy<crate::generated::input::Clicked> {
        (any::<u64>(),)
            .prop_map(|(window,)| crate::generated::input::Clicked { window })
            .boxed()
    }

    /// Any `OutputEntered`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_output_entered(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::input::OutputEntered> {
        ("(?s).{0,32}",)
            .prop_map(|(output,)| crate::generated::input::OutputEntered { output })
            .boxed()
    }

    /// Any `OutputClicked`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_output_clicked(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::input::OutputClicked> {
        ("(?s).{0,32}",)
            .prop_map(|(output,)| crate::generated::input::OutputClicked { output })
            .boxed()
    }

    /// Any `Focus`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_focus(_depth: u32) -> BoxedStrategy<crate::generated::input::Focus> {
        (prop::option::of(any::<u64>()), any::<bool>())
            .prop_map(
                |(window, click_just_focuses)| crate::generated::input::Focus {
                    window,
                    click_just_focuses,
                },
            )
            .boxed()
    }

    /// Any `WarpPointer`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_warp_pointer(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::input::WarpPointer> {
        (any_point(depth),)
            .prop_map(|(to,)| crate::generated::input::WarpPointer { to })
            .boxed()
    }

    proptest! {
        #[test]
        fn point_round_trips(value in any_point(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::input::Point>(&bytes).unwrap(), value);
        }

        #[test]
        fn entered_round_trips(value in any_entered(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::input::Entered>(&bytes).unwrap(), value);
        }

        #[test]
        fn clicked_round_trips(value in any_clicked(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::input::Clicked>(&bytes).unwrap(), value);
        }

        #[test]
        fn output_entered_round_trips(value in any_output_entered(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::input::OutputEntered>(&bytes).unwrap(), value);
        }

        #[test]
        fn output_clicked_round_trips(value in any_output_clicked(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::input::OutputClicked>(&bytes).unwrap(), value);
        }

        #[test]
        fn focus_round_trips(value in any_focus(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::input::Focus>(&bytes).unwrap(), value);
        }

        #[test]
        fn warp_pointer_round_trips(value in any_warp_pointer(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::input::WarpPointer>(&bytes).unwrap(), value);
        }

    }
}

/// The `log` family's strategies and round trips.
pub(crate) mod log {
    use proptest::prelude::*;

    /// Any `Level`.
    pub(crate) fn any_level(_depth: u32) -> BoxedStrategy<crate::generated::log::Level> {
        prop::sample::select(vec![
            crate::generated::log::Level::Error,
            crate::generated::log::Level::Warn,
            crate::generated::log::Level::Info,
            crate::generated::log::Level::Debug,
            crate::generated::log::Level::Trace,
        ])
        .boxed()
    }

    /// Any `Threshold`.
    pub(crate) fn any_threshold(_depth: u32) -> BoxedStrategy<crate::generated::log::Threshold> {
        prop::sample::select(vec![
            crate::generated::log::Threshold::Off,
            crate::generated::log::Threshold::Error,
            crate::generated::log::Threshold::Warn,
            crate::generated::log::Threshold::Info,
            crate::generated::log::Threshold::Debug,
            crate::generated::log::Threshold::Trace,
        ])
        .boxed()
    }

    /// Any `LogFilterSet`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_log_filter_set(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::log::LogFilterSet> {
        (
            any::<u64>(),
            any_threshold(depth),
            (if depth == 0 {
                Just(Vec::new()).boxed()
            } else {
                prop::collection::vec(any_log_directive(depth - 1), 0..4).boxed()
            }),
        )
            .prop_map(|(filter_generation, default, directives)| {
                crate::generated::log::LogFilterSet {
                    filter_generation,
                    default,
                    directives,
                }
            })
            .boxed()
    }

    /// Any `LogDirective`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_log_directive(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::log::LogDirective> {
        ("(?s).{0,32}", any_threshold(depth))
            .prop_map(|(target, threshold)| crate::generated::log::LogDirective {
                target,
                threshold,
            })
            .boxed()
    }

    /// Any `LogBatch`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_log_batch(depth: u32) -> BoxedStrategy<crate::generated::log::LogBatch> {
        (
            (if depth == 0 {
                Just(Vec::new()).boxed()
            } else {
                prop::collection::vec(any_log_record(depth - 1), 0..4).boxed()
            }),
            any::<u64>(),
            any::<u64>(),
        )
            .prop_map(
                |(records, dropped, filter_generation)| crate::generated::log::LogBatch {
                    records,
                    dropped,
                    filter_generation,
                },
            )
            .boxed()
    }

    /// Any `LogRecord`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_log_record(depth: u32) -> BoxedStrategy<crate::generated::log::LogRecord> {
        (
            any_level(depth),
            "(?s).{0,32}",
            "(?s).{0,32}",
            (if depth == 0 {
                Just(Vec::new()).boxed()
            } else {
                prop::collection::vec(any_log_field(depth - 1), 0..4).boxed()
            }),
            prop::option::of(any::<u64>()),
            prop::collection::vec(any::<u64>(), 0..32),
            prop::option::of(any_log_location(depth)),
        )
            .prop_map(
                |(level, target, message, fields, event, windows, location)| {
                    crate::generated::log::LogRecord {
                        level,
                        target,
                        message,
                        fields,
                        event,
                        windows,
                        location,
                    }
                },
            )
            .boxed()
    }

    /// Any `LogField`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_log_field(depth: u32) -> BoxedStrategy<crate::generated::log::LogField> {
        ("(?s).{0,32}", any_log_value(depth))
            .prop_map(|(name, value)| crate::generated::log::LogField { name, value })
            .boxed()
    }

    /// Any `LogValue`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_log_value(_depth: u32) -> BoxedStrategy<crate::generated::log::LogValue> {
        prop_oneof![
            Strategy::prop_map("(?s).{0,32}", crate::generated::log::LogValue::Text),
            Strategy::prop_map(any::<i64>(), crate::generated::log::LogValue::Int),
            Strategy::prop_map(any::<u64>(), crate::generated::log::LogValue::Uint),
            Strategy::prop_map(any::<bool>(), crate::generated::log::LogValue::Flag),
        ]
        .boxed()
    }

    /// Any `LogLocation`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_log_location(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::log::LogLocation> {
        ("(?s).{0,32}", any::<u32>())
            .prop_map(|(file, line)| crate::generated::log::LogLocation { file, line })
            .boxed()
    }

    proptest! {
        #[test]
        fn level_round_trips(value in any_level(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::Level>(&bytes).unwrap(), value);
        }

        #[test]
        fn threshold_round_trips(value in any_threshold(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::Threshold>(&bytes).unwrap(), value);
        }

        #[test]
        fn log_filter_set_round_trips(value in any_log_filter_set(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::LogFilterSet>(&bytes).unwrap(), value);
        }

        #[test]
        fn log_directive_round_trips(value in any_log_directive(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::LogDirective>(&bytes).unwrap(), value);
        }

        #[test]
        fn log_batch_round_trips(value in any_log_batch(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::LogBatch>(&bytes).unwrap(), value);
        }

        #[test]
        fn log_record_round_trips(value in any_log_record(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::LogRecord>(&bytes).unwrap(), value);
        }

        #[test]
        fn log_field_round_trips(value in any_log_field(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::LogField>(&bytes).unwrap(), value);
        }

        #[test]
        fn log_value_round_trips(value in any_log_value(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::LogValue>(&bytes).unwrap(), value);
        }

        #[test]
        fn log_location_round_trips(value in any_log_location(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::log::LogLocation>(&bytes).unwrap(), value);
        }

    }
}

/// The `outputs` family's strategies and round trips.
pub(crate) mod outputs {
    use proptest::prelude::*;

    /// Any `Rect`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_rect(_depth: u32) -> BoxedStrategy<crate::generated::outputs::Rect> {
        (any::<i32>(), any::<i32>(), any::<u32>(), any::<u32>())
            .prop_map(|(x, y, width, height)| crate::generated::outputs::Rect {
                x,
                y,
                width,
                height,
            })
            .boxed()
    }

    /// Any `Connected`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_connected(depth: u32) -> BoxedStrategy<crate::generated::outputs::Connected> {
        ("(?s).{0,32}", any_rect(depth))
            .prop_map(|(output, rect)| crate::generated::outputs::Connected { output, rect })
            .boxed()
    }

    proptest! {
        #[test]
        fn rect_round_trips(value in any_rect(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::outputs::Rect>(&bytes).unwrap(), value);
        }

        #[test]
        fn connected_round_trips(value in any_connected(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::outputs::Connected>(&bytes).unwrap(), value);
        }

    }
}

/// The `session` family's strategies and round trips.
pub(crate) mod session {
    use proptest::prelude::*;

    /// Any `Hello`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_hello(depth: u32) -> BoxedStrategy<crate::generated::session::Hello> {
        (
            (if depth == 0 {
                Just(Vec::new()).boxed()
            } else {
                prop::collection::vec(any_hello_version(depth - 1), 0..4).boxed()
            }),
            prop::option::of("(?s).{0,32}"),
        )
            .prop_map(|(versions, build)| crate::generated::session::Hello { versions, build })
            .boxed()
    }

    /// Any `HelloAck`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_hello_ack(_depth: u32) -> BoxedStrategy<crate::generated::session::HelloAck> {
        (any::<u32>(), any::<u32>())
            .prop_map(|(major, minor)| crate::generated::session::HelloAck { major, minor })
            .boxed()
    }

    /// Any `HelloRefused`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_hello_refused(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::session::HelloRefused> {
        ("(?s).{0,32}",)
            .prop_map(|(reason,)| crate::generated::session::HelloRefused { reason })
            .boxed()
    }

    /// Any `SessionStart`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_session_start(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::session::SessionStart> {
        (
            any::<u64>(),
            any::<u32>(),
            any_session_start_facts(depth),
            any_clock(depth),
        )
            .prop_map(
                |(rng_seed, spawn, facts, clock)| crate::generated::session::SessionStart {
                    rng_seed,
                    spawn,
                    facts,
                    clock,
                },
            )
            .boxed()
    }

    /// Any `Clock`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_clock(_depth: u32) -> BoxedStrategy<crate::generated::session::Clock> {
        (any::<u64>(), any::<i64>())
            .prop_map(|(monotonic, unix)| crate::generated::session::Clock { monotonic, unix })
            .boxed()
    }

    /// Any `ClockChanged`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_clock_changed(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::session::ClockChanged> {
        (any_clock(depth),)
            .prop_map(|(clock,)| crate::generated::session::ClockChanged { clock })
            .boxed()
    }

    /// Any `ManageStart`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_manage_start(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::session::ManageStart> {
        (
            any::<u64>(),
            any::<u64>(),
            (if depth == 0 {
                Just(Vec::new()).boxed()
            } else {
                prop::collection::vec(any_event(depth - 1), 0..4).boxed()
            }),
            prop::option::of(prop::collection::vec(any::<u8>(), 0..32)),
            prop::option::of(super::input::any_point(depth)),
        )
            .prop_map(|(seq, now, events, saved_state, pointer)| {
                crate::generated::session::ManageStart {
                    seq,
                    now,
                    events,
                    saved_state,
                    pointer,
                }
            })
            .boxed()
    }

    /// Any `Event`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_event(depth: u32) -> BoxedStrategy<crate::generated::session::Event> {
        prop_oneof![
            Strategy::prop_map(
                super::outputs::any_connected(depth),
                crate::generated::session::Event::OutputConnected
            ),
            Strategy::prop_map(
                super::windows::any_opened(depth),
                crate::generated::session::Event::WindowOpened
            ),
            Strategy::prop_map(
                super::windows::any_closed(depth),
                crate::generated::session::Event::WindowClosed
            ),
            Strategy::prop_map(
                any_clock_changed(depth),
                crate::generated::session::Event::ClockChanged
            ),
            Strategy::prop_map(
                super::windows::any_changed(depth),
                crate::generated::session::Event::WindowChanged
            ),
            Strategy::prop_map(
                super::input::any_entered(depth),
                crate::generated::session::Event::PointerEntered
            ),
            Strategy::prop_map(
                super::input::any_clicked(depth),
                crate::generated::session::Event::PointerClicked
            ),
            Strategy::prop_map(
                super::input::any_output_entered(depth),
                crate::generated::session::Event::PointerEnteredOutput
            ),
            Strategy::prop_map(
                super::input::any_output_clicked(depth),
                crate::generated::session::Event::PointerClickedOutput
            ),
            Strategy::prop_map(
                super::diagnostics::any_spawn_failed(depth),
                crate::generated::session::Event::SpawnFailed
            ),
        ]
        .boxed()
    }

    /// Any `ManageFinish`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_manage_finish(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::session::ManageFinish> {
        (
            any::<u64>(),
            (if depth == 0 {
                Just(Vec::new()).boxed()
            } else {
                prop::collection::vec(any_command(depth - 1), 0..4).boxed()
            }),
            prop::option::of(prop::collection::vec(any::<u8>(), 0..32)),
        )
            .prop_map(
                |(seq, commands, saved_state)| crate::generated::session::ManageFinish {
                    seq,
                    commands,
                    saved_state,
                },
            )
            .boxed()
    }

    /// Any `Command`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_command(depth: u32) -> BoxedStrategy<crate::generated::session::Command> {
        prop_oneof![
            Strategy::prop_map(
                super::windows::any_set_geometry(depth),
                crate::generated::session::Command::SetGeometry
            ),
            Strategy::prop_map(
                super::windows::any_set_border(depth),
                crate::generated::session::Command::SetBorder
            ),
            Strategy::prop_map(
                super::windows::any_raise(depth),
                crate::generated::session::Command::Raise
            ),
            Strategy::prop_map(
                super::input::any_focus(depth),
                crate::generated::session::Command::Focus
            ),
            Strategy::prop_map(
                super::input::any_warp_pointer(depth),
                crate::generated::session::Command::WarpPointer
            ),
            Strategy::prop_map(super::diagnostics::any_diagnostic(depth), |value| {
                crate::generated::session::Command::Diagnostic(Box::new(value))
            }),
        ]
        .boxed()
    }

    /// Any `Hello.Version`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_hello_version(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::session::HelloVersion> {
        (any::<u32>(), any::<u32>())
            .prop_map(
                |(major, max_minor)| crate::generated::session::HelloVersion { major, max_minor },
            )
            .boxed()
    }

    /// Any `SessionStart.Facts`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_session_start_facts(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::session::SessionStartFacts> {
        (any::<bool>(), any::<bool>())
            .prop_map(
                |(nested, xwayland)| crate::generated::session::SessionStartFacts {
                    nested,
                    xwayland,
                },
            )
            .boxed()
    }

    proptest! {
        #[test]
        fn hello_round_trips(value in any_hello(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::Hello>(&bytes).unwrap(), value);
        }

        #[test]
        fn hello_ack_round_trips(value in any_hello_ack(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::HelloAck>(&bytes).unwrap(), value);
        }

        #[test]
        fn hello_refused_round_trips(value in any_hello_refused(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::HelloRefused>(&bytes).unwrap(), value);
        }

        #[test]
        fn session_start_round_trips(value in any_session_start(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::SessionStart>(&bytes).unwrap(), value);
        }

        #[test]
        fn clock_round_trips(value in any_clock(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::Clock>(&bytes).unwrap(), value);
        }

        #[test]
        fn clock_changed_round_trips(value in any_clock_changed(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::ClockChanged>(&bytes).unwrap(), value);
        }

        #[test]
        fn manage_start_round_trips(value in any_manage_start(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::ManageStart>(&bytes).unwrap(), value);
        }

        #[test]
        fn event_round_trips(value in any_event(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::Event>(&bytes).unwrap(), value);
        }

        #[test]
        fn manage_finish_round_trips(value in any_manage_finish(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::ManageFinish>(&bytes).unwrap(), value);
        }

        #[test]
        fn command_round_trips(value in any_command(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::Command>(&bytes).unwrap(), value);
        }

        #[test]
        fn hello_version_round_trips(value in any_hello_version(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::HelloVersion>(&bytes).unwrap(), value);
        }

        #[test]
        fn session_start_facts_round_trips(value in any_session_start_facts(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::session::SessionStartFacts>(&bytes).unwrap(), value);
        }

    }
}

/// The `windows` family's strategies and round trips.
pub(crate) mod windows {
    use proptest::prelude::*;

    /// Any `Props`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_props(depth: u32) -> BoxedStrategy<crate::generated::windows::Props> {
        (
            "(?s).{0,32}",
            "(?s).{0,32}",
            prop::option::of(any_props_x11(depth)),
        )
            .prop_map(|(title, app_id, x11)| crate::generated::windows::Props {
                title,
                app_id,
                x11,
            })
            .boxed()
    }

    /// Any `Opened`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_opened(depth: u32) -> BoxedStrategy<crate::generated::windows::Opened> {
        (any::<u64>(), any_props(depth))
            .prop_map(|(window, props)| crate::generated::windows::Opened { window, props })
            .boxed()
    }

    /// Any `Changed`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_changed(depth: u32) -> BoxedStrategy<crate::generated::windows::Changed> {
        (any::<u64>(), any_props(depth))
            .prop_map(|(window, props)| crate::generated::windows::Changed { window, props })
            .boxed()
    }

    /// Any `Closed`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_closed(_depth: u32) -> BoxedStrategy<crate::generated::windows::Closed> {
        (any::<u64>(),)
            .prop_map(|(window,)| crate::generated::windows::Closed { window })
            .boxed()
    }

    /// Any `SetGeometry`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_set_geometry(
        depth: u32,
    ) -> BoxedStrategy<crate::generated::windows::SetGeometry> {
        (any::<u64>(), super::outputs::any_rect(depth))
            .prop_map(|(window, rect)| crate::generated::windows::SetGeometry { window, rect })
            .boxed()
    }

    /// Any `SetBorder`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_set_border(
        _depth: u32,
    ) -> BoxedStrategy<crate::generated::windows::SetBorder> {
        (any::<u64>(), any::<bool>())
            .prop_map(|(window, shown)| crate::generated::windows::SetBorder { window, shown })
            .boxed()
    }

    /// Any `Raise`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_raise(_depth: u32) -> BoxedStrategy<crate::generated::windows::Raise> {
        (any::<u64>(),)
            .prop_map(|(window,)| crate::generated::windows::Raise { window })
            .boxed()
    }

    /// Any `Props.X11`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_props_x11(_depth: u32) -> BoxedStrategy<crate::generated::windows::PropsX11> {
        ("(?s).{0,32}", "(?s).{0,32}", "(?s).{0,32}")
            .prop_map(
                |(class, instance, role)| crate::generated::windows::PropsX11 {
                    class,
                    instance,
                    role,
                },
            )
            .boxed()
    }

    proptest! {
        #[test]
        fn props_round_trips(value in any_props(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::Props>(&bytes).unwrap(), value);
        }

        #[test]
        fn opened_round_trips(value in any_opened(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::Opened>(&bytes).unwrap(), value);
        }

        #[test]
        fn changed_round_trips(value in any_changed(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::Changed>(&bytes).unwrap(), value);
        }

        #[test]
        fn closed_round_trips(value in any_closed(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::Closed>(&bytes).unwrap(), value);
        }

        #[test]
        fn set_geometry_round_trips(value in any_set_geometry(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::SetGeometry>(&bytes).unwrap(), value);
        }

        #[test]
        fn set_border_round_trips(value in any_set_border(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::SetBorder>(&bytes).unwrap(), value);
        }

        #[test]
        fn raise_round_trips(value in any_raise(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::Raise>(&bytes).unwrap(), value);
        }

        #[test]
        fn props_x11_round_trips(value in any_props_x11(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::generated::windows::PropsX11>(&bytes).unwrap(), value);
        }

    }
}
