//! Reaching a Mac from outside its LAN over iroh (QUIC, NAT hole punching, public relays as
//! fallback). The connection is exposed as a loopback TCP address (control stream) and a
//! loopback UDP address (video datagrams), so `net::connect` runs unchanged on top of it.

use anyhow::{bail, Context, Result};
use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, EndpointId, RelayMode, RelayUrl};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub const PATH_LAN: u8 = 0;
pub const PATH_DIRECT: u8 = 1;
pub const PATH_RELAY: u8 = 2;

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("yansi-remote")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// One endpoint per process and relay setting, created on first use.
fn endpoint(relay: &str) -> Result<Endpoint> {
    static EP: OnceLock<Mutex<Option<(String, Endpoint)>>> = OnceLock::new();
    let cell = EP.get_or_init(Default::default);
    let mut g = cell.lock().unwrap();
    if let Some((r, ep)) = g.as_ref() {
        if r == relay && !ep.is_closed() {
            return Ok(ep.clone());
        }
    }
    let relay_s = relay.to_string();
    let ep = runtime().block_on(async move {
        let mut b = Endpoint::builder(presets::N0);
        // Test aid: YANSI_RELAY_ONLY=1 forces the relay path (no hole punching).
        if std::env::var_os("YANSI_RELAY_ONLY").is_some() {
            b = b.clear_ip_transports();
        }
        if !relay_s.trim().is_empty() {
            let url: RelayUrl = relay_s.trim().parse().context("relay URL")?;
            b = b.relay_mode(RelayMode::Custom(url.into()));
        }
        b.bind().await.context("cannot start the network for remote access")
    })?;
    *g = Some((relay.to_string(), ep.clone()));
    Ok(ep)
}

/// A remote connection, bridged to loopback sockets. Dropping it closes the connection.
pub struct Bridge {
    pub tcp: SocketAddr,
    pub udp: SocketAddr,
    /// Biggest datagram the path takes right now.
    pub max_datagram: usize,
    pub path: Arc<AtomicU8>,
    conn: Connection,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

fn path_of(conn: &Connection) -> u8 {
    let paths = conn.paths();
    match paths.iter().find(|p| p.is_selected()) {
        Some(p) if p.is_relay() => PATH_RELAY,
        _ => PATH_DIRECT,
    }
}

/// True if `s` looks like a remote id (64 hex chars).
pub fn is_remote_id(s: &str) -> bool {
    let s = s.trim();
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn open(remote_id: &str, relay: &str) -> Result<Bridge> {
    let id: EndpointId = remote_id.trim().parse().context("bad remote id")?;
    let ep = endpoint(relay)?;
    runtime().block_on(async move {
        let conn = tokio::time::timeout(Duration::from_secs(20), ep.connect(id, proto::REMOTE_ALPN))
            .await
            .context("the other device did not answer over the internet (is it on, online and sharing?)")?
            .context("cannot reach the other device over the internet")?;
        let (mut q_send, mut q_recv) = conn.open_bi().await.context("open stream")?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let tcp = listener.local_addr()?;
        let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
        let udp_addr = udp.local_addr()?;
        let max_datagram = conn.max_datagram_size().unwrap_or(0);
        if max_datagram < proto::fec::MIN_SHARD + 64 {
            bail!("the internet path cannot carry video datagrams");
        }
        let path = Arc::new(AtomicU8::new(path_of(&conn)));
        {
            let conn = conn.clone();
            let path = path.clone();
            tokio::spawn(async move {
                // Control stream: one local TCP client (net::connect) <-> the QUIC stream.
                let Ok(Ok((sock, _))) = tokio::time::timeout(Duration::from_secs(10), listener.accept()).await else {
                    conn.close(0u32.into(), b"no client");
                    return;
                };
                let _ = sock.set_nodelay(true);
                let (mut t_read, mut t_write) = sock.into_split();
                let mut up = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut t_read, &mut q_send).await;
                    let _ = q_send.finish();
                });
                let mut down = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut q_recv, &mut t_write).await;
                    let _ = t_write.shutdown().await;
                });
                let mut buf = vec![0u8; 2048];
                let mut client_udp: Option<SocketAddr> = None;
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tokio::select! {
                        dg = conn.read_datagram() => match dg {
                            Ok(dg) => if let Some(c) = client_udp { let _ = udp.send_to(&dg, c).await; },
                            Err(_) => break,
                        },
                        r = udp.recv_from(&mut buf) => if let Ok((n, src)) = r {
                            client_udp = Some(src);
                            let _ = conn.send_datagram(bytes::Bytes::copy_from_slice(&buf[..n]));
                        },
                        _ = tick.tick() => path.store(path_of(&conn), Ordering::Relaxed),
                        _ = &mut up => break,
                        _ = &mut down => break,
                    }
                }
                up.abort();
                down.abort();
                conn.close(0u32.into(), b"bye");
            });
        }
        Ok(Bridge { tcp, udp: udp_addr, max_datagram, path, conn })
    })
}
