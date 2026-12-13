//! Host on-screen keyboard: shows or hides the macOS Accessibility Keyboard.
//!
//! macOS has no public call for it (the private UniversalAccess setter flips the preference
//! but no panel appears), so this flips the switch in System Settings > Accessibility >
//! Keyboard through the Accessibility API, which the host is already trusted for. The switch
//! and the "Turn off" confirm button are found by their AX identifiers, so the Mac's language
//! does not matter. System Settings is quit again if it was not open before.

use crate::state::log;
use core_foundation::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use std::ffi::c_void;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const PANE: &str = "x-apple.systempreferences:com.apple.preference.universalaccess?Keyboard";
const SWITCH_ID: &str = "AX_VIRTUAL_KEYBOARD";
/// "Keyboard" row on the Accessibility overview page.
const KEYBOARD_ROW_ID: &str = "AX_FEATURE_KEYBOARD";
/// Default button of the "turn off the Accessibility Keyboard?" sheet.
const CONFIRM_ID: &str = "action-button-1";
const APP_NAME: &str = "System Settings";

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementCopyAttributeValue(e: CFTypeRef, attr: CFStringRef, value: *mut CFTypeRef) -> i32;
    fn AXUIElementPerformAction(e: CFTypeRef, action: CFStringRef) -> i32;
    fn AXUIElementSetAttributeValue(e: CFTypeRef, attr: CFStringRef, value: CFTypeRef) -> i32;
}

static BUSY: AtomicBool = AtomicBool::new(false);

/// Toggle on a background thread (it takes a second or two); repeats while busy are dropped.
pub fn toggle_async() {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        toggle_now();
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// Toggle and wait for it (the `osk` command line test).
pub fn toggle_now() {
    let t = Instant::now();
    match toggle() {
        Ok(on) => log(format!(
            "on-screen keyboard {} ({:.1} s)",
            if on { "shown" } else { "hidden" },
            t.elapsed().as_secs_f32()
        )),
        Err(e) => log(format!("on-screen keyboard: {e}")),
    }
}

/// Returns the new state (true = keyboard shown).
fn toggle() -> Result<bool, String> {
    let was_open = settings_pid().is_some();
    Command::new("/usr/bin/open").args(["-g", PANE]).status().map_err(|e| e.to_string())?;
    // A cold start of System Settings can take several seconds before the pane is built.
    // The link sometimes stops on the Accessibility overview; then open its Keyboard row.
    let mut last_row = Instant::now() - Duration::from_secs(10);
    let Some((pid, switch)) = wait_for(Duration::from_secs(20), || {
        let pid = settings_pid()?;
        let a = app(pid);
        if let Some(e) = find(&a, SWITCH_ID, false) {
            return Some((pid, e));
        }
        if last_row.elapsed() > Duration::from_secs(2) {
            if let Some(row) = find(&a, KEYBOARD_ROW_ID, false) {
                press(&row);
                last_row = Instant::now();
            }
        }
        None
    }) else {
        if !was_open {
            let _ = Command::new("/usr/bin/killall").arg(APP_NAME).status();
        }
        return Err("Accessibility Keyboard switch not found in System Settings".into());
    };
    let was_on = number(&switch).unwrap_or(0) != 0;
    press(&switch);
    if was_on {
        // macOS asks "Are you sure you want to turn off the Accessibility Keyboard?".
        if let Some(ok) = wait_for(Duration::from_secs(3), || find(&app(pid), CONFIRM_ID, true)) {
            press(&ok);
        }
    }
    std::thread::sleep(Duration::from_millis(400));
    if was_open {
        let hidden = CFBoolean::true_value();
        unsafe {
            AXUIElementSetAttributeValue(app(pid).as_CFTypeRef(), cfs("AXHidden").as_concrete_TypeRef(), hidden.as_CFTypeRef());
        }
    } else {
        let _ = Command::new("/usr/bin/killall").arg(APP_NAME).status();
    }
    Ok(!was_on)
}

fn settings_pid() -> Option<i32> {
    let out = Command::new("/usr/bin/pgrep").args(["-x", APP_NAME]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()
}

fn wait_for<T>(limit: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + limit;
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn cfs(s: &str) -> CFString {
    CFString::new(s)
}

fn app(pid: i32) -> CFType {
    unsafe { CFType::wrap_under_create_rule(AXUIElementCreateApplication(pid)) }
}

fn attr(e: &CFType, name: &str) -> Option<CFType> {
    let mut v: CFTypeRef = std::ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(e.as_CFTypeRef(), cfs(name).as_concrete_TypeRef(), &mut v) };
    (err == 0 && !v.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(v) })
}

fn string(e: &CFType, name: &str) -> Option<String> {
    attr(e, name)?.downcast::<CFString>().map(|s| s.to_string())
}

fn number(e: &CFType) -> Option<i64> {
    let v = attr(e, "AXValue")?;
    if let Some(n) = v.downcast::<CFNumber>() {
        return n.to_i64();
    }
    v.downcast::<CFBoolean>().map(|b| bool::from(b) as i64)
}

fn list(e: &CFType, name: &str) -> Vec<CFType> {
    let Some(arr) = attr(e, name) else { return Vec::new() };
    let a = arr.as_CFTypeRef() as CFArrayRef;
    let n = unsafe { CFArrayGetCount(a) };
    (0..n)
        .map(|i| unsafe { CFType::wrap_under_get_rule(CFArrayGetValueAtIndex(a, i) as *const c_void) })
        .collect()
}

fn press(e: &CFType) {
    unsafe { AXUIElementPerformAction(e.as_CFTypeRef(), cfs("AXPress").as_concrete_TypeRef()) };
}

/// Depth-first search of all windows for the element with this AX identifier. `in_sheet`
/// only matches inside a sheet (the confirm dialog).
fn find(app: &CFType, id: &str, in_sheet: bool) -> Option<CFType> {
    fn walk(e: &CFType, id: &str, in_sheet: bool, sheet: bool, depth: u32) -> Option<CFType> {
        if depth > 30 {
            return None;
        }
        let sheet = sheet || string(e, "AXRole").as_deref() == Some("AXSheet");
        if (!in_sheet || sheet) && string(e, "AXIdentifier").as_deref() == Some(id) {
            return Some(e.clone());
        }
        list(e, "AXChildren").iter().find_map(|c| walk(c, id, in_sheet, sheet, depth + 1))
    }
    list(app, "AXWindows").iter().find_map(|w| walk(w, id, in_sheet, false, 0))
}
