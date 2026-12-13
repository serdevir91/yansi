//! yansi-host: streams this Mac's display to a Yansi client and injects its input.

mod capture;
mod input;
mod vt;

use anyhow::{bail, Context, Result};
use chacha20poly1305::ChaCha20Poly1305;
use clap::{Parser, Subcommand};
use proto::crypto::{self, SealedReader, SealedWriter, SessionKeys, CH_UDP};
use proto::fec::{self, RsCache, CLEAR_HDR, DISCOVER_LEN, KIND_ANNOUNCE, KIND_DISCOVER, KIND_PUNCH, KIND_VIDEO};
use proto::msg::Msg;
use std::ffi::c_void;
use std::io::Write as _;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "yansi-host", about = "Yansi host: low-latency Mac screen streaming + remote control")]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// TCP (control) and UDP (video) port.
    #[arg(long, default_value_t = proto::DEFAULT_PORT)]
    port: u16,
    /// Address to listen on.
    #[arg(long, default_value = "0.0.0.0")]
    bind: String,
    /// Display index to capture.
    #[arg(long, default_value_t = 0)]
    display: usize,
    /// Capture scale (1.0 = native pixels).
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// Draw the Mac cursor into the video (default: client shows its own cursor).
    #[arg(long)]
    show_cursor: bool,
    /// Packet pacing rate in Mbit/s (0 = auto: 4x bitrate, at least 250).
    #[arg(long, default_value_t = 0)]
    pace_mbps: u32,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the pairing key (creates one on first run).
    Key,
    /// Make a new pairing key (old clients stop working).
    RotateKey,
    /// Check Screen Recording and Accessibility permissions.
    Check,
    /// Debug: capture + encode to an .h264 file without networking.
    Dump {
        path: PathBuf,
        #[arg(long, default_value_t = 5)]
        seconds: u64,
        #[arg(long, default_value_t = 40000)]
        kbps: u32,
        #[arg(long, default_value_t = 60)]
        fps: u32,
    },
}

fn log(msg: impl AsRef<str>) {
    let t = chrono_like();
    eprintln!("[{t}] {}", msg.as_ref());
}

fn chrono_like() -> String {
    let s = proto::now_us() / 1_000_000;
    let (h, m, sec) = ((s / 3600) % 24, (s / 60) % 60, s % 60);
    format!("{h:02}:{m:02}:{sec:02}Z")
}

fn key_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/Yansi/key")
}

fn load_or_create_key(rotate: bool) -> Result<[u8; 32]> {
    let p = key_path();
    if !rotate {
        if let Ok(s) = std::fs::read_to_string(&p) {
            return proto::parse_key(&s);
        }
    }
    std::fs::create_dir_all(p.parent().unwrap())?;
    let key = crypto::random_nonce();
    std::fs::write(&p, proto::key_to_hex(&key))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(key)
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(p: *const c_void) -> *const c_void;
    fn CFRelease(p: *const c_void);
}

fn check_permissions(prompt: bool) -> (bool, bool) {
    let mut screen = unsafe { CGPreflightScreenCaptureAccess() };
    if !screen && prompt {
        screen = unsafe { CGRequestScreenCaptureAccess() };
    }
    let ax = input::accessibility_trusted(prompt);
    (screen, ax)
}

/// A retained CVPixelBuffer.
struct Retained(*mut c_void);
unsafe impl Send for Retained {}
impl Retained {
    fn new(p: *mut c_void) -> Self {
        unsafe { CFRetain(p) };
        Self(p)
    }
}
impl Drop for Retained {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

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
    psk: [u8; 32],
    args: Args,
    display_id: u32,
}

