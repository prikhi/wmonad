//! DRM/KMS, EGL and libseat setup, and every other call into C libraries.
//!
//! One of the two crates that may hold `unsafe` code. Every `unsafe` block
//! carries a `// SAFETY:` comment that says why it is sound.
