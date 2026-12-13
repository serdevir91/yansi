//! Windows host (experimental): DXGI Desktop Duplication + openh264, SendInput, arboard
//! clipboard, HKCU Run key, localhost IPC. Untested on real hardware so far.

pub mod capture;
pub mod clipboard;
pub mod input;
pub mod ipc;
pub mod login;
pub mod osk;
pub mod sys;
pub mod ui;
pub use super::soft::h264 as encoder;