fn main() -> Result<()> {
    let args = Args::parse();
    match &args.cmd {
        Some(Cmd::Key) => {
            println!("{}", proto::key_to_hex(&load_or_create_key(false)?));
            return Ok(());
        }
        Some(Cmd::RotateKey) => {
            println!("{}", proto::key_to_hex(&load_or_create_key(true)?));
            return Ok(());
        }
        Some(Cmd::Check) => {
            let (s, a) = check_permissions(true);
            println!("screen recording: {}", if s { "granted" } else { "MISSING" });
            println!("accessibility:    {}", if a { "granted" } else { "MISSING" });
            return Ok(());
        }
        Some(Cmd::Dump { path, seconds, kbps, fps }) => return dump(&args, path, *seconds, *kbps, *fps),
        None => {}
    }

    let psk = load_or_create_key(false)?;
    let (screen, ax) = check_permissions(true);
    if !screen {
        log("Screen Recording permission missing: System Settings > Privacy & Security > Screen Recording");
        // Wait for the grant instead of crash-looping (launchd restarts us afterwards).
        loop {
            std::thread::sleep(Duration::from_secs(3));
            if unsafe { CGPreflightScreenCaptureAccess() } {
                log("Screen Recording granted, restarting");
                std::process::exit(0);
            }
        }
    }
    if !ax {
        log("Accessibility permission missing (input will not work): System Settings > Privacy & Security > Accessibility");
    }
    let display_id = capture::pick_display(args.display)?.display_id;
    let addr = format!("{}:{}", args.bind, args.port);
    let listener = TcpListener::bind(&addr).with_context(|| format!("bind tcp {addr}"))?;
    let udp = UdpSocket::bind(&addr).with_context(|| format!("bind udp {addr}"))?;
    set_socket_buffers(&udp);
    log(format!("yansi-host listening on {addr} (display id {display_id})"));

    let shared = Arc::new(Shared {
        udp,
        udp_session: Mutex::new(None),
        active: Mutex::new(None),
        next_id: AtomicU32::new(1),
        pending: AtomicUsize::new(0),
        psk,
        args,
        display_id,
    });

    {
        let sh = shared.clone();
        std::thread::spawn(move || udp_rx(sh));
    }

    for conn in listener.incoming() {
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
                log(format!("session {peer:?} ended: {e:#}"));
            }
        });
    }
    Ok(())
}

fn set_socket_buffers(s: &UdpSocket) {
    use std::os::fd::AsRawFd;
    let size: LibcInt = 4 * 1024 * 1024;
    unsafe {
        setsockopt(s.as_raw_fd(), SOL_SOCKET, SO_SNDBUF, &size as *const _ as *const c_void, 4);
        setsockopt(s.as_raw_fd(), SOL_SOCKET, SO_RCVBUF, &size as *const _ as *const c_void, 4);
    }
}
type LibcInt = i32;
const SOL_SOCKET: i32 = 0xffff;
const SO_SNDBUF: i32 = 0x1001;
const SO_RCVBUF: i32 = 0x1002;
unsafe extern "C" {
    fn setsockopt(fd: i32, level: i32, name: i32, value: *const c_void, len: u32) -> i32;
}

fn computer_name() -> String {
    std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mac".into())
}

