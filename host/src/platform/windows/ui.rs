//! Windows window/tray glue for ui.rs.

use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW};

/// The settings window, for showing it from other threads (0 = unknown yet).
static HWND_VALUE: AtomicIsize = AtomicIsize::new(0);

pub fn configure_event_loop(_b: &mut eframe::EventLoopBuilder<eframe::UserEvent>) {}

/// Remember the native window so `wake_window` can show it while egui is idle.
pub fn remember_window(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(h) = cc.window_handle() {
        if let RawWindowHandle::Win32(w) = h.as_raw() {
            HWND_VALUE.store(w.hwnd.get(), Ordering::SeqCst);
        }
    }
}

/// Show and focus the window from any thread. A hidden eframe window on Windows may not get
/// frames (so `logic` would not see a tray click or `yansi-host show`); showing it natively
/// restarts the frame loop, which then handles the pending request.
pub fn wake_window() {
    let v = HWND_VALUE.load(Ordering::SeqCst);
    if v == 0 {
        return;
    }
    let hwnd = HWND(v as *mut core::ffi::c_void);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn activate_app() {
    wake_window();
}

/// macOS only (Dock/Finder reopen).
pub fn install_reopen_handler() {}

/// macOS only; the permissions card is not shown on Windows.
pub fn open_settings_pane(_anchor: &str) {}

/// Tray icon colour: white, for the usual dark taskbar (no template images on Windows).
pub const TRAY_RGB: [u8; 3] = [255, 255, 255];

pub fn with_tray_icon(b: tray_icon::TrayIconBuilder, icon: tray_icon::Icon) -> tray_icon::TrayIconBuilder {
    b.with_icon(icon)
}

pub const TRAY_CLOSE_NOTE: &str = "Closing this window keeps Yansi running in the notification area (tray).";

/// Pairing card hint.
pub const PAIR_NOTE: &str = "Connect a Mac, an Android device or another Windows PC with a 6-digit code. No keys to copy.";

pub const FIREWALL_NOTE: Option<&str> = Some(
    "The first time Yansi Host listens, Windows Firewall asks whether to allow it. Allow it on \
     private networks, or devices on this network cannot connect. Experimental: the Windows host \
     cannot see or control UAC prompts, the lock screen or apps running as administrator.",
);

/// Tray menu clicks, handled right away (see `wake_window`). Quit exits here; Open and Pair
/// show the window, and `logic` then runs the action from the event queue.
pub fn on_menu_event(show: bool, quit: bool) {
    if quit {
        crate::state::log("quit from menu");
        super::ipc::cleanup();
        std::process::exit(0);
    }
    if show {
        wake_window();
    }
}

/// Title bar / taskbar icon (eframe would show its own egui logo otherwise).
pub fn window_icon() -> Option<eframe::egui::IconData> {
    let rgba = include_bytes!("../../../../assets/icon-64.rgba").to_vec();
    Some(eframe::egui::IconData { rgba, width: 64, height: 64 })
}
