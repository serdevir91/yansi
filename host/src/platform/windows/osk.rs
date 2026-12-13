//! Host on-screen keyboard: starts or closes Windows' On-Screen Keyboard (osk.exe).
//!
//! osk.exe needs UI access, so it is started through the shell (`start`), not CreateProcess.

use crate::state::log;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn toggle_async() {
    std::thread::spawn(toggle_now);
}

/// Toggle and wait for it (the `osk` command line test).
pub fn toggle_now() {
    let running = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq osk.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("osk.exe"))
        .unwrap_or(false);
    let r = if running {
        Command::new("taskkill").args(["/IM", "osk.exe"]).creation_flags(CREATE_NO_WINDOW).status()
    } else {
        Command::new("cmd").args(["/C", "start", "", "osk.exe"]).creation_flags(CREATE_NO_WINDOW).status()
    };
    match r {
        Ok(_) => log(format!("on-screen keyboard {}", if running { "closed" } else { "started" })),
        Err(e) => log(format!("on-screen keyboard: {e}")),
    }
}
