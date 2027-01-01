//! Everything that differs between host operating systems, behind one set of names.
//!
//! Each OS module exports the same items, so the rest of the host (`server.rs`, `ui.rs`,
//! `main.rs`, `remote.rs`) is shared code:
//! - `capture`: `Display`, `pick_display(index)`, `list_displays()`, `Capture::start(..)` which
//!   calls back with an owned `Frame` for every changed picture.
//! - `encoder`: `Encoder` (`new`, `encode(&Frame, capture_us, keyframe)`, `set_bitrate`) sending
//!   `EncodedFrame` (Annex-B, SPS/PPS on keyframes) into a channel.
//! - `input`: `Injector` (mouse, wheel, keys as macOS kVK codes, Unicode text).
//! - `clipboard`: `change_count`, `get_text`, `set_text` (plain text).
//! - `login`: start at login (`enabled`, `enable`, `disable`).
//! - `sys`: data dir, private files, computer name, permissions, keep-awake, restart,
//!   `save_offer` (hand a device that lets us view it to the viewer app).
//! - `osk`: `toggle_async()` shows/hides the OS on-screen keyboard.
//! - `ipc`: single instance + `show`/`pair`/`rstr` commands from a second process.
//! - `ui`: window/tray glue (bring to front, reopen, permission settings).

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;

/// Runs inside the Android app: no `login`, `ipc` or `ui`; Kotlin does capture, encoding, input.
#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "android")]
pub use android::*;

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "android")))]
compile_error!("yansi-host supports macOS, Windows and Android only");

/// Platform-neutral pieces used by the Windows host: software H.264 (openh264), BGRA -> I420
/// and the kVK -> Windows key table. Also built for unit tests on any OS.
#[cfg(any(target_os = "windows", test))]
pub mod soft;

#[cfg(not(target_os = "android"))]
mod inbox;
