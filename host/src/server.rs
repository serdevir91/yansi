//! Network side of the host: TCP control/pairing, UDP video, capture -> encode -> send.

use crate::state::{log, HostState, SessionInfo};
use crate::platform::{capture, clipboard, encoder, input, osk, sys};
use anyhow::{bail, Result};
use chacha20poly1305::ChaCha20Poly1305;
use proto::crypto::{self, SealedReader, SealedWriter, SessionKeys, CH_UDP, MODE_PAIR};
use proto::fec::{self, RsCache, CLEAR_HDR, DISCOVER_LEN, KIND_ANNOUNCE, KIND_DISCOVER, KIND_PUNCH, KIND_VIDEO};
use proto::msg::Msg;
use proto::pair;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// UDP-side view of the active session.
struct UdpSession {
    id: u32,
    c2h: ChaCha20Poly1305,
    addr: Option<SocketAddr>,
    last_counter: Option<u64>,
    keyframe: Arc<AtomicBool>,
}

struct Shared {
    udp: UdpSocket,
    udp_session: Mutex<Option<UdpSession>>,
    active: Mutex<Option<(u32, TcpStream)>>,
    next_id: AtomicU32,
    /// Connections that have not authenticated yet.
    pending: AtomicUsize,
    port: u16,
    state: Arc<HostState>,
}

pub fn run(state: Arc<HostState>) -> Result<()> {
    let set = state.settings.lock().unwrap().clone();
    let addr = format!("{}:{}", set.bind, set.port);
    let bind = || TcpListener::bind(&addr).and_then(|l| UdpSocket::bind(&addr).map(|u| (l, u)));
    let mut bound = bind();
    // Sharing switched off and on again: the old session may hold the port for a moment.
    for _ in 0..if cfg!(target_os = "android") { 15 } else { 0 } {
        if bound.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
        bound = bind();
    }
    let (listener, udp) = match bound {
        Ok(x) => x,
        Err(e) => {
            let msg = format!("cannot listen on {addr}: {e}");
            state.status.lock().unwrap().error = Some(msg.clone());
            state.notify();
            bail!(msg);
        }
    };
    sys::set_socket_buffers(&udp);
    state.status.lock().unwrap().listening = Some(addr.clone());
    state.notify();
    log(format!("listening on {addr}"));

    let shared = Arc::new(Shared {
        udp,
        udp_session: Mutex::new(None),
        active: Mutex::new(None),
        next_id: AtomicU32::new(1),
        pending: AtomicUsize::new(0),
        port: set.port,
        state: state.clone(),
    });
    {
        let sh = shared.clone();
        *state.kick.lock().unwrap() = Some(Box::new(move || {
            if let Some((_, s)) = sh.active.lock().unwrap().as_ref() {
                let _ = s.shutdown(Shutdown::Both);
            }
        }));
    }
    let rx = {
        let sh = shared.clone();
        let _ = sh.udp.set_read_timeout(Some(Duration::from_millis(500)));
        std::thread::spawn(move || udp_rx(sh))
    };

    for conn in listener.incoming() {
        // `stop` sets the flag and then connects once to wake this loop.
        if state.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(conn) = conn else { continue };
        // Bound unauthenticated connections so nobody can exhaust threads.
        if shared.pending.load(Ordering::SeqCst) >= MAX_PENDING {
            drop(conn);
            continue;
        }
        shared.pending.fetch_add(1, Ordering::SeqCst);
        let sh = shared.clone();
        std::thread::spawn(move || {
            let peer = conn.peer_addr().ok();
            if let Err(e) = session(sh, conn) {
                log(format!("connection {peer:?} ended: {e:#}"));
            }
        });
    }
    state.kick_session();
    *state.kick.lock().unwrap() = None;
    let _ = rx.join();
    state.status.lock().unwrap().listening = None;
    state.notify();
    log("stopped listening");
    Ok(())
}

/// End `run` (and remote access) from another thread.
pub fn stop(state: &HostState) {
    state.stop.store(true, Ordering::SeqCst);
    let port = state.settings.lock().unwrap().port;
    let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(500));
}

/// H.264 QP ceiling on the local network: text stays crisp after scrolling or window moves.
const MAX_QP_LAN: i32 = 30;

