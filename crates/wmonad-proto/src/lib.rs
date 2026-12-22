//! Codecs for the protocol between the compositor and the WM, generated from
//! the schema in `protocol/`.

#![forbid(unsafe_code)]

pub mod generated;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the protocol's families arrive with its schema; until then only the fixture uses these helpers"
    )
)]
pub mod wire;

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;

pub use wire::{DecodeError, EncodeError, Message, Unrecognized};
