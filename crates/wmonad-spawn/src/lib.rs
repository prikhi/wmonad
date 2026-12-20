//! Spawning child processes with extra file descriptors.
//!
//! One of the two crates that may hold `unsafe` code. Every `unsafe` block
//! carries a `// SAFETY:` comment that says why it is sound.
