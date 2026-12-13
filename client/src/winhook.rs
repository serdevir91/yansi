//! Windows: a low-level keyboard hook so that Win, Alt+Tab, Ctrl+Esc, Alt+F4 and the like
//! reach the Mac instead of Windows while the stream window is in front.

use crate::{keymap, Hotkey, UserEvent};
use proto::msg::Msg;
use std::ffi::c_void;
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use winit::event_loop::EventLoopProxy;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::scancode::PhysicalKeyExtScancode;

pub struct Target {
    pub ctrl: Sender<Msg>,
    pub proxy: EventLoopProxy<UserEvent>,
    pub hwnd: isize,
    pub swap_ctrl_cmd: bool,
    pub iso_swap: bool,
}

static TARGET: Mutex<Option<Target>> = Mutex::new(None);
static MODS: Mutex<[bool; 3]> = Mutex::new([false; 3]);

#[repr(C)]
struct KbdLlHookStruct {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    extra: usize,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowsHookExW(id: i32, proc_: extern "system" fn(i32, usize, isize) -> isize, hmod: *mut c_void, thread: u32) -> *mut c_void;
    fn CallNextHookEx(h: *mut c_void, code: i32, w: usize, l: isize) -> isize;
    fn GetForegroundWindow() -> isize;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
}

const WH_KEYBOARD_LL: i32 = 13;
const LLKHF_EXTENDED: u32 = 0x01;
const LLKHF_INJECTED: u32 = 0x10;

/// Install once on the UI thread (the winit loop pumps the messages the hook needs).
pub fn install() -> bool {
    unsafe { !SetWindowsHookExW(WH_KEYBOARD_LL, hook, GetModuleHandleW(std::ptr::null()), 0).is_null() }
}

pub fn set_target(t: Option<Target>) {
    *MODS.lock().unwrap() = [false; 3];
    *TARGET.lock().unwrap() = t;
}

extern "system" fn hook(code: i32, w: usize, l: isize) -> isize {
    if code == 0 && handle(w, l) {
        return 1;
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w, l) }
}

fn handle(w: usize, l: isize) -> bool {
    let Ok(guard) = TARGET.try_lock() else { return false };
    let Some(t) = guard.as_ref() else { return false };
    if unsafe { GetForegroundWindow() } != t.hwnd {
        return false;
    }
    let k = unsafe { &*(l as *const KbdLlHookStruct) };
    if k.flags & LLKHF_INJECTED != 0 {
        return false;
    }
    // AltGr arrives as a fake left Ctrl (scan code 0x21D) + right Alt: drop the fake Ctrl.
    if k.scan_code == 0x21D {
        return true;
    }
    let down = w == 0x100 || w == 0x104; // WM_KEYDOWN / WM_SYSKEYDOWN
    let mut sc = k.scan_code & 0xFF;
    if k.flags & LLKHF_EXTENDED != 0 {
        sc |= 0xE000;
    }
    let PhysicalKey::Code(code) = PhysicalKey::from_scancode(sc) else { return false };
    let mut mods = MODS.lock().unwrap();
    match code {
        KeyCode::ControlLeft | KeyCode::ControlRight => mods[0] = down,
        KeyCode::AltLeft | KeyCode::AltRight => mods[1] = down,
        KeyCode::ShiftLeft | KeyCode::ShiftRight => mods[2] = down,
        _ => {}
    }
    let all = mods.iter().all(|&m| m);
    drop(mods);
    let hotkey = match code {
        KeyCode::F11 => Some(Hotkey::Fullscreen),
        KeyCode::KeyM if all => Some(Hotkey::Menu),
        KeyCode::KeyF if all => Some(Hotkey::Fullscreen),
        KeyCode::KeyQ if all => Some(Hotkey::Disconnect),
        _ => None,
    };
    if let Some(h) = hotkey {
        if down {
            let _ = t.proxy.send_event(UserEvent::Hotkey(h));
        }
        return true;
    }
    let Some(mut mac) = keymap::mac_keycode(code) else { return true };
    if t.swap_ctrl_cmd {
        mac = keymap::swap_ctrl_cmd(mac);
    }
    if t.iso_swap {
        mac = keymap::iso_swap(mac);
    }
    let _ = t.ctrl.send(Msg::Key { keycode: mac, down });
    true
}
