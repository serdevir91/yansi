//! Software H.264 encoder (openh264) for hosts without the VideoToolbox path (Windows).
//! Same contract as the macOS encoder: Annex-B output with SPS/PPS on keyframes, no B-frames
//! (openh264 has none), IDR only on request, bitrate changeable while running.

use super::yuv::I420;
use anyhow::{anyhow, Result};
use openh264::encoder::{
    BitRate, Complexity, Encoder as H264, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, QpRange,
    RateControlMode, UsageType, VuiConfig,
};
use openh264::OpenH264API;
use openh264_sys2::{
    SBitrateInfo, ENCODER_OPTION_BITRATE, ENCODER_OPTION_MAX_BITRATE, SPATIAL_LAYER_0, SPATIAL_LAYER_ALL,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

/// One captured picture, already converted to I420. Cheap to clone (shared).
pub type Frame = Arc<I420>;

pub struct EncodedFrame {
    /// Annex-B byte stream (SPS/PPS prepended on keyframes).
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub capture_us: u64,
}

struct Inner {
    enc: H264,
    /// No frame encoded yet: openh264 initialises on the first one (always an IDR).
    fresh: bool,
    /// Bitrate currently applied to the encoder (bps).
    applied_bps: u32,
    /// A requested IDR that has not come out yet (e.g. the frame was skipped).
    want_idr: bool,
}

pub struct Encoder {
    inner: Mutex<Inner>,
    target_bps: AtomicU32,
    tx: Mutex<Sender<EncodedFrame>>,
}

impl Encoder {
    /// `max_qp`: upper bound for the frame QP on the local network (sharper text), `None` over
    /// the internet. Picture size comes from the frames (fixed for the session).
    pub fn new(_width: u32, _height: u32, fps: u32, bitrate_bps: u32, max_qp: Option<i32>, tx: Sender<EncodedFrame>) -> Result<Self> {
        let mut cfg = EncoderConfig::new()
            // Camera mode, not ScreenContentRealTime: screen mode forces scene-change detection
            // on and then inserts IDRs on window switches (see no_keyframe_on_scene_cut), and its
            // rate control held the bitrate worse in tests.
            .usage_type(UsageType::CameraVideoRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(bitrate_bps.min(MAX_BPS)))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            // openh264 only holds the bitrate by skipping frames. Allow that on bandwidth-limited
            // paths (no QP cap = internet); on the local network every frame is encoded. A
            // skipped frame is caught up by the next one or by server.rs's refinement re-encode.
            .skip_frames(max_qp.is_none())
            // IDR only when the client asks (force_intra_frame), never periodically or on
            // scene changes (a window switch would cost a full keyframe each).
            .intra_frame_period(IntraFramePeriod::from_num_frames(0))
            .scene_change_detect(false)
            .complexity(Complexity::Low)
            .vui(VuiConfig::bt709());
        if let Some(qp) = max_qp {
            cfg = cfg.qp(QpRange::new(0, qp.clamp(1, 51) as u8));
        }
        let enc = H264::with_api_config(OpenH264API::from_source(), cfg).map_err(|e| anyhow!("openh264: {e}"))?;
        Ok(Self {
            inner: Mutex::new(Inner { enc, fresh: true, applied_bps: bitrate_bps, want_idr: false }),
            target_bps: AtomicU32::new(bitrate_bps),
            tx: Mutex::new(tx),
        })
    }

    pub fn set_bitrate(&self, bps: u32) {
        // Applied before the next encode (openh264 is not initialised before the first frame).
        self.target_bps.store(bps, Ordering::SeqCst);
    }

    /// Encode synchronously on the calling thread; the result goes to the channel.
    pub fn encode(&self, frame: &Frame, capture_us: u64, keyframe: bool) {
        let mut g = self.inner.lock().unwrap();
        let inner = &mut *g;
        if keyframe {
            inner.want_idr = true;
        }
        if !inner.fresh {
            let bps = self.target_bps.load(Ordering::SeqCst);
            if bps != inner.applied_bps {
                apply_bitrate(&mut inner.enc, inner.applied_bps, bps);
                inner.applied_bps = bps;
            }
            if inner.want_idr {
                inner.enc.force_intra_frame();
            }
        }
        let out = match inner.enc.encode(&**frame) {
            Ok(bs) => {
                let ty = bs.frame_type();
                if matches!(ty, FrameType::Skip | FrameType::Invalid) {
                    None
                } else {
                    Some((bs.to_vec(), ty == FrameType::IDR))
                }
            }
            Err(e) => {
                eprintln!("[openh264] encode failed: {e}");
                None
            }
        };
        let was_fresh = std::mem::replace(&mut inner.fresh, false);
        let Some((data, idr)) = out else { return };
        if data.is_empty() {
            return;
        }
        if idr {
            inner.want_idr = false;
        }
        if was_fresh && inner.applied_bps != self.target_bps.load(Ordering::SeqCst) {
            // A bitrate change arrived before the first frame: apply it for the next one.
            let bps = self.target_bps.load(Ordering::SeqCst);
            apply_bitrate(&mut inner.enc, inner.applied_bps, bps);
            inner.applied_bps = bps;
        }
        drop(g);
        let _ = self.tx.lock().unwrap().send(EncodedFrame { data, keyframe: idr, capture_us });
    }
}

/// openh264 caps at H.264 level 5.2 (288 Mbit/s); stay below it.
const MAX_BPS: u32 = 200_000_000;

/// Change the target bitrate of a running encoder. openh264 checks the target against the
/// layer's max bitrate, so raise the max before the target and lower it after.
fn apply_bitrate(enc: &mut H264, from: u32, to: u32) {
    let bps = to.min(MAX_BPS) as i32;
    let set = |enc: &mut H264, opt, layer| {
        let mut info = SBitrateInfo { iLayer: layer, iBitrate: bps };
        unsafe { enc.raw_api().set_option(opt, (&raw mut info).cast()) }
    };
    let max = |enc: &mut H264| {
        set(enc, ENCODER_OPTION_MAX_BITRATE, SPATIAL_LAYER_0);
        set(enc, ENCODER_OPTION_MAX_BITRATE, SPATIAL_LAYER_ALL);
    };
    if to > from {
        max(enc);
    }
    let rc = set(enc, ENCODER_OPTION_BITRATE, SPATIAL_LAYER_ALL);
    if rc != 0 {
        eprintln!("[openh264] bitrate {bps} rejected ({rc})");
    }
    if to < from {
        max(enc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn nal_types(d: &[u8]) -> Vec<u8> {
        let mut t = Vec::new();
        let mut i = 0;
        while i + 3 < d.len() {
            if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 {
                t.push(d[i + 3] & 0x1f);
                i += 3;
            } else {
                i += 1;
            }
        }
        t
    }

    fn picture(w: usize, h: usize, n: usize) -> Frame {
        let mut p = I420::new(w, h);
        // Moving gradient + a changing block so every frame differs.
        for y in 0..h {
            for x in 0..w {
                p.y[y * w + x] = (16 + ((x + y + n * 3) % 200)) as u8;
            }
        }
        // Fresh noise in a 128x96 block: hard to compress, so the bitrate shows in the size.
        let mut r = (n as u32).wrapping_mul(2654435761) | 1;
        for y in 0..96 {
            for v in p.y[y * w..y * w + 128].iter_mut() {
                r ^= r << 13;
                r ^= r >> 17;
                r ^= r << 5;
                *v = 16 + (r % 220) as u8;
            }
        }
        Arc::new(p)
    }

    #[test]
    fn keyframes_only_on_request() {
        // Local network mode (QP cap): every frame is encoded, none skipped.
        let (tx, rx) = mpsc::channel();
        let enc = Encoder::new(320, 240, 60, 2_000_000, Some(30), tx).unwrap();
        for n in 0..300 {
            enc.encode(&picture(320, 240, n), n as u64, n == 0 || n == 150);
        }
        let frames: Vec<EncodedFrame> = rx.try_iter().collect();
        assert_eq!(frames.len(), 300, "no frame may be skipped");
        let kf: Vec<usize> = frames.iter().enumerate().filter(|(_, f)| f.keyframe).map(|(i, _)| i).collect();
        assert_eq!(kf, vec![0, 150], "IDR only on request");
        for i in [0, 150] {
            let t = nal_types(&frames[i].data);
            // 4-byte start code first, then SPS, PPS, IDR slice.
            assert_eq!(&frames[i].data[..4], &[0, 0, 0, 1]);
            assert!(t.contains(&7) && t.contains(&8) && t.contains(&5), "keyframe NALs {t:?}");
            let p = |x| t.iter().position(|&v| v == x).unwrap();
            assert!(p(7) < p(5) && p(8) < p(5));
        }
        assert!(!nal_types(&frames[1].data).contains(&5));
        assert_eq!(frames[42].capture_us, 42);
    }

    /// Speed check: `cargo test --release -p host -- platform::soft --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_1080p() {
        let (w, h) = (1920usize, 1080usize);
        let mut bgra = vec![0u8; w * h * 4];
        let (tx, _rx) = mpsc::channel();
        let enc = Encoder::new(w as u32, h as u32, 60, 20_000_000, Some(30), tx).unwrap();
        let (mut conv, mut code) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        let n = 120;
        for i in 0..n {
            // Scroll-like change: shift a text-ish pattern every frame.
            for (k, px) in bgra.chunks_exact_mut(4).enumerate() {
                let (x, y) = (k % w, k / w + i * 4);
                let v = if (x / 7 + y / 13) % 3 == 0 { 30 } else { 230 };
                px.copy_from_slice(&[v, v, v, 255]);
            }
            let t = std::time::Instant::now();
            let mut pic = I420::new(w, h);
            super::super::yuv::bgra_to_i420(&bgra, w, h, w * 4, &mut pic);
            conv += t.elapsed();
            let t = std::time::Instant::now();
            enc.encode(&Arc::new(pic), i as u64, i == 0);
            code += t.elapsed();
        }
        eprintln!("1080p: convert {:.1} ms, encode {:.1} ms per frame", conv.as_secs_f64() * 1e3 / n as f64, code.as_secs_f64() * 1e3 / n as f64);
    }

    #[test]
    fn no_keyframe_on_scene_cut() {
        // Window switch: a completely different picture for a while, then back.
        for qp in [Some(30), None] {
            let (tx, rx) = mpsc::channel();
            let enc = Encoder::new(320, 240, 60, 4_000_000, qp, tx).unwrap();
            for n in 0..200 {
                let pic = if (60..120).contains(&n) {
                    let mut p = I420::new(320, 240);
                    for (i, v) in p.y.iter_mut().enumerate() {
                        *v = if (i / 320 / 8 + i % 320 / 8) % 2 == 0 { 235 } else { 16 };
                    }
                    p.u.fill(90);
                    p.v.fill(200);
                    Arc::new(p)
                } else {
                    picture(320, 240, n)
                };
                enc.encode(&pic, n as u64, n == 0);
            }
            let kf: Vec<u64> = rx.try_iter().filter(|f| f.keyframe).map(|f| f.capture_us).collect();
            assert_eq!(kf, vec![0], "unrequested IDR (qp cap {qp:?})");
        }
    }

    #[test]
    fn internet_mode_follows_bitrate() {
        // No QP cap: openh264 may skip frames to hold the rate; a requested IDR still comes out.
        let (tx, rx) = mpsc::channel();
        let enc = Encoder::new(320, 240, 60, 300_000, None, tx).unwrap();
        let mut sizes = vec![0usize; 300];
        let mut idr_after_request = false;
        for n in 0..300 {
            if n == 100 {
                enc.set_bitrate(3_000_000);
            }
            enc.encode(&picture(320, 240, n), n as u64, n == 0 || n == 250);
            for f in rx.try_iter() {
                sizes[f.capture_us as usize] = f.data.len();
                assert!(!f.keyframe || f.capture_us == 0 || f.capture_us >= 250);
                idr_after_request |= f.capture_us >= 250 && f.keyframe;
            }
        }
        let kbps = |r: std::ops::Range<usize>| sizes[r.clone()].iter().sum::<usize>() as f64 * 8.0 * 60.0 / r.len() as f64 / 1000.0;
        let (low, high) = (kbps(30..100), kbps(150..250));
        eprintln!("actual {low:.0} kbps at 300 kbps, {high:.0} kbps at 3 Mbps");
        assert!(low < 600.0, "rate not held: {low:.0} kbps");
        assert!(high > low * 3.0, "bitrate change had no effect: {low:.0} vs {high:.0}");
        assert!(idr_after_request, "requested keyframe never came out");
    }
}
