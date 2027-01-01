//! JNI bridge for the Android client (Kotlin class com.erdevirlabs.yansi.Native).
//! Video frames are handed to Kotlin as Annex-B H.264 for MediaCodec. `host.rs` is the other
//! direction: this phone's own screen.

mod host;

use clientcore::net::{self, Conn, Options, Target};
use jni::objects::{JByteBuffer, JClass, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring, JNI_TRUE};
use jni::JNIEnv;
use proto::fec::Frame;
use proto::link::{self, PairLink};
use proto::msg::Msg;
use serde_json::json;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Session {
    conn: Conn,
    frames: Mutex<Receiver<Frame>>,
    host_msgs: Mutex<Receiver<Msg>>,
    last: Mutex<Option<Frame>>,
    last_flags: Mutex<i32>,
}

static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

fn set_error(e: impl std::fmt::Display) {
    *LAST_ERROR.lock().unwrap() = e.to_string();
}

fn jstr(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|s| s.into()).unwrap_or_default()
}

fn out(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Borrow the session behind a handle without taking ownership.
fn session(h: jlong) -> Option<Arc<Session>> {
    if h == 0 {
        return None;
    }
    let p = h as *const Session;
    unsafe {
        Arc::increment_strong_count(p);
        Some(Arc::from_raw(p))
    }
}

fn send(h: jlong, m: Msg) {
    if let Some(s) = session(h) {
        let _ = s.conn.ctrl.send(m);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_lastError(mut env: JNIEnv, _c: JClass) -> jstring {
    let e = LAST_ERROR.lock().unwrap().clone();
    out(&mut env, &e)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_discover(mut env: JNIEnv, _c: JClass, wait_ms: jint) -> jstring {
    let mut found = clientcore::discover(proto::DEFAULT_PORT, Duration::from_millis(wait_ms.max(200) as u64));
    // While sharing, this phone answers its own search.
    let own = yansi_host::state::lan_ips();
    found.retain(|(a, _)| !own.iter().any(|ip| a.ip() == *ip));
    let v: Vec<_> = found.iter().map(|(a, n)| json!({"addr": a.to_string(), "name": n})).collect();
    out(&mut env, &serde_json::Value::Array(v).to_string())
}

/// Pair with `target`: an address or Remote ID plus the 6-digit `code`, or a whole pairing link
/// (then `code` is ignored). `offer` = the other side may open this phone's screen later.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_pair(
    mut env: JNIEnv,
    _c: JClass,
    target: JString,
    code: JString,
    name: JString,
    relay: JString,
    offer: jboolean,
) -> jstring {
    let (target, code, name, relay) = (jstr(&mut env, &target), jstr(&mut env, &code), jstr(&mut env, &name), jstr(&mut env, &relay));
    let r = pair(&target, &code, &name, &relay, offer == JNI_TRUE).unwrap_or_else(|e| json!({"error": format!("{e:#}")}));
    out(&mut env, &r.to_string())
}

fn pair(target: &str, code: &str, name: &str, relay: &str, offer: bool) -> anyhow::Result<serde_json::Value> {
    let offer = if offer { host::offer() } else { None };
    let install = host::install_id();
    let (done, first_addr, rid) = if link::is_link(target) {
        let l = PairLink::parse(target)?;
        let d = net::pair_link(&l, relay, name, &install, offer.as_ref())?;
        (d, l.addrs.first().cloned().unwrap_or_default(), l.remote_id)
    } else {
        let rid = if clientcore::remote::is_remote_id(target) { target.trim().to_lowercase() } else { String::new() };
        let d = net::pair(&Target { lan: target, remote_id: "", relay }, code, name, &install, offer.as_ref())?;
        (d, String::new(), rid)
    };
    if let (true, Some(o)) = (done.offer_kept, &offer) {
        host::keep_offer(&done.paired.host_name, &rid, o);
    }
    Ok(json!({
        "name": done.paired.host_name,
        "addr": done.addr.map(|a| a.to_string()).unwrap_or(first_addr),
        "remoteId": rid,
        "deviceId": proto::pair::hex(&done.paired.device_id),
        "key": proto::pair::hex(&done.paired.key),
        "both": done.offer_kept,
    }))
}

/// What a pairing link says: {name, addr, remoteId}, for an offer also {deviceId, key}; or {error}.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_readLink(mut env: JNIEnv, _c: JClass, text: JString) -> jstring {
    let text = jstr(&mut env, &text);
    let v = match PairLink::parse(&text) {
        Ok(l) => {
            let mut v = json!({"name": l.name, "addr": l.addrs.first().cloned().unwrap_or_default(), "remoteId": l.remote_id});
            if let Some((id, key)) = l.grant {
                v["deviceId"] = proto::pair::hex(&id).into();
                v["key"] = proto::pair::hex(&key).into();
            }
            v
        }
        Err(e) => json!({"error": format!("{e:#}")}),
    };
    out(&mut env, &v.to_string())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_connect(
    mut env: JNIEnv,
    _c: JClass,
    addr: JString,
    remote_id: JString,
    relay: JString,
    key: JString,
    device_id: JString,
    kbps: jint,
    remote_kbps: jint,
    fps: jint,
    fec: jint,
) -> jlong {
    let (addr, key, dev) = (jstr(&mut env, &addr), jstr(&mut env, &key), jstr(&mut env, &device_id));
    let (rid, relay) = (jstr(&mut env, &remote_id), jstr(&mut env, &relay));
    let (Some(key), Some(dev)) = (proto::pair::unhex::<32>(&key), proto::pair::unhex::<16>(&dev)) else {
        set_error("broken saved key, pair again");
        return 0;
    };
    let opts = Options {
        bitrate_kbps: kbps.max(1000) as u32,
        fps: fps.clamp(15, 240) as u16,
        fec_pct: fec.clamp(0, 100) as u8,
        view_only: false,
        drop_pct: 0,
        remote_kbps: remote_kbps.max(300) as u32,
        relay: relay.clone(),
    };
    match net::connect(&Target { lan: &addr, remote_id: &rid, relay: &relay }, &key, &dev, &opts) {
        Ok(mut conn) => {
            let frames = std::mem::replace(&mut conn.frames, std::sync::mpsc::channel().1);
            let host_msgs = std::mem::replace(&mut conn.host_msgs, std::sync::mpsc::channel().1);
            let s = Arc::new(Session {
                conn,
                frames: Mutex::new(frames),
                host_msgs: Mutex::new(host_msgs),
                last: Mutex::new(None),
                last_flags: Mutex::new(0),
            });
            Arc::into_raw(s) as jlong
        }
        Err(e) => {
            set_error(format!("{e:#}"));
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_width(_e: JNIEnv, _c: JClass, h: jlong) -> jint {
    session(h).map(|s| s.conn.width as jint).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_height(_e: JNIEnv, _c: JClass, h: jlong) -> jint {
    session(h).map(|s| s.conn.height as jint).unwrap_or(0)
}

/// Copies the next frame into `buf` (direct ByteBuffer). Returns its size, -1 when the
/// connection is closed, -2 on timeout, or -(needed size) - 16 if `buf` is too small
/// (the frame is kept for the next call).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_nextFrame(
    env: JNIEnv,
    _c: JClass,
    h: jlong,
    buf: JByteBuffer,
    timeout_ms: jint,
) -> jint {
    let Some(s) = session(h) else { return -1 };
    let mut last = s.last.lock().unwrap();
    let frame = match last.take() {
        Some(f) => f,
        None => match s.frames.lock().unwrap().recv_timeout(Duration::from_millis(timeout_ms.max(1) as u64)) {
            Ok(f) => f,
            Err(RecvTimeoutError::Timeout) => {
                return if s.conn.stats.closed.load(std::sync::atomic::Ordering::SeqCst) { -1 } else { -2 };
            }
            Err(RecvTimeoutError::Disconnected) => return -1,
        },
    };
    let (Ok(ptr), Ok(cap)) = (env.get_direct_buffer_address(&buf), env.get_direct_buffer_capacity(&buf)) else {
        return -1;
    };
    if frame.data.len() > cap {
        let need = frame.data.len() as jint;
        *last = Some(frame);
        return -need - 16;
    }
    unsafe { std::ptr::copy_nonoverlapping(frame.data.as_ptr(), ptr, frame.data.len()) };
    *s.last_flags.lock().unwrap() = frame.keyframe as i32;
    frame.data.len() as jint
}

/// Flags of the frame returned last: bit 0 = keyframe.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_frameFlags(_e: JNIEnv, _c: JClass, h: jlong) -> jint {
    session(h).map(|s| *s.last_flags.lock().unwrap()).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_mouseMove(_e: JNIEnv, _c: JClass, h: jlong, x: jfloat, y: jfloat) {
    send(h, Msg::MouseMove { x, y });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_mouseButton(_e: JNIEnv, _c: JClass, h: jlong, b: jint, down: jboolean) {
    send(h, Msg::MouseButton { button: b as u8, down: down == JNI_TRUE });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_scroll(
    _e: JNIEnv,
    _c: JClass,
    h: jlong,
    dx: jfloat,
    dy: jfloat,
    pixels: jboolean,
) {
    send(h, Msg::Scroll { dx, dy, pixels: pixels == JNI_TRUE });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_key(_e: JNIEnv, _c: JClass, h: jlong, code: jint, down: jboolean) {
    send(h, Msg::Key { keycode: code as u16, down: down == JNI_TRUE });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_text(mut env: JNIEnv, _c: JClass, h: jlong, t: JString) {
    let text = jstr(&mut env, &t);
    if !text.is_empty() {
        send(h, Msg::Text { text });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_clipboard(mut env: JNIEnv, _c: JClass, h: jlong, t: JString) {
    let text = jstr(&mut env, &t);
    if !text.is_empty() && text.len() <= proto::msg::MAX_CLIPBOARD {
        send(h, Msg::Clipboard { text });
    }
}

/// Latest clipboard text the Mac sent since the last call, or null.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_pollClipboard(mut env: JNIEnv, _c: JClass, h: jlong) -> jstring {
    let Some(s) = session(h) else { return std::ptr::null_mut() };
    let mut latest = None;
    while let Ok(m) = s.host_msgs.lock().unwrap().try_recv() {
        if let Msg::Clipboard { text } = m {
            latest = Some(text);
        }
    }
    match latest {
        Some(t) => out(&mut env, &t),
        None => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_requestKeyframe(_e: JNIEnv, _c: JClass, h: jlong) {
    send(h, Msg::RequestKeyframe);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_setBitrate(_e: JNIEnv, _c: JClass, h: jlong, kbps: jint) {
    send(h, Msg::SetBitrate { kbps: kbps.max(1000) as u32 });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_releaseAll(_e: JNIEnv, _c: JClass, h: jlong) {
    send(h, Msg::ReleaseAll);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_stats(mut env: JNIEnv, _c: JClass, h: jlong) -> jstring {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(s) = session(h) else { return out(&mut env, "{}") };
    let st = &s.conn.stats;
    let v = json!({
        "rxBytes": st.rx_bytes.load(Relaxed),
        "frames": st.frames_rx.load(Relaxed),
        "lost": st.frames_lost.load(Relaxed),
        "fec": st.fec_recovered.load(Relaxed),
        "rttUs": st.rtt_us.load(Relaxed),
        "closed": st.closed.load(Relaxed),
        "kbps": st.bitrate_kbps.load(Relaxed),
        "path": s.conn.path(),
        "pathLabel": s.conn.path_label(),
        "android": s.conn.android.load(Relaxed),
        "remoteId": s.conn.remote_id.lock().unwrap().clone().unwrap_or_default(),
    });
    out(&mut env, &v.to_string())
}

/// Ends the session and frees the handle. Call once, after the decoder thread stopped.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_close(_e: JNIEnv, _c: JClass, h: jlong) {
    if h == 0 {
        return;
    }
    let s = unsafe { Arc::from_raw(h as *const Session) };
    s.conn.close();
}