fn udp_rx(sh: Arc<Shared>) {
    let mut buf = [0u8; 2048];
    let mut name = sh.state.host_name.clone().into_bytes();
    name.truncate(DISCOVER_LEN - 5);
    let mut announce = vec![KIND_ANNOUNCE];
    announce.extend_from_slice(proto::MAGIC);
    announce.extend_from_slice(&name);
    let mut window = (Instant::now(), 0u32);
    while !sh.state.stop.load(Ordering::SeqCst) {
        let Ok((n, src)) = sh.udp.recv_from(&mut buf) else { continue };
        if n >= DISCOVER_LEN && buf[0] == KIND_DISCOVER && &buf[1..5] == proto::MAGIC {
            if !sh.state.settings.lock().unwrap().discovery {
                continue;
            }
            // At most 20 answers per second.
            if window.0.elapsed() > Duration::from_secs(1) {
                window = (Instant::now(), 0);
            }
            window.1 += 1;
            if window.1 <= 20 {
                let _ = sh.udp.send_to(&announce, src);
            }
            continue;
        }
        if n < CLEAR_HDR + crypto::TAG_LEN || buf[0] != KIND_PUNCH {
            continue;
        }
        let counter = u64::from_le_bytes(buf[1..9].try_into().unwrap());
        let mut guard = sh.udp_session.lock().unwrap();
        let Some(s) = guard.as_mut() else { continue };
        if s.last_counter.is_some_and(|c| counter <= c) {
            continue; // replay
        }
        let Ok(pt) = crypto::open(&s.c2h, CH_UDP, counter, &buf[..CLEAR_HDR], &buf[CLEAR_HDR..n]) else { continue };
        if pt.len() < 4 || u32::from_le_bytes(pt[..4].try_into().unwrap()) != s.id {
            continue;
        }
        s.last_counter = Some(counter);
        if s.addr != Some(src) {
            log(format!("video -> {src}"));
            s.addr = Some(src);
            s.keyframe.store(true, Ordering::SeqCst);
        }
    }
}

const MAX_PENDING: usize = 4;

/// Decrements the pending-handshake counter once, on auth or on early exit.
struct PendingGuard<'a>(Option<&'a AtomicUsize>);
impl PendingGuard<'_> {
    fn release(&mut self) {
        if let Some(c) = self.0.take() {
            c.fetch_sub(1, Ordering::SeqCst);
        }
    }
}
impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

