//! The bytes of the protocol's messages, which `ProtocolTest` holds the
//! same messages to. The hello's bytes are frozen (ADR 0034): a change to
//! them is a change to what every build must read.

use test_assert::assert_ok;
use test_assert::bytes::hex;

use crate::generated::log::{
    Level, LogBatch, LogDirective, LogField, LogFilterSet, LogLocation, LogRecord, LogValue,
    Threshold,
};
use crate::generated::session::{
    Clock, ClockChanged, Command, Event, Hello, HelloAck, HelloRefused, HelloVersion, ManageFinish,
    ManageStart,
};
use crate::generated::windows::{Closed, Raise};
use crate::wire::{Framed, Message};

/// `message` writes `expected` and reads back from it.
#[track_caller]
fn frozen<M: Message + PartialEq + std::fmt::Debug>(message: &M, expected: &str) {
    let bytes = assert_ok!("the bytes the message writes", message.to_bytes());
    assert_eq!(hex(&bytes), expected);
    assert_eq!(M::from_bytes(&bytes).as_ref(), Ok(message));
}

#[test]
fn a_hello_writes_its_frozen_bytes() {
    let versions = vec![HelloVersion {
        major: 1,
        max_minor: 3,
    }];
    // {1: [{1: 1, 2: 3}], 2: "b"}
    frozen(
        &Hello {
            versions: versions.clone(),
            build: Some("b".to_owned()),
        },
        "a20181a201010203026162",
    );
    // A hello without its build leaves the key out.
    frozen(
        &Hello {
            versions,
            build: None,
        },
        "a10181a201010203",
    );
}

#[test]
fn an_ack_and_a_refusal_write_their_frozen_bytes() {
    // {1: 1, 2: 3}
    frozen(&HelloAck { major: 1, minor: 3 }, "a201010203");
    // {1: "no"}
    frozen(
        &HelloRefused {
            reason: "no".to_owned(),
        },
        "a101626e6f",
    );
}

#[test]
fn the_hello_messages_are_frame_types_one_to_three() {
    assert_eq!(
        [
            <Hello as Framed>::FRAME_TYPE,
            <HelloAck as Framed>::FRAME_TYPE,
            <HelloRefused as Framed>::FRAME_TYPE,
        ],
        [1, 2, 3]
    );
}

#[test]
fn a_cycle_writes_its_events_and_commands_as_oneofs() {
    // {1: 7, 2: 1000, 3: [{3: {1: 5}}]}: the closed window under key 3.
    frozen(
        &ManageStart {
            seq: 7,
            now: 1000,
            events: vec![Event::WindowClosed(Closed { window: 5 })],
            saved_state: None,
            pointer: None,
        },
        "a30107021903e80381a103a10105",
    );
    // {1: 8, 2: 2000, 3: [{4: {1: {1: 2000, 2: 1766000000000}}}]}: a fresh
    // clock record under key 4.
    frozen(
        &ManageStart {
            seq: 8,
            now: 2000,
            events: vec![Event::ClockChanged(ClockChanged {
                clock: Clock {
                    monotonic: 2000,
                    unix: 1_766_000_000_000,
                },
            })],
            saved_state: None,
            pointer: None,
        },
        "a30108021907d00381a104a101a2011907d0021b0000019b2dcd7c00",
    );
    // {1: 7, 2: [{3: {1: 5}}]}: the raise under key 3.
    frozen(
        &ManageFinish {
            seq: 7,
            commands: vec![Command::Raise(Raise { window: 5 })],
            saved_state: None,
        },
        "a201070281a103a10105",
    );
}

#[test]
fn a_log_filter_and_a_batch_write_their_bytes() {
    // {1: 2, 2: info, 3: [{1: "wm.layout", 2: debug}]}
    frozen(
        &LogFilterSet {
            filter_generation: 2,
            default: Threshold::Info,
            directives: vec![LogDirective {
                target: "wm.layout".to_owned(),
                threshold: Threshold::Debug,
            }],
        },
        "a3010202030381a20169776d2e6c61796f75740204",
    );
    // One record with every key, nothing dropped, filter 2.
    frozen(
        &LogBatch {
            records: vec![LogRecord {
                level: Level::Warn,
                target: "wm".to_owned(),
                message: "m".to_owned(),
                fields: vec![LogField {
                    name: "n".to_owned(),
                    value: LogValue::Uint(5),
                }],
                event: Some(7),
                windows: vec![3],
                location: Some(LogLocation {
                    file: "f".to_owned(),
                    line: 9,
                }),
            }],
            dropped: 0,
            filter_generation: 2,
        },
        "a30181a701010262776d03616d0481a201616e02a10305050706810307a2016166020902000302",
    );
}
