//! Forwards input to the accessibility service (`ControlService.kt`), which turns mouse drags
//! into touch gestures and keys into system actions or text editing.

use super::capture::DisplayId;
use super::{call, Op};

pub struct Injector;

impl Injector {
    pub fn new(_display: DisplayId) -> Self {
        Self
    }
    pub fn mouse_move(&mut self, nx: f32, ny: f32) {
        call(Op::Move, 0, 0, nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0), None);
    }
    pub fn mouse_button(&mut self, button: u8, down: bool) {
        call(Op::Button, button as i32, down as i32, 0.0, 0.0, None);
    }
    pub fn scroll(&mut self, dx: f32, dy: f32, pixels: bool) {
        call(Op::Scroll, pixels as i32, 0, dx, dy, None);
    }
    pub fn key(&mut self, keycode: u16, down: bool) {
        call(Op::Key, keycode as i32, down as i32, 0.0, 0.0, None);
    }
    pub fn type_text(&mut self, text: &str) {
        call(Op::Text, 0, 0, 0.0, 0.0, Some(text));
    }
    pub fn release_all(&mut self) {
        call(Op::ReleaseAll, 0, 0, 0.0, 0.0, None);
    }
}