fn udp_rx(sh: Arc<Shared>) {
    let mut buf = [0u8; 2048];
    let mut name = computer_name().into_bytes();
    name.truncate(DISCOVER_LEN - 5);
    let mut announce = vec![KIND_ANNOUNCE];
    announce.extend_from_slice(proto::MAGIC);
    announce.extend_from_slice(&name);
    let mut window = (Instant::now(), 0u32);
    loop {
        let Ok((n, src)) = sh.udp.recv_from(&mut buf) else { continue };
        if n >= DISCOVER_LEN && buf[0] == KIND_DISCOVER && &buf[1..5] == proto::MAGIC {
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

struct Caffeinate(Option<std::process::Child>);
impl Caffeinate {
    fn start() -> Self {
        // Keep the display awake (and wake it) while a client is connected.
        Self(std::process::Command::new("/usr/bin/caffeinate").args(["-d", "-i", "-u"]).spawn().ok())
    }
}
impl Drop for Caffeinate {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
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
    let (cn, hn) = crypto::host_handshake(&mut stream)?;
    let keys = SessionKeys::derive(&sh.psk, &cn, &hn);
    let mut reader = SealedReader::new(stream.try_clone()?, keys.client_to_host.clone());
    let hello = match reader.recv().and_then(|b| Msg::decode(&b)) {
        Ok(m @ Msg::Hello { .. }) => m,
        _ => {
            log(format!("rejected {peer}: wrong key or bad hello"));
            std::thread::sleep(Duration::from_secs(1));
            bail!("auth failed");
        }
    };
    let Msg::Hello { bitrate_kbps, fps, fec_pct, view_only } = hello else { unreachable!() };
    pending.release();
    let fps = fps.clamp(10, 240) as u32;
    let bitrate_kbps = bitrate_kbps.clamp(1000, 500_000);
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

    let disp = core_graphics::display::CGDisplay::new(sh.display_id);
    let even = |v: f32| ((v.round() as u32) & !1).max(2);
    let width = even(disp.pixels_wide() as f32 * sh.args.scale);
    let height = even(disp.pixels_high() as f32 * sh.args.scale);
    log(format!(
        "session {id} from {peer}: {width}x{height}@{fps} {:.1} Mbps fec {fec_pct}%{}",
        bitrate_kbps as f32 / 1000.0,
        if view_only { " view-only" } else { "" }
    ));
    writer.lock().unwrap().send(&Msg::Welcome { width: width as u16, height: height as u16, udp_port: sh.args.port, session: id }.encode())?;

    let _awake = Caffeinate::start();
    let result = stream_session(&sh, id, &mut reader, &writer, width, height, fps, bitrate_kbps, fec_pct, view_only, keyframe, keys.host_to_client.clone());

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

#[allow(clippy::too_many_arguments)]
fn stream_session(
    sh: &Arc<Shared>,
    id: u32,
    reader: &mut SealedReader,
    writer: &Arc<Mutex<SealedWriter>>,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    fec_pct: u8,
    view_only: bool,
    keyframe: Arc<AtomicBool>,
    h2c: ChaCha20Poly1305,
) -> Result<()> {
    let (tx, rx) = mpsc::channel::<vt::EncodedFrame>();
    let encoder = Arc::new(vt::Encoder::new(width, height, fps, bitrate_kbps * 1000, tx)?);
    let stop = Arc::new(AtomicBool::new(false));
    let bitrate = Arc::new(AtomicU32::new(bitrate_kbps));

    // Sender: packetise, seal, pace.
    let sender = {
        let sh = sh.clone();
        let bitrate = bitrate.clone();
        let cipher = h2c.clone();
        std::thread::spawn(move || send_loop(sh, id, rx, cipher, fec_pct, bitrate))
    };

    let last_pb: Arc<Mutex<Option<Retained>>> = Arc::new(Mutex::new(None));
    let last_encode = Arc::new(Mutex::new(Instant::now()));
    let refine = Arc::new(AtomicU32::new(0));

    let cap = {
        let enc = encoder.clone();
        let kf = keyframe.clone();
        let last_pb = last_pb.clone();
        let last_encode = last_encode.clone();
        let refine = refine.clone();
        capture::Capture::start(sh.display_id, width, height, fps, sh.args.show_cursor, move |pb| {
            let force = kf.swap(false, Ordering::SeqCst);
            enc.encode(pb, proto::now_us(), force);
            *last_pb.lock().unwrap() = Some(Retained::new(pb));
            *last_encode.lock().unwrap() = Instant::now();
            refine.store(0, Ordering::SeqCst);
        })?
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
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
                let idle = last_encode.lock().unwrap().elapsed();
                let want_kf = kf.load(Ordering::SeqCst) && idle > Duration::from_millis(30);
                let want_refine = idle > Duration::from_millis(150) && refine.load(Ordering::SeqCst) < 2;
                if !(want_kf || want_refine) {
                    continue;
                }
                let guard = last_pb.lock().unwrap();
                let Some(pb) = guard.as_ref() else { continue };
                let force = want_kf && kf.swap(false, Ordering::SeqCst);
                enc.encode(pb.0, proto::now_us(), force);
                drop(guard);
                if !force {
                    refine.fetch_add(1, Ordering::SeqCst);
                }
                *last_encode.lock().unwrap() = Instant::now();
            }
        })
    };

    let mut inj = input::Injector::new(sh.display_id);
    let res: Result<()> = loop {
        let m = match reader.recv().and_then(|b| Msg::decode(&b)) {
            Ok(m) => m,
            Err(e) => break Err(e),
        };
        match m {
            Msg::Ping { client_us } => {
                let _ = writer.lock().unwrap().send(&Msg::Pong { client_us, host_us: proto::now_us() }.encode());
            }
            Msg::RequestKeyframe => keyframe.store(true, Ordering::SeqCst),
            Msg::SetBitrate { kbps } => {
                let kbps = kbps.clamp(1000, 500_000);
                bitrate.store(kbps, Ordering::SeqCst);
                encoder.set_bitrate(kbps * 1000);
                log(format!("bitrate -> {:.1} Mbps", kbps as f32 / 1000.0));
            }
            _ if view_only => {}
            Msg::MouseMove { x, y } => inj.mouse_move(x, y),
            Msg::MouseButton { button, down } => inj.mouse_button(button, down),
            Msg::Scroll { dx, dy, pixels } => inj.scroll(dx, dy, pixels),
            Msg::Key { keycode, down } => inj.key(keycode, down),
            Msg::ReleaseAll => inj.release_all(),
            _ => {}
        }
    };
    inj.release_all();
    stop.store(true, Ordering::SeqCst);
    drop(cap);
    let _ = pump.join();
    *last_pb.lock().unwrap() = None;
    drop(encoder);
    let _ = sender.join();
    res
}

fn send_loop(
    sh: Arc<Shared>,
    id: u32,
    rx: mpsc::Receiver<vt::EncodedFrame>,
    h2c: ChaCha20Poly1305,
    fec_pct: u8,
    bitrate_kbps: Arc<AtomicU32>,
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
        let Some(addr) = addr else { continue };
        frame_id = frame_id.wrapping_add(1);
        st_enc_us += proto::now_us().saturating_sub(f.capture_us);
        let flags = if f.keyframe { fec::FLAG_KEYFRAME } else { 0 };
        let pkts = fec::packetize(&mut rs, frame_id, flags, f.capture_us, &f.data, fec_pct);
        let pace_bps = match sh.args.pace_mbps {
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
        if st_t.elapsed() >= Duration::from_secs(10) {
            let secs = st_t.elapsed().as_secs_f64();
            log(format!(
                "{:.0} fps, {:.1} Mbps video, {} keyframes, encode {:.1} ms avg",
                st_frames as f64 / secs,
                st_bytes as f64 * 8.0 / secs / 1e6,
                st_kf,
                st_enc_us as f64 / st_frames.max(1) as f64 / 1000.0
            ));
            st_t = Instant::now();
            (st_frames, st_bytes, st_kf, st_enc_us) = (0, 0, 0, 0);
        }
    }
}

fn dump(args: &Args, path: &PathBuf, seconds: u64, kbps: u32, fps: u32) -> Result<()> {
    let (screen, _) = check_permissions(true);
    if !screen {
        bail!("Screen Recording permission missing");
    }
    let display_id = capture::pick_display(args.display)?.display_id;
    let disp = core_graphics::display::CGDisplay::new(display_id);
    let even = |v: f32| ((v.round() as u32) & !1).max(2);
    let (w, h) = (even(disp.pixels_wide() as f32 * args.scale), even(disp.pixels_high() as f32 * args.scale));
    let (tx, rx) = mpsc::channel();
    let enc = Arc::new(vt::Encoder::new(w, h, fps, kbps * 1000, tx)?);
    let e2 = enc.clone();
    let first = Arc::new(AtomicBool::new(true));
    let cap = capture::Capture::start(display_id, w, h, fps, true, move |pb| {
        e2.encode(pb, proto::now_us(), first.swap(false, Ordering::SeqCst));
    })?;
    let mut file = std::fs::File::create(path)?;
    let t0 = Instant::now();
    let (mut n, mut bytes, mut lat) = (0u64, 0u64, 0u64);
    while t0.elapsed() < Duration::from_secs(seconds) {
        if let Ok(f) = rx.recv_timeout(Duration::from_millis(100)) {
            lat += proto::now_us().saturating_sub(f.capture_us);
            n += 1;
            bytes += f.data.len() as u64;
            file.write_all(&f.data)?;
        }
    }
    drop(cap);
    println!(
        "{w}x{h}: {n} frames in {seconds}s, {:.1} Mbps, encode latency {:.2} ms avg",
        bytes as f64 * 8.0 / seconds as f64 / 1e6,
        lat as f64 / n.max(1) as f64 / 1000.0
    );
    Ok(())
}
