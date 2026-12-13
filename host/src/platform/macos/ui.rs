//! macOS window/menu-bar glue for ui.rs.

use std::sync::atomic::Ordering;

/// Menu-bar app: no Dock icon.
pub fn configure_event_loop(b: &mut winit::event_loop::EventLoopBuilder<eframe::UserEvent>) {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
    b.with_activation_policy(ActivationPolicy::Accessory);
}

/// Windows needs the native window handle to show a hidden window; macOS does not.
pub fn remember_window(_cc: &eframe::CreationContext<'_>) {}

/// Show the hidden window right away from any thread (Windows only; on macOS the egui frame loop
/// keeps running while hidden and handles it).
pub fn wake_window() {}

/// Menu-bar icon colour: black template image, macOS tints it for light/dark menu bars.
pub const TRAY_RGB: [u8; 3] = [0, 0, 0];

pub fn with_tray_icon(b: tray_icon::TrayIconBuilder, icon: tray_icon::Icon) -> tray_icon::TrayIconBuilder {
    b.with_icon_templated(icon)
}
pub const TRAY_CLOSE_NOTE: &str = "Closing this window keeps Yansi running in the menu bar.";

/// Open System Settings > Privacy & Security at `anchor`.
pub fn open_settings_pane(anchor: &str) {
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
    let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
}

/// Bring this menu-bar (accessory) app to the front so its window is not hidden behind others.
pub fn activate_app() {
    use std::ffi::c_void;
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const std::ffi::c_char) -> *mut c_void;
        fn sel_registerName(name: *const std::ffi::c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    unsafe {
        let send: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
        let send_bool: extern "C" fn(*mut c_void, *mut c_void, bool) = std::mem::transmute(objc_msgSend as *const c_void);
        let app = send(objc_getClass(c"NSApplication".as_ptr()), sel_registerName(c"sharedApplication".as_ptr()));
        if !app.is_null() {
            send_bool(app, sel_registerName(c"activateIgnoringOtherApps:".as_ptr()), true);
        }
    }
}

/// Finder double-click / `open` on the running app: show the window.
/// winit's app delegate has no reopen handler, so we add one at runtime.
pub fn install_reopen_handler() {
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn object_getClass(obj: *mut c_void) -> *mut c_void;
        fn class_addMethod(cls: *mut c_void, sel: *mut c_void, imp: *const c_void, types: *const c_char) -> bool;
        fn objc_msgSend();
    }
    extern "C" fn reopen(_this: *mut c_void, _cmd: *mut c_void, _app: *mut c_void, _visible: bool) -> bool {
        if let Some(st) = crate::state::global() {
            st.show_request.store(true, Ordering::SeqCst);
            st.notify();
        }
        true
    }
    unsafe {
        let send: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
        let app = send(objc_getClass(c"NSApplication".as_ptr()), sel_registerName(c"sharedApplication".as_ptr()));
        if app.is_null() {
            return;
        }
        let delegate = send(app, sel_registerName(c"delegate".as_ptr()));
        if delegate.is_null() {
            return;
        }
        let cls = object_getClass(delegate);
        let sel = sel_registerName(c"applicationShouldHandleReopen:hasVisibleWindows:".as_ptr());
        class_addMethod(cls, sel, reopen as *const c_void, c"c@:@c".as_ptr());
    }
}

/// Pairing card hint.
pub const PAIR_NOTE: &str = "Connect a Windows PC, an Android device or another Mac with a 6-digit code. No keys to copy.";
/// No firewall card on macOS.
pub const FIREWALL_NOTE: Option<&str> = None;

/// Tray menu side channel; macOS handles everything in the egui frame loop.
pub fn on_menu_event(_show: bool, _quit: bool) {}

/// Keep eframe's default (the menu-bar app has no Dock icon).
pub fn window_icon() -> Option<eframe::egui::IconData> {
    None
}
