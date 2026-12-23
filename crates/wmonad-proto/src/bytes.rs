//! The bytes of the protocol's messages, which `ProtocolTest` holds the
//! same messages to. The hello's bytes are frozen (ADR 0034): a change to
//! them is a change to what every build must read.

use crate::generated::session::{
    Command, Event, Hello, HelloAck, HelloRefused, HelloVersion, ManageFinish, ManageStart,
};
use crate::generated::windows::{Closed, Raise};
use crate::tests::hex;
use crate::wire::{Framed, Message};

/// `message` writes `expected` and reads back from it.
fn frozen<M: Message + PartialEq + std::fmt::Debug>(message: &M, expected: &str) {
    let bytes = message.to_bytes().unwrap();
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
        },
        "a30107021903e80381a103a10105",
    );
    // {1: 7, 2: [{3: {1: 5}}]}: the raise under key 3.
    frozen(
        &ManageFinish {
            seq: 7,
            commands: vec![Command::Raise(Raise { window: 5 })],
        },
        "a201070281a103a10105",
    );
}
