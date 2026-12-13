//! macOS host: ScreenCaptureKit + VideoToolbox, CGEvent input, NSPasteboard, LaunchAgent.

pub mod capture;
pub mod clipboard;
pub mod input;
pub mod ipc;
pub mod login;
pub mod osk;
pub mod sys;
pub mod ui;
pub mod vt;
pub use vt as encoder;
