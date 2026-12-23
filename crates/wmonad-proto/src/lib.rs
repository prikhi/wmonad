//! Codecs for the protocol between the compositor and the WM, generated from
//! the schema in `protocol/`.

#![forbid(unsafe_code)]

pub mod frame;
pub mod generated;
pub mod wire;

#[cfg(test)]
mod bytes;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;

pub use wire::{DecodeError, EncodeError, Framed, Message};