fn session(sh: Arc<Shared>, mut stream: TcpStream) -> Result<()> {
    let mut pending = PendingGuard(Some(&sh.pending));
    let peer = stream.peer_addr()?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let hs = crypto::host_handshake(&mut stream)?;
    if hs.mode == MODE_PAIR {
        return pair_session(&sh, stream, peer, hs.device_id);
    }
    let Some((psk, device_name)) = sh.state.key_for(&hs.device_id) else {
        log(format!("rejected {peer}: unknown device"));
        std::thread::sleep(Duration::from_secs(1));
        bail!("unknown device");
    };
    let keys = SessionKeys::derive(&psk, &hs.client_nonce, &hs.host_nonce);
    let mut reader = SealedReader::new(stream.try_clone()?, keys.client_to_host.clone());
    let hello = match reader.recv().and_then(|b| Msg::decode(&b)) {
        Ok(m @ Msg::Hello { .. }) => m,
        _ => {
            log(format!("rejected {peer}: wrong key for {device_name}"));
            std::thread::sleep(Duration::from_secs(1));
            bail!("auth failed");
        }
    };
    let Msg::Hello { bitrate_kbps, fps, fec_pct, view_only, shard } = hello else { unreachable!() };
    let shard = fec::shard_size(shard);
    // Sessions bridged from the internet (see remote.rs) arrive from loopback.
    let remote = crate::remote::label_for(peer);
    pending.release();
    let fps = fps.clamp(10, 240) as u32;
    let bitrate_kbps = bitrate_kbps.clamp(300, 500_000);
    let fec_pct = fec_pct.min(100);
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let writer = Arc::new(Mutex::new(SealedWriter::new(stream.try_clone()?, keys.host_to_client.clone())));

    // Take over from any previous client.
    let id = sh.next_id.fetch_add(1, Ordering::SeqCst);
    if let Some((old, s)) = sh.active.lock().unwrap().replace((id, stream.try_clone()?)) {
        log(format!("session {old} replaced"));
        let _ = s.shutdown(Shutdown::Both);
    }
    let keyframe = Arc::new(AtomicBool::new(true));
    *sh.udp_session.lock().unwrap() = Some(UdpSession {
        id,
        c2h: keys.client_to_host.clone(),
        addr: None,
        last_counter: None,
        keyframe: keyframe.clone(),
    });

    let set = sh.state.settings.lock().unwrap().clone();
    let disp = capture::pick_display(set.display);
    let display_id = disp.id;
    let (width, height) = capture::stream_size(&disp, set.scale.clamp(0.25, 1.0));
    log(format!(
        "session {id} {device_name} from {peer}: {width}x{height}@{fps} {:.1} Mbps fec {fec_pct}%{}",
        bitrate_kbps as f32 / 1000.0,
        if view_only { " view-only" } else { "" }
    ));
    writer.lock().unwrap().send(&Msg::Welcome { width: width as u16, height: height as u16, udp_port: sh.port, session: id }.encode())?;
    // Tell the client how to reach this Mac from anywhere.
    let remote_id = sh.state.status.lock().unwrap().remote.id.clone();
    if set.remote_access {
        if let Some(rid) = remote_id {
            writer.lock().unwrap().send(&Msg::RemoteInfo { id: rid }.encode())?;
        }
    }

    if cfg!(target_os = "android") {
        writer.lock().unwrap().send(&Msg::RemoteInfo { id: proto::msg::INFO_ANDROID.into() }.encode())?;
    }

    sh.state.touch_device(&hs.device_id);
    sh.state.status.lock().unwrap().session = Some(SessionInfo {
        id,
        device: device_name.clone(),
        peer: remote.clone().unwrap_or_else(|| peer.ip().to_string()),
        width,
        height,
        fps,
        since: Instant::now(),
    });
    sh.state.notify();
    let _awake = sys::SessionAwake::start();
    // Internet paths: pace close to the bitrate instead of LAN line rate.
    let pace_mbps = if remote.is_some() && set.pace_mbps == 0 { (bitrate_kbps / 1000 * 2).max(8) } else { set.pace_mbps };
    let opts = StreamOpts { display_id, width, height, fps, bitrate_kbps, fec_pct, view_only, show_cursor: set.show_cursor, pace_mbps, shard, internet: remote.is_some() };
    let result = stream_session(&sh, id, &mut reader, &writer, opts, keyframe, keys.host_to_client.clone());
    {
        let mut st = sh.state.status.lock().unwrap();
        if st.session.as_ref().is_some_and(|s| s.id == id) {
            st.session = None;
            st.stats.clear();
        }
    }
    sh.state.notify();

    // Cleanup if we are still the active session.
    let mut act = sh.active.lock().unwrap();
    if act.as_ref().is_some_and(|(a, _)| *a == id) {
        *act = None;
        let mut u = sh.udp_session.lock().unwrap();
        if u.as_ref().is_some_and(|u| u.id == id) {
            *u = None;
        }
    }
    log(format!("session {id} closed"));
    result
}

struct StreamOpts {
    display_id: capture::DisplayId,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    fec_pct: u8,
    view_only: bool,
    show_cursor: bool,
    pace_mbps: u32,
    shard: usize,
    /// Session came over the internet (remote.rs bridge).
    internet: bool,
}

