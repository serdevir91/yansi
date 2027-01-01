//! Connection to the host: sealed TCP control channel + UDP video receiver.

use anyhow::{bail, Context, Result};
use chacha20poly1305::ChaCha20Poly1305;
use proto::crypto::{self, SealedReader, SealedWriter, SessionKeys, CH_UDP};
use proto::fec::{Assembler, Frame, CLEAR_HDR, KIND_PUNCH, KIND_VIDEO};
use proto::link::PairLink;
use proto::msg::Msg;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use crate::remote::{self, Bridge};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Stats {
    pub rx_bytes: AtomicU64,
    pub frames_rx: AtomicU64,
    pub frames_lost: AtomicU64,
    pub fec_recovered: AtomicU64,
    pub keyframes: AtomicU64,
    pub rtt_us: AtomicU64,
    /// host clock - client clock, microseconds.
    pub clock_offset_us: AtomicI64,
    pub closed: AtomicBool,
    /// Current video bitrate (changes with adaptive bitrate on internet paths).
    pub bitrate_kbps: AtomicU32,
}

pub struct Conn {
    pub width: u32,
    pub height: u32,
    pub ctrl: Sender<Msg>,
    pub frames: Receiver<Frame>,
    pub stats: Arc<Stats>,
    /// Messages from the host other than pongs (clipboard, bye).
    pub host_msgs: Receiver<Msg>,
    /// The Mac's remote id, once it tells us (save it to connect from anywhere later).
    pub remote_id: Arc<Mutex<Option<String>>>,
    /// The other side is a phone or tablet (known shortly after connecting).
    pub android: Arc<AtomicBool>,
    path: Arc<AtomicU8>,
    tcp: TcpStream,
    _bridge: Option<Bridge>,
}

impl Conn {
    /// remote::PATH_LAN / PATH_DIRECT / PATH_RELAY.
    pub fn path(&self) -> u8 {
        self.path.load(Ordering::Relaxed)
    }

    pub fn path_label(&self) -> &'static str {
        match self.path() {
            remote::PATH_DIRECT => "internet, direct",
            remote::PATH_RELAY => "internet, relay",
            _ => "local network",
        }
    }

    /// End the session: all worker threads stop and the host sees the TCP close.
    pub fn close(&self) {
        let _ = self.ctrl.send(Msg::ReleaseAll);
        std::thread::sleep(Duration::from_millis(30));
        self.stats.closed.store(true, Ordering::SeqCst);
        let _ = self.tcp.shutdown(std::net::Shutdown::Both);
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.stats.closed.store(true, Ordering::SeqCst);
        let _ = self.tcp.shutdown(std::net::Shutdown::Both);
    }
}

pub struct Options {
    pub bitrate_kbps: u32,
    pub fps: u16,
    pub fec_pct: u8,
    pub view_only: bool,
    pub drop_pct: u8,
    /// Bitrate cap over the internet (kbps, 0 = 12000). Lowered further on loss.
    pub remote_kbps: u32,
    /// Own iroh relay URL (empty = public relays).
    pub relay: String,
}

/// Where a Mac can be reached: LAN address and/or remote id (either may be empty).
pub struct Target<'a> {
    pub lan: &'a str,
    pub remote_id: &'a str,
    pub relay: &'a str,
}

/// "ip", "ip:port", "name" or "[v6]:port" -> socket address (default port 9300).
pub fn resolve(host: &str) -> Result<SocketAddr> {
    let host = host.trim();
    let host = if host.contains(':') && !host.starts_with('[') && host.matches(':').count() == 1 {
        host.to_string()
    } else if host.starts_with('[') {
        host.to_string()
    } else {
        format!("{host}:{}", proto::DEFAULT_PORT)
    };
    host.to_socket_addrs()
        .with_context(|| format!("cannot find {host}"))?
        .next()
        .with_context(|| format!("cannot find {host}"))
}

fn open_tcp(addr: SocketAddr) -> Result<TcpStream> {
    open_tcp_in(addr, Duration::from_secs(4))
}

fn open_tcp_in(addr: SocketAddr, timeout: Duration) -> Result<TcpStream> {
    let tcp = TcpStream::connect_timeout(&addr, timeout)
        .with_context(|| format!("cannot reach {addr} (is Yansi Host running? firewall?)"))?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    Ok(tcp)
}

