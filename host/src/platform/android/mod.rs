//! Android host: runs inside the Yansi app. Kotlin owns MediaProjection, the MediaCodec encoder
//! and the accessibility service; it is reached through one `Bridge` call, and hands encoded
//! pictures back with `encoder::push`.

pub mod capture;
pub mod clipboard;
pub mod encoder;
pub mod input;
pub mod osk;
pub mod sys;

use crate::state::HostState;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

/// What Kotlin is asked to do (`HostBridge.call`, keep the numbers in step).
#[derive(Clone, Copy, Debug)]
#[repr(i32)]
pub enum Op {
    /// Screen size now: width << 32 | height, 0 when not sharing.
    Screen = 1,
    /// Start encoding: a = width, b = height, x = fps, y = kbit/s. 1 = started.
    Start = 2,
    Stop = 3,
    Keyframe = 4,
    /// a = kbit/s.
    Bitrate = 5,
    /// x, y = 0..1.
    Move = 6,
    /// a = button, b = down.
    Button = 7,
    /// a = pixel deltas (else wheel lines), x, y.
    Scroll = 8,
    /// a = macOS key code, b = down.
    Key = 9,
    /// s = text to type.
    Text = 10,
    ReleaseAll = 11,
    /// s = clipboard text from the viewer.
    SetClipboard = 12,
    /// Status, pairing or device list changed.
    Changed = 13,
    /// s = pairing link of a device that lets us view it. 1 = saved.
    Offer = 14,
    /// Show or hide the on-screen keyboard.
    Osk = 15,
    /// a = 1 while a viewer is connected (keep the screen on).
    Awake = 16,
}

pub type Bridge = dyn Fn(Op, i32, i32, f32, f32, Option<&str>) -> i64 + Send + Sync;

pub struct Env {
    pub data_dir: std::path::PathBuf,
    pub name: String,
    pub bridge: Box<Bridge>,
}

static ENV: OnceLock<Env> = OnceLock::new();
static RUNNING: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

pub(crate) fn env() -> &'static Env {
    ENV.get().expect("host init")
}

pub(crate) fn call(op: Op, a: i32, b: i32, x: f32, y: f32, s: Option<&str>) -> i64 {
    (env().bridge)(op, a, b, x, y, s)
}

/// First call wins (the app process may create several activities).
pub fn init(e: Env) -> Arc<HostState> {
    let _ = ENV.set(e);
    static ST: OnceLock<Arc<HostState>> = OnceLock::new();
    ST.get_or_init(|| {
        let st = HostState::load();
        // Known without going online, so an offer made while not sharing carries it.
        st.status.lock().unwrap().remote.id = crate::remote::own_id().ok();
        *st.repaint.lock().unwrap() = Some(Box::new(|| {
            call(Op::Changed, 0, 0, 0.0, 0.0, None);
        }));
        st
    })
    .clone()
}

/// Accept viewers until `stop` (screen sharing on).
pub fn start(state: Arc<HostState>) {
    let mut r = RUNNING.lock().unwrap();
    if let Some(t) = r.take() {
        if !t.is_finished() && !state.stop.load(Ordering::SeqCst) {
            *r = Some(t);
            return;
        }
        let _ = t.join();
    }
    state.stop.store(false, Ordering::SeqCst);
    state.status.lock().unwrap().error = None;
    crate::remote::start(state.clone());
    *r = Some(std::thread::spawn(move || {
        if let Err(e) = crate::server::run(state) {
            crate::state::log(format!("server stopped: {e:#}"));
        }
    }));
}

pub fn stop(state: &HostState) {
    state.cancel_pairing();
    crate::server::stop(state);
}
