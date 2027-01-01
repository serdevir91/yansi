//! The screen goes from MediaProjection straight into MediaCodec's input surface in Kotlin, so
//! there are no pictures to hand around here: `Frame` only marks that the capture is running.

use super::{call, Op};
use anyhow::{bail, Result};

pub type DisplayId = u32;

pub struct Display {
    pub id: DisplayId,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy)]
pub struct Frame;

fn screen() -> Option<(u32, u32)> {
    let v = call(Op::Screen, 0, 0, 0.0, 0.0, None);
    (v > 0).then_some(((v >> 32) as u32, v as u32))
}

pub fn list_displays() -> Vec<String> {
    vec!["Screen".into()]
}

pub fn pick_display(_index: usize) -> Display {
    let (width, height) = screen().unwrap_or((1080, 1920));
    Display { id: 0, width, height }
}

/// Always: when the user stops sharing, the whole server stops (and with it the session).
pub fn display_online(_id: DisplayId) -> bool {
    true
}

/// Phones have far more pixels than a viewer window needs: the short side is capped at 1080.
pub fn stream_size(d: &Display, scale: f32) -> (u32, u32) {
    let k = (1080.0 / d.width.min(d.height).max(1) as f32).min(1.0) * scale;
    let even = |v: u32| (((v as f32 * k).round() as u32) & !1).max(2);
    (even(d.width), even(d.height))
}

pub struct Capture;

impl Capture {
    pub fn start<F>(_display: DisplayId, _w: u32, _h: u32, _fps: u32, _show_cursor: bool, on_frame: F) -> Result<Self>
    where
        F: Fn(Frame) + Send + Sync + 'static,
    {
        if screen().is_none() {
            bail!("screen sharing is off");
        }
        // One marker, so server.rs has a "last picture" to ask keyframes of.
        on_frame(Frame);
        Ok(Self)
    }

    pub fn stopped(&self) -> bool {
        false
    }
}
