//! macOS virtual key codes (kVK_*, what every Yansi client sends) -> Windows keys.
//! Mostly the inverse of client/src/keymap.rs: physical key positions as set-1 scan codes, so
//! the Windows keyboard layout decides the character, like a real keyboard would.
//!
//! Modifiers are swapped so shortcuts work: Cmd (what a Mac sends for Cmd+C, and what a Windows
//! client sends for Ctrl with its default "Ctrl works as Cmd") -> Ctrl, and Control (what a
//! Windows client sends for its Win key with that setting) -> Win. A Windows client therefore
//! round-trips exactly; from a Mac, Cmd+C copies and Control acts as the Windows key.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinKey {
    /// Scan code (set 1) and whether it needs KEYEVENTF_EXTENDEDKEY (E0 prefix).
    Scan(u16, bool),
    /// Virtual-key code for keys without a reliable scan code (media, IME, Num Lock).
    Vk(u16, bool),
}

use WinKey::{Scan, Vk};

pub fn from_mac(kvk: u16) -> Option<WinKey> {
    let s = |c: u16| Scan(c, false);
    let e = |c: u16| Scan(c, true);
    Some(match kvk {
        0x00 => s(0x1E), // A
        0x01 => s(0x1F), // S
        0x02 => s(0x20), // D
        0x03 => s(0x21), // F
        0x04 => s(0x23), // H
        0x05 => s(0x22), // G
        0x06 => s(0x2C), // Z
        0x07 => s(0x2D), // X
        0x08 => s(0x2E), // C
        0x09 => s(0x2F), // V
        0x0A => s(0x56), // ISO key left of Z (< >)
        0x0B => s(0x30), // B
        0x0C => s(0x10), // Q
        0x0D => s(0x11), // W
        0x0E => s(0x12), // E
        0x0F => s(0x13), // R
        0x10 => s(0x15), // Y
        0x11 => s(0x14), // T
        0x12 => s(0x02), // 1
        0x13 => s(0x03), // 2
        0x14 => s(0x04), // 3
        0x15 => s(0x05), // 4
        0x16 => s(0x07), // 6
        0x17 => s(0x06), // 5
        0x18 => s(0x0D), // =
        0x19 => s(0x0A), // 9
        0x1A => s(0x08), // 7
        0x1B => s(0x0C), // -
        0x1C => s(0x09), // 8
        0x1D => s(0x0B), // 0
        0x1E => s(0x1B), // ]
        0x1F => s(0x18), // O
        0x20 => s(0x16), // U
        0x21 => s(0x1A), // [
        0x22 => s(0x17), // I
        0x23 => s(0x19), // P
        0x24 => s(0x1C), // Return
        0x25 => s(0x26), // L
        0x26 => s(0x24), // J
        0x27 => s(0x28), // '
        0x28 => s(0x25), // K
        0x29 => s(0x27), // ;
        0x2A => s(0x2B), // backslash
        0x2B => s(0x33), // ,
        0x2C => s(0x35), // /
        0x2D => s(0x31), // N
        0x2E => s(0x32), // M
        0x2F => s(0x34), // .
        0x30 => s(0x0F), // Tab
        0x31 => s(0x39), // Space
        0x32 => s(0x29), // ` (key under Esc)
        0x33 => s(0x0E), // Backspace
        0x35 => s(0x01), // Escape
        0x36 => e(0x1D), // right Cmd -> right Ctrl
        0x37 => s(0x1D), // left Cmd -> left Ctrl
        0x38 => s(0x2A), // left Shift
        0x39 => s(0x3A), // Caps Lock
        0x3A => s(0x38), // left Option -> left Alt
        0x3B => e(0x5B), // left Control -> left Win
        0x3C => s(0x36), // right Shift
        0x3D => e(0x38), // right Option -> right Alt (AltGr)
        0x3E => e(0x5C), // right Control -> right Win
        0x40 => s(0x68), // F17
        0x41 => s(0x53), // keypad .
        0x43 => s(0x37), // keypad *
        0x45 => s(0x4E), // keypad +
        0x47 => Vk(0x90, true), // Clear / Num Lock
        0x48 => Vk(0xAF, true), // volume up
        0x49 => Vk(0xAE, true), // volume down
        0x4A => Vk(0xAD, true), // mute
        0x4B => e(0x35), // keypad /
        0x4C => e(0x1C), // keypad Enter
        0x4E => s(0x4A), // keypad -
        0x4F => s(0x69), // F18
        0x50 => s(0x6A), // F19
        0x51 => s(0x59), // keypad =
        0x52 => s(0x52), // keypad 0
        0x53 => s(0x4F), // keypad 1
        0x54 => s(0x50), // keypad 2
        0x55 => s(0x51), // keypad 3
        0x56 => s(0x4B), // keypad 4
        0x57 => s(0x4C), // keypad 5
        0x58 => s(0x4D), // keypad 6
        0x59 => s(0x47), // keypad 7
        0x5A => s(0x6B), // F20
        0x5B => s(0x48), // keypad 8
        0x5C => s(0x49), // keypad 9
        0x5D => s(0x7D), // JIS Yen
        0x5E => s(0x73), // JIS Ro
        0x5F => s(0x7E), // keypad , (JIS)
        0x60 => s(0x3F), // F5
        0x61 => s(0x40), // F6
        0x62 => s(0x41), // F7
        0x63 => s(0x3D), // F3
        0x64 => s(0x42), // F8
        0x65 => s(0x43), // F9
        0x66 => Vk(0x19, false), // JIS Eisu / Lang2 -> VK_HANJA
        0x67 => s(0x57), // F11
        0x68 => Vk(0x15, false), // JIS Kana / Lang1 -> VK_KANA (Hangul)
        0x69 => s(0x64), // F13
        0x6A => s(0x67), // F16
        0x6B => s(0x65), // F14
        0x6D => s(0x44), // F10
        0x6E => e(0x5D), // context menu (Apps)
        0x6F => s(0x58), // F12
        0x71 => s(0x66), // F15
        0x72 => e(0x52), // Help / Insert
        0x73 => e(0x47), // Home
        0x74 => e(0x49), // Page Up
        0x75 => e(0x53), // forward Delete
        0x76 => s(0x3E), // F4
        0x77 => e(0x4F), // End
        0x78 => s(0x3C), // F2
        0x79 => e(0x51), // Page Down
        0x7A => s(0x3B), // F1
        0x7B => e(0x4B), // Left
        0x7C => e(0x4D), // Right
        0x7D => e(0x50), // Down
        0x7E => e(0x48), // Up
        // 0x3F Fn and anything unknown: nothing to send.
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_and_layout_keys() {
        // Cmd+C from a Mac (or Ctrl+C from a Windows client) -> Ctrl + C.
        assert_eq!(from_mac(0x37), Some(Scan(0x1D, false)));
        assert_eq!(from_mac(0x08), Some(Scan(0x2E, false)));
        // Windows client's Win key (sent as Control) -> Win.
        assert_eq!(from_mac(0x3B), Some(Scan(0x5B, true)));
        // Arrows are extended keys.
        assert_eq!(from_mac(0x7E), Some(Scan(0x48, true)));
        assert_eq!(from_mac(0x3F), None);
    }

    #[test]
    fn no_two_keys_share_a_scan_code() {
        let mut seen = std::collections::HashMap::new();
        for k in 0u16..0x80 {
            if let Some(Scan(c, ext)) = from_mac(k) {
                if let Some(prev) = seen.insert((c, ext), k) {
                    panic!("kVK {prev:#x} and {k:#x} both map to scan {c:#x} ext={ext}");
                }
            }
        }
    }
}