fn pair_session(sh: &Arc<Shared>, mut stream: TcpStream, peer: SocketAddr, install: [u8; 16]) -> Result<()> {
    let Some(code) = sh.state.active_code() else {
        log(format!("pairing attempt from {peer} while pairing is off"));
        std::thread::sleep(Duration::from_secs(1));
        bail!("pairing is not open");
    };
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    match pair::host_pair(&mut stream, &code, &sh.state.host_name)? {
        pair::HostPairResult::Paired { name, device_id, key, aead } => {
            sh.state.add_device(name.clone(), device_id, key, install);
            sh.state.cancel_pairing();
            sh.state.set_notice(format!("Paired with {name}"));
            log(format!("paired new device {name} from {peer}"));
            // A phone that scanned our code may let us open its screen too.
            stream.set_read_timeout(Some(Duration::from_secs(3)))?;
            if let Some(offer) = pair::host_offer(&mut stream, &aead) {
                let kept = sys::save_offer(&offer);
                pair::host_offer_ack(&mut stream, kept);
                if kept {
                    sh.state.set_notice(format!("Paired with {name}. You can also open its screen in Yansi while it is sharing."));
                    log(format!("{name} can be viewed from here too"));
                }
            }
        }
        pair::HostPairResult::WrongCode => {
            log(format!("wrong pairing code from {peer}"));
            sh.state.pairing_failed();
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    Ok(())
}

fn stream_session(
    sh: &Arc<Shared>,
    id: u32,
    reader: &mut SealedReader,
    writer: &Arc<Mutex<SealedWriter>>,
    o: StreamOpts,
    keyframe: Arc<AtomicBool>,
    h2c: ChaCha20Poly1305,
) -> Result<()> {
    let StreamOpts { display_id, width, height, fps, bitrate_kbps, fec_pct, view_only, show_cursor, pace_mbps, shard, internet } = o;
    let (tx, rx) = mpsc::channel::<encoder::EncodedFrame>();
    // QP cap only where bandwidth is plentiful (local network); internet paths adapt instead.
    let max_qp = if !internet { Some(MAX_QP_LAN) } else { None };
    let encoder = Arc::new(encoder::Encoder::new(width, height, fps, bitrate_kbps * 1000, max_qp, tx)?);
    let stop = Arc::new(AtomicBool::new(false));
    let bitrate = Arc::new(AtomicU32::new(bitrate_kbps));

    // Sender: packetise, seal, pace.
    let sender = {
        let sh = sh.clone();
        let bitrate = bitrate.clone();
        let cipher = h2c.clone();
        std::thread::spawn(move || send_loop(sh, id, rx, cipher, fec_pct, bitrate, pace_mbps, shard))
    };

    // Last captured picture, re-encoded by the pump below.
    let last_pb: Arc<Mutex<Option<capture::Frame>>> = Arc::new(Mutex::new(None));
    let last_encode = Arc::new(Mutex::new(Instant::now()));
    let refine = Arc::new(AtomicU32::new(0));
    // Static parts of the screen keep the quality of the frame they last changed in. While
    // something keeps moving (clock, cursor, video), re-encode the current picture now and then
    // so those parts sharpen too. Less often over the internet to save bandwidth.
    let refresh_every = if !internet { Duration::from_millis(1000) } else { Duration::from_millis(4000) };

    let on_frame: Arc<dyn Fn(capture::Frame) + Send + Sync> = {
        let enc = encoder.clone();
        let kf = keyframe.clone();
        let last_pb = last_pb.clone();
        let last_encode = last_encode.clone();
        let refine = refine.clone();
        Arc::new(move |frame| {
            // Encode and remember the buffer under one lock, with the timestamp taken inside it:
            // the pump below re-encodes `last_pb`, and without this it could encode the previous
            // picture after this newer one (text jumping back and forth while scrolling).
            let mut guard = last_pb.lock().unwrap();
            let force = kf.swap(false, Ordering::SeqCst);
            enc.encode(&frame, proto::now_us(), force);
            *guard = Some(frame);
            drop(guard);
            *last_encode.lock().unwrap() = Instant::now();
            refine.store(0, Ordering::SeqCst);
        })
    };
    let start_capture = {
        let on_frame = on_frame.clone();
        move |display: capture::DisplayId| {
            let f = on_frame.clone();
            capture::Capture::start(display, width, height, fps, show_cursor, move |frame| f(frame))
        }
    };
    let first = start_capture(display_id)?;
    drop(on_frame);
    // Display the session shows now; changes when the capture is restarted on a new display.
    let cur_display = Arc::new(Mutex::new(display_id));

    // Watchdog: ScreenCaptureKit stops the stream for good when the display goes away (virtual
    // display tools recreating their screens, a monitor plugged into a headless Mac). Pick the
    // display again by its settings index and restart at the same size, so the session and the
    // encoder stay valid and the client only sees a keyframe.
    let watchdog = {
        let stop = stop.clone();
        let kf = keyframe.clone();
        let state = sh.state.clone();
        let cur_display = cur_display.clone();
        std::thread::spawn(move || {
            let mut cap = Some(first);
            let mut display = display_id;
            let mut lost_at: Option<Instant> = None;
            let mut fails = 0u32;
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(250));
                let lost = cap.as_ref().is_none_or(|c| c.stopped()) || !capture::display_online(display);
                if !lost {
                    continue;
                }
                if cap.take().is_some() {
                    log(format!("session {id}: screen capture lost (display changed), restarting"));
                    lost_at = Some(Instant::now());
                    fails = 0;
                }
                // Let the display list settle before picking again.
                if lost_at.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
                    continue;
                }
                let index = state.settings.lock().unwrap().display;
                let disp = capture::pick_display(index);
                match start_capture(disp.id) {
                    Ok(c) => {
                        cap = Some(c);
                        display = disp.id;
                        *cur_display.lock().unwrap() = disp.id;
                        kf.store(true, Ordering::SeqCst);
                        log(format!("session {id}: screen capture restarted"));
                    }
                    Err(e) => {
                        if fails % 20 == 0 {
                            log(format!("session {id}: screen capture restart failed: {e:#}"));
                        }
                        fails += 1;
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
            // Dropping the capture stops it and releases its encoder handle.
            drop(cap);
        })
    };

    // Pump: keyframes and quality refinement while the screen is static.
    let pump = {
        let enc = encoder.clone();
        let kf = keyframe.clone();
        let stop = stop.clone();
        let last_pb = last_pb.clone();
        let last_encode = last_encode.clone();
        let refine = refine.clone();
        std::thread::spawn(move || {
            let mut last_refresh = Instant::now();
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
                let idle = last_encode.lock().unwrap().elapsed();
                let want_kf = kf.load(Ordering::SeqCst) && idle > Duration::from_millis(30);
                let want_refine = idle > Duration::from_millis(150) && refine.load(Ordering::SeqCst) < 2;
                // Between two captured frames (idle > 12 ms), not right after one.
                let want_refresh = last_refresh.elapsed() >= refresh_every && idle > Duration::from_millis(12);
                if !(want_kf || want_refine || want_refresh) {
                    continue;
                }
                let guard = last_pb.lock().unwrap();
                let Some(pb) = guard.as_ref() else { continue };
                // A frame may have been captured while we waited for the lock.
                if last_encode.lock().unwrap().elapsed() < Duration::from_millis(12) {
                    continue;
                }
                let force = want_kf && kf.swap(false, Ordering::SeqCst);
                enc.encode(pb, proto::now_us(), force);
                drop(guard);
                last_refresh = Instant::now();
                if !force {
                    refine.fetch_add(1, Ordering::SeqCst);
                }
                *last_encode.lock().unwrap() = Instant::now();
            }
        })
    };

    // Clipboard: Mac -> client when it changes here; client -> Mac below.
    let last_clip: Arc<Mutex<(i64, String)>> = Arc::new(Mutex::new((clipboard::change_count(), String::new())));
    let clip_thread = {
        let stop = stop.clone();
        let writer = writer.clone();
        let last_clip = last_clip.clone();
        let state = sh.state.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(300));
                if !state.settings.lock().unwrap().clipboard {
                    continue;
                }
                let cc = clipboard::change_count();
                let mut lc = last_clip.lock().unwrap();
                if cc == lc.0 {
                    continue;
                }
                lc.0 = cc;
                let Some(text) = clipboard::get_text() else { continue };
                if text == lc.1 || text.len() > proto::msg::MAX_CLIPBOARD {
                    continue;
                }
                lc.1 = text.clone();
                drop(lc);
                if writer.lock().unwrap().send(&Msg::Clipboard { text }.encode()).is_err() {
                    break;
                }
            }
        })
    };

    let mut inj_display = display_id;
    let mut inj = input::Injector::new(display_id);
    let res: Result<()> = loop {
        let m = match reader.recv().and_then(|b| Msg::decode(&b)) {
            Ok(m) => m,
            Err(e) => break Err(e),
        };
        // The capture moved to a new display id: map input onto it.
        let now_display = *cur_display.lock().unwrap();
        if now_display != inj_display {
            inj.release_all();
            inj = input::Injector::new(now_display);
            inj_display = now_display;
        }
        match m {
            Msg::Ping { client_us } => {
                let _ = writer.lock().unwrap().send(&Msg::Pong { client_us, host_us: proto::now_us() }.encode());
            }
            Msg::RequestKeyframe => keyframe.store(true, Ordering::SeqCst),
            Msg::SetBitrate { kbps } => {
                let kbps = kbps.clamp(300, 500_000);
                bitrate.store(kbps, Ordering::SeqCst);
                encoder.set_bitrate(kbps * 1000);
                log(format!("bitrate -> {:.1} Mbps", kbps as f32 / 1000.0));
            }
            _ if view_only => {}
            Msg::MouseMove { x, y } => inj.mouse_move(x, y),
            Msg::MouseButton { button, down } => inj.mouse_button(button, down),
            Msg::Scroll { dx, dy, pixels } => inj.scroll(dx, dy, pixels),
            Msg::Key { keycode: proto::msg::KEY_TOGGLE_OSK, down } => {
                if down {
                    osk::toggle_async();
                }
            }
            Msg::Key { keycode, down } => inj.key(keycode, down),
            Msg::ReleaseAll => inj.release_all(),
            Msg::Text { text } => inj.type_text(&text),
            Msg::Clipboard { text } => {
                if sh.state.settings.lock().unwrap().clipboard && text.len() <= proto::msg::MAX_CLIPBOARD {
                    let mut lc = last_clip.lock().unwrap();
                    clipboard::set_text(&text);
                    *lc = (clipboard::change_count(), text);
                }
            }
            _ => {}
        }
    };
    let _ = clip_thread;
    inj.release_all();
    stop.store(true, Ordering::SeqCst);
    let _ = watchdog.join();
    let _ = pump.join();
    *last_pb.lock().unwrap() = None;
    drop(encoder);
    let _ = sender.join();
    res
}