/// An open connection after the handshake.
struct Opened {
    tcp: TcpStream,
    addr: SocketAddr,
    bridge: Option<Bridge>,
    /// Client and host nonce.
    nonces: ([u8; 32], [u8; 32]),
}

/// LAN first (short timeout when a remote id is known), then over the internet. The handshake
/// belongs to the attempt: a firewall may accept a connection and then swallow it.
fn open_target(t: &Target, mode: u8, device_id: &[u8; 16]) -> Result<Opened> {
    let lan = t.lan.trim();
    let rid = if remote::is_remote_id(t.remote_id) {
        Some(t.remote_id.trim())
    } else if remote::is_remote_id(lan) {
        Some(lan)
    } else {
        None
    };
    // Test aid: YANSI_NO_LAN=1 skips the LAN address.
    let lan = if std::env::var_os("YANSI_NO_LAN").is_some() && rid.is_some() { "" } else { lan };
    if !lan.is_empty() && !remote::is_remote_id(lan) {
        let timeout = Duration::from_millis(if rid.is_some() { 1500 } else { 4000 });
        let open = |addr: SocketAddr| -> Result<Opened> {
            let mut tcp = open_tcp_in(addr, timeout)?;
            tcp.set_read_timeout(Some(Duration::from_secs(3)))?;
            let nonces = crypto::client_handshake(&mut tcp, mode, device_id)
                .with_context(|| format!("{addr} does not answer (firewall?)"))?;
            tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
            Ok(Opened { tcp, addr, bridge: None, nonces })
        };
        match resolve(lan).and_then(open) {
            Ok(o) => return Ok(o),
            Err(e) if rid.is_none() => return Err(e),
            Err(_) => {}
        }
    }
    let Some(rid) = rid else { bail!("no address for this device") };
    let b = remote::open(rid, t.relay)?;
    let mut tcp = open_tcp(b.tcp)?;
    let nonces = crypto::client_handshake(&mut tcp, mode, device_id)?;
    Ok(Opened { tcp, addr: b.tcp, bridge: Some(b), nonces })
}

/// A finished pairing.
pub struct PairDone {
    /// LAN address that answered (None over the internet).
    pub addr: Option<SocketAddr>,
    pub paired: proto::pair::Paired,
    /// The other device kept our offer: it can open this device's screen too.
    pub offer_kept: bool,
}

/// Pair with a host using the 6-digit code it shows. `offer` = also let that device open our
/// own screen (see `proto::pair::client_offer`). `install` = a random id this installation keeps, so
/// the host can tell a second pairing of this device from another device of the same name.
pub fn pair(t: &Target, code: &str, device_name: &str, install: &[u8; 16], offer: Option<&PairLink>) -> Result<PairDone> {
    let Opened { mut tcp, addr, bridge, .. } = open_target(t, crypto::MODE_PAIR, install)?;
    tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
    let paired = proto::pair::client_pair(&mut tcp, code, device_name)?;
    let offer_kept = offer.is_some_and(|o| {
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(4)));
        proto::pair::client_offer(&mut tcp, &paired, o)
    });
    Ok(PairDone { addr: if bridge.is_some() { None } else { Some(addr) }, paired, offer_kept })
}

/// Pair from a scanned or pasted link: each LAN address in turn, then over the internet.
pub fn pair_link(l: &PairLink, relay: &str, device_name: &str, install: &[u8; 16], offer: Option<&PairLink>) -> Result<PairDone> {
    if l.code.is_empty() {
        bail!("this pairing code has expired");
    }
    let mut last = anyhow::anyhow!("no address in this pairing code");
    for a in &l.addrs {
        let Ok(sa) = a.parse::<SocketAddr>() else { continue };
        // Quick check first, so an address of another network costs little.
        if TcpStream::connect_timeout(&sa, Duration::from_millis(1200)).is_err() {
            last = anyhow::anyhow!("cannot reach {sa}");
            continue;
        }
        match pair(&Target { lan: a, remote_id: "", relay }, &l.code, device_name, install, offer) {
            Ok(d) => return Ok(d),
            // The right device answered: more tries would only use up its 3 attempts.
            Err(e) if format!("{e:#}").contains("wrong code") => return Err(e),
            Err(e) => last = e,
        }
    }
    if l.remote_id.is_empty() {
        return Err(last.context("the other device did not answer on this network"));
    }
    pair(&Target { lan: "", remote_id: &l.remote_id, relay }, &l.code, device_name, install, offer)
}

