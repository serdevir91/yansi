//! Physical key (winit) -> macOS virtual keycode (kVK_*).

use winit::keyboard::KeyCode as K;

pub fn mac_keycode(k: K) -> Option<u16> {
    Some(match k {
        K::KeyA => 0x00, K::KeyS => 0x01, K::KeyD => 0x02, K::KeyF => 0x03, K::KeyH => 0x04,
        K::KeyG => 0x05, K::KeyZ => 0x06, K::KeyX => 0x07, K::KeyC => 0x08, K::KeyV => 0x09,
        K::IntlBackslash => 0x0A, K::KeyB => 0x0B, K::KeyQ => 0x0C, K::KeyW => 0x0D, K::KeyE => 0x0E,
        K::KeyR => 0x0F, K::KeyY => 0x10, K::KeyT => 0x11, K::Digit1 => 0x12, K::Digit2 => 0x13,
        K::Digit3 => 0x14, K::Digit4 => 0x15, K::Digit6 => 0x16, K::Digit5 => 0x17, K::Equal => 0x18,
        K::Digit9 => 0x19, K::Digit7 => 0x1A, K::Minus => 0x1B, K::Digit8 => 0x1C, K::Digit0 => 0x1D,
        K::BracketRight => 0x1E, K::KeyO => 0x1F, K::KeyU => 0x20, K::BracketLeft => 0x21, K::KeyI => 0x22,
        K::KeyP => 0x23, K::Enter => 0x24, K::KeyL => 0x25, K::KeyJ => 0x26, K::Quote => 0x27,
        K::KeyK => 0x28, K::Semicolon => 0x29, K::Backslash => 0x2A, K::Comma => 0x2B, K::Slash => 0x2C,
        K::KeyN => 0x2D, K::KeyM => 0x2E, K::Period => 0x2F, K::Tab => 0x30, K::Space => 0x31,
        K::Backquote => 0x32, K::Backspace => 0x33, K::Escape => 0x35,
        K::SuperRight => 0x36, K::SuperLeft => 0x37, K::ShiftLeft => 0x38, K::CapsLock => 0x39,
        K::AltLeft => 0x3A, K::ControlLeft => 0x3B, K::ShiftRight => 0x3C, K::AltRight => 0x3D,
        K::ControlRight => 0x3E, K::Fn => 0x3F, K::F17 => 0x40, K::NumpadDecimal => 0x41,
        K::NumpadMultiply => 0x43, K::NumpadAdd => 0x45, K::NumLock => 0x47,
        K::AudioVolumeUp => 0x48, K::AudioVolumeDown => 0x49, K::AudioVolumeMute => 0x4A,
        K::NumpadDivide => 0x4B, K::NumpadEnter => 0x4C, K::NumpadSubtract => 0x4E, K::F18 => 0x4F,
        K::F19 => 0x50, K::NumpadEqual => 0x51, K::Numpad0 => 0x52, K::Numpad1 => 0x53,
        K::Numpad2 => 0x54, K::Numpad3 => 0x55, K::Numpad4 => 0x56, K::Numpad5 => 0x57,
        K::Numpad6 => 0x58, K::Numpad7 => 0x59, K::F20 => 0x5A, K::Numpad8 => 0x5B, K::Numpad9 => 0x5C,
        K::IntlYen => 0x5D, K::IntlRo => 0x5E, K::NumpadComma => 0x5F,
        K::F5 => 0x60, K::F6 => 0x61, K::F7 => 0x62, K::F3 => 0x63, K::F8 => 0x64, K::F9 => 0x65,
        K::Lang2 => 0x66, K::F11 => 0x67, K::Lang1 => 0x68, K::F13 => 0x69, K::F16 => 0x6A,
        K::F14 => 0x6B, K::F10 => 0x6D, K::ContextMenu => 0x6E, K::F12 => 0x6F, K::F15 => 0x71,
        K::Insert => 0x72, K::Home => 0x73, K::PageUp => 0x74, K::Delete => 0x75, K::F4 => 0x76,
        K::End => 0x77, K::F2 => 0x78, K::PageDown => 0x79, K::F1 => 0x7A,
        K::ArrowLeft => 0x7B, K::ArrowRight => 0x7C, K::ArrowDown => 0x7D, K::ArrowUp => 0x7E,
        _ => return None,
    })
}

/// Swap Control and Command so Windows-style Ctrl+C/V/... act as Cmd+C/V on the Mac.
pub fn swap_ctrl_cmd(code: u16) -> u16 {
    match code {
        0x3B => 0x37,
        0x37 => 0x3B,
        0x3E => 0x36,
        0x36 => 0x3E,
        c => c,
    }
}

/// ISO keyboards: macOS reports the key left of Z and the key under Esc swapped.
pub fn iso_swap(code: u16) -> u16 {
    match code {
        0x0A => 0x32,
        0x32 => 0x0A,
        c => c,
    }
}
