//! Connection to the host: sealed TCP control channel + UDP video receiver.

use anyhow::{bail, Context, Result};
use chacha20poly1305::ChaCha20Poly1305;
use proto::crypto::{self, SealedReader, SealedWriter, SessionKeys, CH_UDP};
use proto::fec::{Assembler, Frame, CLEAR_HDR, KIND_PUNCH, KIND_VIDEO};
use proto::msg::Msg;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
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
}

pub struct Conn {
    pub width: u32,
    pub height: u32,
    pub ctrl: Sender<Msg>,
    pub frames: Receiver<Frame>,
    pub stats: Arc<Stats>,
    /// Messages from the host other than pongs (clipboard, bye).
    pub host_msgs: Receiver<Msg>,
    tcp: TcpStream,
}

impl Conn {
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
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(4))
        .with_context(|| format!("cannot reach {addr} (is Yansi Host running? firewall?)"))?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    Ok(tcp)
}

/// Pair with a host using the 6-digit code it shows. Returns the resolved address too.
pub fn pair(host: &str, code: &str, device_name: &str) -> Result<(SocketAddr, proto::pair::Paired)> {
    let addr = resolve(host)?;
    let mut tcp = open_tcp(addr)?;
    tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
    crypto::client_handshake(&mut tcp, crypto::MODE_PAIR, &crypto::MASTER_DEVICE)?;
    let p = proto::pair::client_pair(&mut tcp, code, device_name)?;
    Ok((addr, p))
}

pub fn connect(host: &str, key: &[u8; 32], device_id: &[u8; 16], o: &Options) -> Result<Conn> {
    let addr = resolve(host)?;
    let mut tcp = open_tcp(addr)?;
    let (cn, hn) = crypto::client_handshake(&mut tcp, crypto::MODE_SESSION, device_id)?;
    let keys = SessionKeys::derive(key, &cn, &hn);
    let mut writer = SealedWriter::new(tcp.try_clone()?, keys.client_to_host.clone());
    let mut reader = SealedReader::new(tcp.try_clone()?, keys.host_to_client.clone());
    writer.send(&Msg::Hello { bitrate_kbps: o.bitrate_kbps, fps: o.fps, fec_pct: o.fec_pct, view_only: o.view_only }.encode())?;
    let (width, height, udp_port, session) = match reader.recv().map(|b| Msg::decode(&b)) {
        Ok(Ok(Msg::Welcome { width, height, udp_port, session })) => (width, height, udp_port, session),
        Ok(Ok(Msg::Bye { reason })) => bail!("host refused: {reason}"),
        Ok(_) => bail!("unexpected reply from host"),
        Err(_) => bail!("the Mac did not accept this computer. It may have been removed there: pair again."),
    };
    tcp.set_read_timeout(Some(Duration::from_secs(10)))?;

    let udp = UdpSocket::bind(if addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" })?;
    let sock = socket2::SockRef::from(&udp);
    let _ = sock.set_recv_buffer_size(8 * 1024 * 1024);
    // Not connect()ed: a Mac with Ethernet + Wi-Fi on one subnet may answer from either
    // address. Every datagram is authenticated, so any source is accepted.
    let udp_peer = SocketAddr::new(addr.ip(), udp_port);
    udp.set_read_timeout(Some(Duration::from_millis(20)))?;

    let stats = Arc::new(Stats::default());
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
        std::thread::spawn(move || {
            let mut best_rtt = u64::MAX;
            let mut best_at = Instant::now();
            loop {
                let m = match reader.recv().and_then(|b| Msg::decode(&b)) {
                    Ok(m) => m,
                    Err(_) => break,
                };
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

    Ok(Conn { width: width as u32, height: height as u32, ctrl: ctrl_tx, frames: frame_rx, stats, host_msgs: host_rx, tcp })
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
        let expired = asm.expire(80);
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