fn send_loop(
    sh: Arc<Shared>,
    id: u32,
    rx: mpsc::Receiver<encoder::EncodedFrame>,
    h2c: ChaCha20Poly1305,
    fec_pct: u8,
    bitrate_kbps: Arc<AtomicU32>,
    pace_mbps: u32,
    shard: usize,
) {
    let mut rs = RsCache::default();
    let mut counter: u64 = 0;
    let mut frame_id: u32 = 0;
    let mut tokens: f64 = 0.0;
    let mut last_refill = Instant::now();
    let (mut st_frames, mut st_bytes, mut st_kf, mut st_enc_us) = (0u64, 0u64, 0u64, 0u64);
    let mut st_t = Instant::now();
    let stats_bytes = AtomicU64::new(0);
    while let Ok(f) = rx.recv() {
        let addr = sh.udp_session.lock().unwrap().as_ref().filter(|s| s.id == id).and_then(|s| s.addr);
        // Count every frame, even one we cannot send yet: the client then sees the gap and
        // asks for a keyframe instead of decoding P-frames whose reference it never got.
        frame_id = frame_id.wrapping_add(1);
        let Some(addr) = addr else { continue };
        st_enc_us += proto::now_us().saturating_sub(f.capture_us);
        let flags = if f.keyframe { fec::FLAG_KEYFRAME } else { 0 };
        let pkts = fec::packetize(&mut rs, frame_id, flags, f.capture_us, &f.data, fec_pct, shard);
        let pace_bps = match pace_mbps {
            0 => (bitrate_kbps.load(Ordering::Relaxed) as f64 * 1000.0 * 4.0).max(250e6),
            m => m as f64 * 1e6,
        };
        let rate = pace_bps / 8.0; // bytes per second
        let burst = 48.0 * 1250.0;
        for p in pkts {
            let mut dg = Vec::with_capacity(CLEAR_HDR + p.len() + crypto::TAG_LEN);
            dg.push(KIND_VIDEO);
            dg.extend_from_slice(&counter.to_le_bytes());
            let ct = crypto::seal(&h2c, CH_UDP, counter, &dg[..CLEAR_HDR], &p);
            counter += 1;
            dg.extend_from_slice(&ct);
            // Token-bucket pacing so Wi-Fi queues don't overflow on big frames.
            loop {
                let now = Instant::now();
                tokens = (tokens + now.duration_since(last_refill).as_secs_f64() * rate).min(burst);
                last_refill = now;
                if tokens >= dg.len() as f64 {
                    break;
                }
                let wait = (dg.len() as f64 - tokens) / rate;
                if wait > 0.0005 {
                    std::thread::sleep(Duration::from_secs_f64(wait));
                } else {
                    std::hint::spin_loop();
                }
            }
            tokens -= dg.len() as f64;
            let _ = sh.udp.send_to(&dg, addr);
            stats_bytes.fetch_add(dg.len() as u64, Ordering::Relaxed);
        }
        st_frames += 1;
        st_bytes += f.data.len() as u64;
        st_kf += f.keyframe as u64;
        if st_t.elapsed() >= Duration::from_secs(2) {
            let secs = st_t.elapsed().as_secs_f64();
            let line = format!(
                "{:.0} fps · {:.1} Mbit/s · encode {:.1} ms · {} keyframes",
                st_frames as f64 / secs,
                st_bytes as f64 * 8.0 / secs / 1e6,
                st_enc_us as f64 / st_frames.max(1) as f64 / 1000.0,
                st_kf
            );
            sh.state.status.lock().unwrap().stats = line;
            sh.state.notify();
            st_t = Instant::now();
            (st_frames, st_bytes, st_kf, st_enc_us) = (0, 0, 0, 0);
        }
    }
}

