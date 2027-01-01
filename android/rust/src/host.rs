//! JNI for sharing this phone's screen: Rust runs the server (yansi_host), Kotlin captures,
//! encodes and injects input (`HostBridge.call`).

use crate::{jstr, out};
use jni::objects::{GlobalRef, JByteBuffer, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jint, jlong, jstring, JNI_TRUE};
use jni::{JNIEnv, JavaVM};
use proto::link::PairLink;
use serde_json::json;
use std::sync::{Arc, OnceLock};
use yansi_host::platform::{self, clipboard, encoder};
use yansi_host::state::HostState;

static STATE: OnceLock<Arc<HostState>> = OnceLock::new();

/// Call `Native.hostCall(op, a, b, x, y, s)` from any thread.
fn up(vm: &JavaVM, class: &GlobalRef, op: i32, a: i32, b: i32, x: f32, y: f32, s: Option<&str>) -> jni::errors::Result<i64> {
    let mut env = vm.attach_current_thread_permanently()?;
    let r = env.with_local_frame(8, |env| {
        let js: JObject = match s {
            Some(s) => env.new_string(s)?.into(),
            None => JObject::null(),
        };
        // SAFETY of the cast: the global ref was made from the JClass of Native.
        let class: &JClass = class.as_obj().into();
        env.call_static_method(
            class,
            "hostCall",
            "(IIIFFLjava/lang/String;)J",
            &[JValue::Int(op), JValue::Int(a), JValue::Int(b), JValue::Float(x), JValue::Float(y), JValue::Object(&js)],
        )?
        .j()
    });
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    r
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostInit(mut env: JNIEnv, c: JObject, dir: JString, name: JString) {
    if STATE.get().is_some() {
        return;
    }
    let (dir, name) = (jstr(&mut env, &dir), jstr(&mut env, &name));
    // `Native` is a Kotlin object: its methods get the object, not the class.
    let Ok(class) = env.get_object_class(&c) else { return };
    let (Ok(vm), Ok(class)) = (env.get_java_vm(), env.new_global_ref(class)) else { return };
    let bridge = move |op: platform::Op, a: i32, b: i32, x: f32, y: f32, s: Option<&str>| {
        up(&vm, &class, op as i32, a, b, x, y, s).unwrap_or(0)
    };
    let _ = STATE.set(platform::init(platform::Env { data_dir: dir.into(), name, bridge: Box::new(bridge) }));
}

/// Accept viewers (call once the screen can be captured).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostStart(_e: JNIEnv, _c: JClass) {
    if let Some(s) = STATE.get() {
        platform::start(s.clone());
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostStop(_e: JNIEnv, _c: JClass) {
    if let Some(s) = STATE.get() {
        platform::stop(s);
    }
}

/// 1 = open a pairing window, 0 = close it, 2 = disconnect the viewer.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostAction(_e: JNIEnv, _c: JClass, what: jint) {
    let Some(s) = STATE.get() else { return };
    match what {
        1 => {
            s.start_pairing();
        }
        0 => s.cancel_pairing(),
        2 => s.kick_session(),
        _ => {}
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostRemoveDevice(mut env: JNIEnv, _c: JClass, id: JString) {
    let id = jstr(&mut env, &id);
    if let Some(s) = STATE.get() {
        s.remove_device(&id);
    }
}

/// Everything the sharing screen shows, as JSON.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostStatus(mut env: JNIEnv, _c: JClass) -> jstring {
    let Some(s) = STATE.get() else { return out(&mut env, "{}") };
    let link = s.pair_link();
    let secs = s.pairing.lock().unwrap().as_ref().map(|p| p.remaining().as_secs()).unwrap_or(0);
    let devices: Vec<_> = s.devices.lock().unwrap().iter().map(|d| json!({"id": d.id, "name": d.name, "seen": d.last_seen})).collect();
    let st = s.status.lock().unwrap();
    let v = json!({
        "listening": st.listening.is_some(),
        "error": st.error,
        "online": st.remote.online,
        "viewer": st.session.as_ref().map(|x| x.device.clone()),
        "viewerPath": st.session.as_ref().map(|x| x.peer.clone()),
        "code": link.as_ref().map(|l| l.code.clone()),
        "link": link.as_ref().map(|l| l.encode()),
        "secs": secs,
        "devices": devices,
        "notice": st.notice.as_ref().filter(|n| n.1.elapsed().as_secs() < 8).map(|n| n.0.clone()),
    });
    drop(st);
    out(&mut env, &v.to_string())
}

/// One encoded picture (Annex-B, SPS/PPS in front of keyframes) from `buf[0..size]`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostFrame(
    env: JNIEnv,
    _c: JClass,
    buf: JByteBuffer,
    offset: jint,
    size: jint,
    key: jboolean,
    age_us: jlong,
) {
    let (Ok(p), Ok(cap)) = (env.get_direct_buffer_address(&buf), env.get_direct_buffer_capacity(&buf)) else { return };
    let (off, size) = (offset.max(0) as usize, size.max(0) as usize);
    if size == 0 || off.saturating_add(size) > cap {
        return;
    }
    // SAFETY: a direct buffer that Kotlin holds during this call, range checked above.
    let data = unsafe { std::slice::from_raw_parts(p.add(off), size) }.to_vec();
    encoder::push(data, key == JNI_TRUE, age_us.max(0) as u64);
}

/// Text was copied on this phone while Yansi was open.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_hostClipboard(mut env: JNIEnv, _c: JClass, t: JString) {
    let t = jstr(&mut env, &t);
    if !t.is_empty() {
        clipboard::changed(t);
    }
}

/// QR code of `text`: the side length, then one '0'/'1' per module, row by row ("" = too long).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_erdevirlabs_yansi_Native_qr(mut env: JNIEnv, _c: JClass, text: JString) -> jstring {
    let text = jstr(&mut env, &text);
    let s = qrcodegen::QrCode::encode_text(&text, qrcodegen::QrCodeEcc::Low)
        .map(|q| {
            let n = q.size();
            let bits: String = (0..n * n).map(|i| if q.get_module(i % n, i / n) { '1' } else { '0' }).collect();
            format!("{n}:{bits}")
        })
        .unwrap_or_default();
    out(&mut env, &s)
}

/// A link that lets another device open this phone's screen whenever it is shared.
pub fn offer() -> Option<PairLink> {
    let s = STATE.get()?;
    let mut id = [0u8; 16];
    id.copy_from_slice(&proto::crypto::random_nonce()[..16]);
    Some(PairLink { grant: Some((id, proto::crypto::random_nonce())), ..s.own_link() }).filter(|l| !l.addrs.is_empty() || !l.remote_id.is_empty())
}

/// Half of a remote id, to recognise an installation (zeros = unknown).
fn short_id(remote_id: &str) -> [u8; 16] {
    let mut id = [0u8; 16];
    if let Some(r) = proto::pair::unhex::<32>(remote_id) {
        id.copy_from_slice(&r[..16]);
    }
    id
}

/// What this app sends when it pairs, see `net::pair`.
pub fn install_id() -> [u8; 16] {
    short_id(&yansi_host::remote::own_id().unwrap_or_default())
}

/// The other device stored our offer: accept its key from now on.
pub fn keep_offer(name: &str, remote_id: &str, offer: &PairLink) {
    if let (Some(s), Some((id, key))) = (STATE.get(), offer.grant) {
        s.add_device(name.to_string(), id, key, short_id(remote_id));
    }
}
