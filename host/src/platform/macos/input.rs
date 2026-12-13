//! Mouse/keyboard injection with CGEvent (needs the Accessibility permission).

use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField, ScrollEventUnit,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;
use proto::msg::{BTN_BACK, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use std::collections::HashSet;
use std::time::Instant;

pub struct Injector {
    display: CGDisplay,
    pos: CGPoint,
    buttons: [bool; 5],
    keys: HashSet<u16>,
    flags: CGEventFlags,
    last_click: Option<(u8, Instant, CGPoint, i64)>,
    scroll_acc: (f32, f32),
    pixel_acc: (f32, f32),
    /// One event source for the whole session (creating one per event is slow).
    src: Option<CGEventSource>,
    double_click_ms: u128,
}

fn modifier_flag(keycode: u16) -> Option<CGEventFlags> {
    Some(match keycode {
        56 | 60 => CGEventFlags::CGEventFlagShift,
        59 | 62 => CGEventFlags::CGEventFlagControl,
        58 | 61 => CGEventFlags::CGEventFlagAlternate,
        55 | 54 => CGEventFlags::CGEventFlagCommand,
        63 => CGEventFlags::CGEventFlagSecondaryFn,
        _ => return None,
    })
}

impl Injector {
    pub fn new(display_id: u32) -> Self {
        let display = CGDisplay::new(display_id);
        let b = display.bounds();
        Self {
            display,
            pos: CGPoint::new(b.origin.x + b.size.width / 2.0, b.origin.y + b.size.height / 2.0),
            buttons: [false; 5],
            keys: HashSet::new(),
            flags: CGEventFlags::CGEventFlagNull,
            last_click: None,
            scroll_acc: (0.0, 0.0),
            pixel_acc: (0.0, 0.0),
            src: CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok(),
            double_click_ms: (super::clipboard::double_click_interval() * 1000.0) as u128,
        }
    }

    fn source(&self) -> Option<CGEventSource> {
        self.src.clone().or_else(|| CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok())
    }

    fn post(&self, ev: CGEvent) {
        ev.set_flags(self.flags);
        ev.post(CGEventTapLocation::HID);
    }

    pub fn mouse_move(&mut self, nx: f32, ny: f32) {
        let b = self.display.bounds();
        let nx = nx.clamp(0.0, 1.0) as f64;
        let ny = ny.clamp(0.0, 1.0) as f64;
        let prev = self.pos;
        self.pos = CGPoint::new(
            b.origin.x + nx * (b.size.width - 1.0),
            b.origin.y + ny * (b.size.height - 1.0),
        );
        let (ty, btn) = if self.buttons[0] {
            (CGEventType::LeftMouseDragged, CGMouseButton::Left)
        } else if self.buttons[1] {
            (CGEventType::RightMouseDragged, CGMouseButton::Right)
        } else if self.buttons[2..].iter().any(|&b| b) {
            (CGEventType::OtherMouseDragged, CGMouseButton::Center)
        } else {
            (CGEventType::MouseMoved, CGMouseButton::Left)
        };
        if let Some(src) = self.source() {
            if let Ok(ev) = CGEvent::new_mouse_event(src, ty, self.pos, btn) {
                // Relative motion too: sliders, canvases and games read the deltas.
                ev.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_X, (self.pos.x - prev.x).round() as i64);
                ev.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_Y, (self.pos.y - prev.y).round() as i64);
                if !matches!(ty, CGEventType::MouseMoved) {
                    let clicks = self.last_click.map(|c| c.3).unwrap_or(1);
                    ev.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
                }
                self.post(ev);
            }
        }
    }

    pub fn mouse_button(&mut self, button: u8, down: bool) {
        let (ty, btn) = match (button, down) {
            (BTN_LEFT, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left),
            (BTN_LEFT, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left),
            (BTN_RIGHT, true) => (CGEventType::RightMouseDown, CGMouseButton::Right),
            (BTN_RIGHT, false) => (CGEventType::RightMouseUp, CGMouseButton::Right),
            (BTN_MIDDLE, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center),
            (BTN_MIDDLE, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
            (BTN_BACK | BTN_FORWARD, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center),
            (BTN_BACK | BTN_FORWARD, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
            _ => return,
        };
        let idx = button as usize;
        if self.buttons[idx] == down {
            return;
        }
        self.buttons[idx] = down;
        // Click count so double/triple clicks work.
        let clicks = if down {
            let n = match self.last_click {
                Some((b, t, p, n))
                    if b == button
                        && t.elapsed().as_millis() < self.double_click_ms
                        && (p.x - self.pos.x).abs() < 6.0
                        && (p.y - self.pos.y).abs() < 6.0 => n + 1,
                _ => 1,
            };
            self.last_click = Some((button, Instant::now(), self.pos, n));
            n
        } else {
            self.last_click.map(|c| c.3).unwrap_or(1)
        };
        if let Some(src) = self.source() {
            if let Ok(ev) = CGEvent::new_mouse_event(src, ty, self.pos, btn) {
                ev.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
                if button >= BTN_BACK {
                    // Other buttons 3/4 are back/forward in browsers and Finder.
                    ev.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, button as i64);
                }
                self.post(ev);
            }
        }
    }

    pub fn scroll(&mut self, dx: f32, dy: f32, pixels: bool) {
        let Some(src) = self.source() else { return };
        let ev = if pixels {
            // Keep the fractions: slow finger scrolls are many sub-pixel steps.
            self.pixel_acc.0 += dx;
            self.pixel_acc.1 += dy;
            let (px, py) = (self.pixel_acc.0.trunc(), self.pixel_acc.1.trunc());
            self.pixel_acc.0 -= px;
            self.pixel_acc.1 -= py;
            if px == 0.0 && py == 0.0 {
                return;
            }
            CGEvent::new_scroll_event(src, ScrollEventUnit::PIXEL, 2, py as i32, px as i32, 0)
        } else {
            self.scroll_acc.0 += dx;
            self.scroll_acc.1 += dy;
            let (lx, ly) = (self.scroll_acc.0.trunc(), self.scroll_acc.1.trunc());
            self.scroll_acc.0 -= lx;
            self.scroll_acc.1 -= ly;
            if lx == 0.0 && ly == 0.0 {
                return;
            }
            CGEvent::new_scroll_event(src, ScrollEventUnit::LINE, 2, ly as i32, lx as i32, 0)
        };
        if let Ok(ev) = ev {
            self.post(ev);
        }
    }

    pub fn key(&mut self, keycode: u16, down: bool) {
        if keycode == 57 {
            // Caps Lock toggles on key down only.
            if down {
                self.flags.toggle(CGEventFlags::CGEventFlagAlphaShift);
            }
        } else if let Some(f) = modifier_flag(keycode) {
            if down {
                self.flags.insert(f);
            } else {
                // Keep the flag if the twin key (left/right) is still held.
                let twin_held = self.keys.iter().any(|&k| k != keycode && modifier_flag(k) == Some(f));
                if !twin_held {
                    self.flags.remove(f);
                }
            }
        }
        if down {
            self.keys.insert(keycode);
        } else {
            self.keys.remove(&keycode);
        }
        if let Some(src) = self.source() {
            if let Ok(ev) = CGEvent::new_keyboard_event(src, keycode, down) {
                if (123..=126).contains(&keycode) {
                    // Arrow keys carry these flags on real hardware.
                    ev.set_flags(self.flags | CGEventFlags::CGEventFlagNumericPad | CGEventFlags::CGEventFlagSecondaryFn);
                    ev.post(CGEventTapLocation::HID);
                } else {
                    self.post(ev);
                }
            }
        }
    }

    /// Type text as Unicode, independent of the Mac keyboard layout.
    pub fn type_text(&mut self, text: &str) {
        let Some(src) = self.source() else { return };
        let mut chunk: Vec<u16> = Vec::new();
        let flush = |chunk: &mut Vec<u16>| {
            if chunk.is_empty() {
                return;
            }
            for down in [true, false] {
                if let Ok(ev) = CGEvent::new_keyboard_event(src.clone(), 0, down) {
                    ev.set_string_from_utf16_unchecked(chunk);
                    ev.set_flags(CGEventFlags::CGEventFlagNull);
                    ev.post(CGEventTapLocation::HID);
                }
            }
            chunk.clear();
        };
        for c in text.chars() {
            let special = match c {
                '\n' | '\r' => Some(36u16), // Return
                '\t' => Some(48),           // Tab
                '\u{8}' => Some(51),        // Backspace
                _ => None,
            };
            if let Some(k) = special {
                flush(&mut chunk);
                for down in [true, false] {
                    if let Ok(ev) = CGEvent::new_keyboard_event(src.clone(), k, down) {
                        ev.set_flags(CGEventFlags::CGEventFlagNull);
                        ev.post(CGEventTapLocation::HID);
                    }
                }
                continue;
            }
            let mut buf = [0u16; 2];
            let units = c.encode_utf16(&mut buf);
            // CGEvent strings hold up to 20 UTF-16 units.
            if chunk.len() + units.len() > 20 {
                flush(&mut chunk);
            }
            chunk.extend_from_slice(units);
        }
        flush(&mut chunk);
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
        self.flags.remove(
            CGEventFlags::CGEventFlagShift
                | CGEventFlags::CGEventFlagControl
                | CGEventFlags::CGEventFlagAlternate
                | CGEventFlags::CGEventFlagCommand
                | CGEventFlags::CGEventFlagSecondaryFn,
        );
    }
}

/// True if this process may post input events (Accessibility permission).
pub fn accessibility_trusted(prompt: bool) -> bool {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrustedWithOptions(options: *const std::ffi::c_void) -> u8;
    }
    let opts = CFDictionary::from_CFType_pairs(&[(
        CFString::new("AXTrustedCheckOptionPrompt"),
        if prompt { CFBoolean::true_value() } else { CFBoolean::false_value() },
    )]);
    unsafe { AXIsProcessTrustedWithOptions(opts.as_concrete_TypeRef() as _) != 0 }
}
