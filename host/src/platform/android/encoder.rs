//! MediaCodec H.264 encoder, run by Kotlin (`ScreenEncoder.kt`). Pictures arrive via `push`.

use super::capture::Frame;
use super::{call, Op};
use anyhow::{bail, Result};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

pub struct EncodedFrame {
    /// Annex-B byte stream (SPS/PPS prepended on keyframes).
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub capture_us: u64,
}

/// Where pictures of the running session go, and which encoder set it.
static OUT: Mutex<Option<(u64, Sender<EncodedFrame>)>> = Mutex::new(None);
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// One encoded picture from Kotlin; `age_us` = time since it was on the screen.
pub fn push(data: Vec<u8>, keyframe: bool, age_us: u64) {
    if let Some((_, tx)) = OUT.lock().unwrap().as_ref() {
        let _ = tx.send(EncodedFrame { data, keyframe, capture_us: proto::now_us().saturating_sub(age_us) });
    }
}

pub struct Encoder(u64);

impl Encoder {
    pub fn new(width: u32, height: u32, fps: u32, bitrate_bps: u32, _max_qp: Option<i32>, tx: Sender<EncodedFrame>) -> Result<Self> {
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *OUT.lock().unwrap() = Some((id, tx));
        // From here on Drop cleans up.
        let me = Self(id);
        if call(Op::Start, width as i32, height as i32, fps as f32, (bitrate_bps / 1000) as f32, None) != 1 {
            bail!("the screen encoder did not start (is screen sharing on?)");
        }
        Ok(me)
    }

    pub fn set_bitrate(&self, bps: u32) {
        call(Op::Bitrate, (bps / 1000) as i32, 0, 0.0, 0.0, None);
    }

    /// The surface feeds the encoder by itself; only keyframes have to be asked for.
    pub fn encode(&self, _f: &Frame, _capture_us: u64, keyframe: bool) {
        if keyframe {
            call(Op::Keyframe, 0, 0, 0.0, 0.0, None);
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // A newer session may have taken over already: leave its encoder alone.
        let mut g = OUT.lock().unwrap();
        if g.as_ref().is_some_and(|(id, _)| *id == self.0) {
            *g = None;
            drop(g);
            call(Op::Stop, 0, 0, 0.0, 0.0, None);
        }
    }
}
