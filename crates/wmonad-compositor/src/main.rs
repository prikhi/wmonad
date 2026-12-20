//! The `wmonad-compositor` binary. It wires the other crates together and
//! holds no logic of its own. It is the only crate that links the two crates
//! that may hold `unsafe` code.

#![forbid(unsafe_code)]

use wmonad_backend as _;
use wmonad_comp as _;
use wmonad_spawn as _;

fn main() {}
