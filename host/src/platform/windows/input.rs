//! Mouse/keyboard injection with SendInput. Keys arrive as macOS kVK codes and are mapped by
//! `soft::keys` (physical scan codes, Cmd -> Ctrl). Windows does not let a normal process inject
//! into elevated windows (UIPI) or the secure desktop (UAC, lock screen).

use super::capture::{display_rect, DisplayId};
use crate::platform::soft::keys::{from_mac, WinKey};
use proto::msg::{BTN_BACK, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use std::collections::HashSet;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY, VK_BACK, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, XBUTTON1, XBUTTON2,
};

/// Wheel units (1/120 notch) per macOS scroll line: Windows scrolls 3 lines per 120-unit notch,
/// and a Windows client sends 3 lines per notch, so a notch round-trips to exactly 120.
const UNITS_PER_LINE: f32 = 40.0;
/// Wheel units per macOS scroll pixel (trackpads). About one 20 px line per 40 units.
const UNITS_PER_PIXEL: f32 = 2.0;

pub struct Injector {
    /// The streamed display on the virtual desktop (physical pixels).
    rect: RECT,
    keys: HashSet<u16>,
    buttons: [bool; 5],
    wheel_acc: (f32, f32),
}

fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn key_input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn send(inputs: &[INPUT]) {
    if !inputs.is_empty() {
        unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    }
}

impl Injector {
    pub fn new(display: DisplayId) -> Self {
        let rect = display_rect(display).unwrap_or(RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
        Self { rect, keys: HashSet::new(), buttons: [false; 5], wheel_acc: (0.0, 0.0) }
    }

    pub fn mouse_move(&mut self, nx: f32, ny: f32) {
        let r = self.rect;
        let px = r.left as f64 + nx.clamp(0.0, 1.0) as f64 * (r.right - r.left - 1) as f64;
        let py = r.top as f64 + ny.clamp(0.0, 1.0) as f64 * (r.bottom - r.top - 1) as f64;
        // Absolute coordinates are 0..65535 across the whole virtual desktop.
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN) as f64,
                GetSystemMetrics(SM_YVIRTUALSCREEN) as f64,
                GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2) as f64,
                GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2) as f64,
            )
        };
        let ax = ((px - vx) * 65535.0 / (vw - 1.0)).round() as i32;
        let ay = ((py - vy) * 65535.0 / (vh - 1.0)).round() as i32;
        send(&[mouse(ax, ay, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)]);
    }

    pub fn mouse_button(&mut self, button: u8, down: bool) {
        let (flags, data) = match (button, down) {
            (BTN_LEFT, true) => (MOUSEEVENTF_LEFTDOWN, 0),
            (BTN_LEFT, false) => (MOUSEEVENTF_LEFTUP, 0),
            (BTN_RIGHT, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
            (BTN_RIGHT, false) => (MOUSEEVENTF_RIGHTUP, 0),
            (BTN_MIDDLE, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
            (BTN_MIDDLE, false) => (MOUSEEVENTF_MIDDLEUP, 0),
            (BTN_BACK, true) => (MOUSEEVENTF_XDOWN, XBUTTON1 as u32),
            (BTN_BACK, false) => (MOUSEEVENTF_XUP, XBUTTON1 as u32),
            (BTN_FORWARD, true) => (MOUSEEVENTF_XDOWN, XBUTTON2 as u32),
            (BTN_FORWARD, false) => (MOUSEEVENTF_XUP, XBUTTON2 as u32),
            _ => return,
        };
        let idx = button as usize;
        if self.buttons[idx] == down {
            return;
        }
        self.buttons[idx] = down;
        // Windows counts double clicks itself (time + distance), no click state to send.
        send(&[mouse(0, 0, data, flags)]);
    }

    /// `dy` > 0 scrolls up and `dx` > 0 scrolls left (macOS wheel convention, which every
    /// client sends). Windows' horizontal wheel is positive to the right, hence the sign flip.
    pub fn scroll(&mut self, dx: f32, dy: f32, pixels: bool) {
        let k = if pixels { UNITS_PER_PIXEL } else { UNITS_PER_LINE };
        self.wheel_acc.0 += -dx * k;
        self.wheel_acc.1 += dy * k;
        let (h, v) = (self.wheel_acc.0.trunc(), self.wheel_acc.1.trunc());
        self.wheel_acc.0 -= h;
        self.wheel_acc.1 -= v;
        let mut ev = Vec::new();
        if v != 0.0 {
            ev.push(mouse(0, 0, v as i32 as u32, MOUSEEVENTF_WHEEL));
        }
        if h != 0.0 {
            ev.push(mouse(0, 0, h as i32 as u32, MOUSEEVENTF_HWHEEL));
        }
        send(&ev);
    }

    pub fn key(&mut self, keycode: u16, down: bool) {
        let Some(k) = from_mac(keycode) else { return };
        if down {
            self.keys.insert(keycode);
        } else {
            self.keys.remove(&keycode);
        }
        let up = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
        let input = match k {
            WinKey::Scan(sc, ext) => {
                let e = if ext { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
                key_input(0, sc, KEYEVENTF_SCANCODE | e | up)
            }
            WinKey::Vk(vk, ext) => {
                let e = if ext { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
                key_input(vk, 0, e | up)
            }
        };
        send(&[input]);
    }

    /// Type text as Unicode, independent of the keyboard layout.
    pub fn type_text(&mut self, text: &str) {
        let mut ev = Vec::new();
        for c in text.chars() {
            let vk = match c {
                '\n' | '\r' => Some(VK_RETURN),
                '\t' => Some(VK_TAB),
                '\u{8}' => Some(VK_BACK),
                _ => None,
            };
            if let Some(vk) = vk {
                ev.push(key_input(vk.0, 0, KEYBD_EVENT_FLAGS(0)));
                ev.push(key_input(vk.0, 0, KEYEVENTF_KEYUP));
                continue;
            }
            let mut buf = [0u16; 2];
            for &u in c.encode_utf16(&mut buf).iter() {
                ev.push(key_input(0, u, KEYEVENTF_UNICODE));
                ev.push(key_input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
        }
        send(&ev);
    }

    /// Release every held key and button (on disconnect or client focus loss).
    pub fn release_all(&mut self) {
        let keys: Vec<u16> = self.keys.iter().copied().collect();
        for k in keys {
            self.key(k, false);
        }
        for b in 0..5u8 {
            if self.buttons[b as usize] {
                self.mouse_button(b, false);
            }
        }
    }
}