/// Video cap on the public relay path and the lowest adaptive bitrate (kbps).
pub const RELAY_KBPS: u32 = 700;
pub const MIN_KBPS: u32 = 300;

pub fn connect(t: &Target, key: &[u8; 32], device_id: &[u8; 16], o: &Options) -> Result<Conn> {
    let Opened { tcp, addr, bridge, nonces: (cn, hn) } = open_target(t, crypto::MODE_SESSION, device_id)?;
    // Internet: shards sized to the path, bitrate capped (and adapted below).
    let shard = bridge.as_ref().map_or(0, |b| (b.max_datagram.saturating_sub(proto::fec::CLEAR_HDR + proto::fec::SHARD_HDR + crypto::TAG_LEN + 8)).min(proto::fec::SHARD) as u16);
    let cap = if o.remote_kbps == 0 { 12_000 } else { o.remote_kbps };
    let bitrate_kbps = match &bridge {
        Some(b) if b.path.load(Ordering::Relaxed) == remote::PATH_RELAY => o.bitrate_kbps.min(cap).min(RELAY_KBPS),
        Some(_) => o.bitrate_kbps.min(cap),
        None => o.bitrate_kbps,
    };
    let path = bridge.as_ref().map_or_else(|| Arc::new(AtomicU8::new(remote::PATH_LAN)), |b| b.path.clone());
    let keys = SessionKeys::derive(key, &cn, &hn);
    let mut writer = SealedWriter::new(tcp.try_clone()?, keys.client_to_host.clone());
    let mut reader = SealedReader::new(tcp.try_clone()?, keys.host_to_client.clone());
    writer.send(&Msg::Hello { bitrate_kbps, fps: o.fps, fec_pct: o.fec_pct, view_only: o.view_only, shard }.encode())?;
    let (width, height, udp_port, session) = match reader.recv().map(|b| Msg::decode(&b)) {
        Ok(Ok(Msg::Welcome { width, height, udp_port, session })) => (width, height, udp_port, session),
        Ok(Ok(Msg::Bye { reason })) => bail!("host refused: {reason}"),
        Ok(_) => bail!("unexpected reply from host"),
        Err(_) => bail!("the other device did not accept this one. It may have been removed there, or it is not sharing its screen now. If this stays, pair again."),
    };
    tcp.set_read_timeout(Some(Duration::from_secs(10)))?;

    let udp = UdpSocket::bind(if addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" })?;
    let sock = socket2::SockRef::from(&udp);
    let _ = sock.set_recv_buffer_size(8 * 1024 * 1024);
    // Not connect()ed: a Mac with Ethernet + Wi-Fi on one subnet may answer from either
    // address. Every datagram is authenticated, so any source is accepted.
    let udp_peer = match &bridge {
        Some(b) => b.udp,
        None => SocketAddr::new(addr.ip(), udp_port),
    };
    udp.set_read_timeout(Some(Duration::from_millis(20)))?;

    let stats = Arc::new(Stats::default());
    stats.bitrate_kbps.store(bitrate_kbps, Ordering::Relaxed);
    let remote_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let android = Arc::new(AtomicBool::new(false));
    let (ctrl_tx, ctrl_rx) = mpsc::channel::<Msg>();
    let (frame_tx, frame_rx) = mpsc::channel::<Frame>();

    // Control writer.
    {
        let stats = stats.clone();
        std::thread::spawn(move || {
            while let Ok(m) = ctrl_rx.recv() {
                if writer.send(&m.encode()).is_err() {
                    break;
                }
            }
            stats.closed.store(true, Ordering::SeqCst);
        });
    }
    // Control reader (pongs -> RTT + clock offset, everything else -> host_msgs).
    let (host_tx, host_rx) = mpsc::channel::<Msg>();
    {
        let stats = stats.clone();
        let remote_id = remote_id.clone();
        let android = android.clone();
        std::thread::spawn(move || {
            let mut best_rtt = u64::MAX;
            let mut best_at = Instant::now();
            loop {
                let m = match reader.recv().and_then(|b| Msg::decode(&b)) {
                    Ok(m) => m,
                    Err(_) => break,
                };
                if let Msg::RemoteInfo { id } = &m {
                    if remote::is_remote_id(id) {
                        *remote_id.lock().unwrap() = Some(id.clone());
                    } else if id == proto::msg::INFO_ANDROID {
                        android.store(true, Ordering::Relaxed);
                    }
                    continue;
                }
                if !matches!(m, Msg::Pong { .. }) {
                    let _ = host_tx.send(m);
                    continue;
                }
                if let Msg::Pong { client_us, host_us } = m {
                    let now = proto::now_us();
                    let rtt = now.saturating_sub(client_us);
                    stats.rtt_us.store(rtt, Ordering::Relaxed);
                    // Use the lowest-RTT sample of the last ~10 s for the offset.
                    if rtt <= best_rtt || best_at.elapsed() > Duration::from_secs(10) {
                        best_rtt = rtt;
                        best_at = Instant::now();
                        let off = host_us as i64 - (client_us + rtt / 2) as i64;
                        stats.clock_offset_us.store(off, Ordering::Relaxed);
                    }
                }
            }
            stats.closed.store(true, Ordering::SeqCst);
        });
    }
    // Pings.
    {
        let tx = ctrl_tx.clone();
        let stats = stats.clone();
        std::thread::spawn(move || {
            while !stats.closed.load(Ordering::SeqCst) {
                if tx.send(Msg::Ping { client_us: proto::now_us() }).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }
    // UDP punches (tell the host where to send video, keep NAT/firewall state open).
    {
        let udp = udp.try_clone()?;
        let c2h = keys.client_to_host.clone();
        let stats = stats.clone();
        std::thread::spawn(move || {
            let mut counter: u64 = 0;
            let mut n = 0u32;
            while !stats.closed.load(Ordering::SeqCst) {
                let mut dg = vec![KIND_PUNCH];
                dg.extend_from_slice(&counter.to_le_bytes());
                let ct = crypto::seal(&c2h, CH_UDP, counter, &dg[..CLEAR_HDR], &session.to_le_bytes());
                dg.extend_from_slice(&ct);
                counter += 1;
                let _ = udp.send_to(&dg, udp_peer);
                n += 1;
                std::thread::sleep(Duration::from_millis(if n < 10 { 50 } else { 1000 }));
            }
        });
    }
    // Video receiver.
    {
        let h2c = keys.host_to_client.clone();
        let stats = stats.clone();
        let ctrl = ctrl_tx.clone();
        let drop_pct = o.drop_pct;
        std::thread::spawn(move || video_rx(udp, h2c, stats, ctrl, frame_tx, drop_pct));
    }

    // Adaptive bitrate on internet paths. Public relays are slow (about 1 Mbit/s), so the
    // relay path gets a low cap; congestion shows as loss or as RTT growing over its floor.
    if bridge.is_some() {
        let tx = ctrl_tx.clone();
        let stats = stats.clone();
        let path = path.clone();
        // What the user asked for, not the relay's start value: most connections begin on the
        // relay and turn direct a moment later.
        let target = o.bitrate_kbps.min(cap);
        std::thread::spawn(move || {
            let debug = std::env::var_os("YANSI_DEBUG").is_some();
            let (mut rx0, mut lost0) = (0u64, 0u64);
            let mut clean = 0;
            let mut base_rtt = u64::MAX;
            let mut last_path = path.load(Ordering::Relaxed);
            while !stats.closed.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(1));
                let rx = stats.frames_rx.load(Ordering::Relaxed);
                let lost = stats.frames_lost.load(Ordering::Relaxed);
                let (d_rx, d_lost) = (rx - rx0, lost - lost0);
                (rx0, lost0) = (rx, lost);
                let cur = stats.bitrate_kbps.load(Ordering::Relaxed);
                let rtt = stats.rtt_us.load(Ordering::Relaxed) / 1000;
                let p = path.load(Ordering::Relaxed);
                let cap = if p == remote::PATH_RELAY { RELAY_KBPS.min(target) } else { target };
                if p != last_path {
                    base_rtt = u64::MAX;
                }
                if rtt > 0 {
                    base_rtt = base_rtt.min(rtt);
                }
                let lossy = d_lost * 100 > (d_rx + d_lost).max(1) * 3;
                let queued = base_rtt != u64::MAX && rtt > base_rtt * 2 + 150;
                let next = if cur > cap {
                    clean = 0;
                    cap
                } else if lossy || queued {
                    clean = 0;
                    (cur * 7 / 10).max(MIN_KBPS)
                } else if p == remote::PATH_DIRECT && last_path == remote::PATH_RELAY {
                    // Hole punching succeeded: jump back up.
                    (target / 2).max(cur)
                } else {
                    clean += 1;
                    if clean >= 3 { (cur * 115 / 100).min(cap).max(cur) } else { cur }
                };
                last_path = p;
                if debug {
                    eprintln!("abr: path {p} rx {d_rx} lost {d_lost} kbps {cur}->{next} rtt {rtt} (floor {base_rtt})");
                }
                if next != cur {
                    stats.bitrate_kbps.store(next, Ordering::Relaxed);
                    if tx.send(Msg::SetBitrate { kbps: next }).is_err() {
                        break;
                    }
                }
            }
        });
    }

    Ok(Conn {
        width: width as u32,
        height: height as u32,
        ctrl: ctrl_tx,
        frames: frame_rx,
        stats,
        host_msgs: host_rx,
        remote_id,
        android,
        path,
        tcp,
        _bridge: bridge,
    })
}

fn video_rx(udp: UdpSocket, h2c: ChaCha20Poly1305, stats: Arc<Stats>, ctrl: Sender<Msg>, out: Sender<Frame>, drop_pct: u8) {
    boost_thread();
    let mut buf = vec![0u8; 2048];
    let mut asm = Assembler::new();
    let mut last_id: Option<u32> = None;
    let mut broken = true; // until the first keyframe
    let mut last_kf_req = Instant::now() - Duration::from_secs(1);
    let mut rng_state: u32 = 0x1234_5678;
    let mut last_counter_seen: u64 = 0;
    while !stats.closed.load(Ordering::SeqCst) {
        let n = match udp.recv_from(&mut buf) {
            Ok((n, _)) => n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => 0,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(5));
                0
            }
        };
        if n > CLEAR_HDR + crypto::TAG_LEN && buf[0] == KIND_VIDEO {
            stats.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
            // Debug: simulated packet loss.
            rng_state ^= rng_state << 13;
            rng_state ^= rng_state >> 17;
            rng_state ^= rng_state << 5;
            let simulated_drop = drop_pct > 0 && (rng_state % 100) < drop_pct as u32;
            let counter = u64::from_le_bytes(buf[1..9].try_into().unwrap());
            if !simulated_drop {
                if let Ok(pt) = crypto::open(&h2c, CH_UDP, counter, &buf[..CLEAR_HDR], &buf[CLEAR_HDR..n]) {
                    last_counter_seen = last_counter_seen.max(counter);
                    if let Some(f) = asm.push(&pt) {
                        if f.recovered {
                            stats.fec_recovered.fetch_add(1, Ordering::Relaxed);
                        }
                        if let Some(l) = last_id {
                            let gap = f.frame_id.wrapping_sub(l);
                            if gap != 1 && gap < 1 << 30 {
                                stats.frames_lost.fetch_add((gap - 1) as u64, Ordering::Relaxed);
                                broken = true;
                            }
                        }
                        last_id = Some(f.frame_id);
                        if f.keyframe {
                            broken = false;
                            stats.keyframes.fetch_add(1, Ordering::Relaxed);
                        }
                        if !broken {
                            stats.frames_rx.fetch_add(1, Ordering::Relaxed);
                            if out.send(f).is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        }
        // Frames stuck incomplete for too long are lost.
        // Wait longer for stragglers on slow paths.
        let expired = asm.expire((stats.rtt_us.load(Ordering::Relaxed) / 1000 + 40).max(80));
        if expired > 0 {
            // Counted as lost via the frame-id gap when the next frame completes.
            broken = true;
        }
        if broken && last_kf_req.elapsed() > Duration::from_millis(250) {
            last_kf_req = Instant::now();
            let _ = ctrl.send(Msg::RequestKeyframe);
        }
    }
}

/// Raise the current thread's scheduling priority (decode / receive threads).
pub fn boost_thread() {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos: u32, rel: i32) -> i32;
        }
        pthread_set_qos_class_self_np(0x21, 0); // QOS_CLASS_USER_INTERACTIVE
    }
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(h: *mut std::ffi::c_void, p: i32) -> i32;
        }
        SetThreadPriority(GetCurrentThread(), 2); // THREAD_PRIORITY_HIGHEST
    }
}
