//! Platform-neutral building blocks of the Windows host. Compiled on Windows, and on every OS
//! for `cargo test -p host` so they can be checked without a Windows machine.

pub mod h264;
pub mod keys;
pub mod yuv;
