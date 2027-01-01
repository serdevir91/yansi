//! Connections from outside the LAN, over iroh: QUIC with NAT hole punching, falling back to
//! public relays when a direct path is impossible. No port forwarding and no own server.
//!
//! Every remote connection is bridged onto the normal local listener: its first stream to a
//! loopback TCP connection, its QUIC datagrams to a loopback UDP socket. server.rs then treats
//! it like any LAN client (same handshake, keys and encryption end to end).

use crate::state::{data_dir, log, write_private, HostState};
use anyhow::{Context, Result};
use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, RelayMode, RelayUrl, SecretKey};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Bridged sessions by the loopback address server.rs sees as the peer.
fn bridges() -> &'static Mutex<HashMap<SocketAddr, Connection>> {
    static B: OnceLock<Mutex<HashMap<SocketAddr, Connection>>> = OnceLock::new();
    B.get_or_init(Default::default)
}

/// "internet (direct)" / "internet (relay)" for bridged peers, None for LAN peers.
pub fn label_for(peer: SocketAddr) -> Option<String> {
    let map = bridges().lock().unwrap();
    let conn = map.get(&peer)?;
    Some(path_label(conn).to_string())
}

pub fn path_label(conn: &Connection) -> &'static str {
    let paths = conn.paths();
    match paths.iter().find(|p| p.is_selected()) {
        Some(p) if p.is_relay() => "internet (relay)",
        Some(_) => "internet (direct)",
        None => "internet",
    }
}

fn secret_key() -> Result<SecretKey> {
    let path = data_dir().join("remote_key");
    if let Ok(b) = std::fs::read(&path) {
        if let Ok(arr) = <[u8; 32]>::try_from(b.as_slice()) {
            return Ok(SecretKey::from_bytes(&arr));
        }
    }
    let key = SecretKey::generate();
    write_private(&path, &key.to_bytes()).context("cannot save remote key")?;
    Ok(key)
}

/// This device's endpoint id (creates the key on first use), also while remote access sleeps.
pub fn own_id() -> Result<String> {
    Ok(secret_key()?.public().to_string())
}

/// Start remote access in the background (no-op when switched off in settings).
pub fn start(state: Arc<HostState>) {
    let set = state.settings.lock().unwrap().clone();
    if !set.remote_access {
        return;
    }
    if set.keep_awake {
        // Idle system sleep would drop the connection to the relays. The display may sleep.
        crate::platform::sys::keep_system_awake();
    }
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
            Ok(rt) => rt,
            Err(e) => return log(format!("remote access: {e}")),
        };
        rt.block_on(async move {
            // Retry forever: the network may not be up yet at login.
            let mut wait = 2;
            loop {
                if let Err(e) = serve(state.clone()).await {
                    log(format!("remote access: {e:#}"));
                    state.status.lock().unwrap().remote.error = Some(format!("{e:#}"));
                    state.status.lock().unwrap().remote.online = false;
                    state.notify();
                }
                if state.stop.load(Ordering::SeqCst) {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(wait)).await;
                wait = (wait * 2).min(60);
            }
        });
    });
}

async fn serve(state: Arc<HostState>) -> Result<()> {
    let set = state.settings.lock().unwrap().clone();
    let mut b = Endpoint::builder(presets::N0)
        .secret_key(secret_key()?)
        .alpns(vec![proto::REMOTE_ALPN.to_vec()]);
    if !set.relay_url.trim().is_empty() {
        let url: RelayUrl = set.relay_url.trim().parse().context("relay URL")?;
        b = b.relay_mode(RelayMode::Custom(url.into()));
    }
    let ep = b.bind().await.context("cannot start remote access")?;
    let id = ep.id().to_string();
    {
        let mut st = state.status.lock().unwrap();
        st.remote.id = Some(id.clone());
        st.remote.error = None;
    }
    state.notify();
    log(format!("remote access id {id}"));
    // Mark online once a relay is reachable (address lookup published).
    {
        let ep = ep.clone();
        let state = state.clone();
        tokio::spawn(async move {
            while !state.stop.load(Ordering::SeqCst) {
                let online = tokio::time::timeout(Duration::from_secs(10), ep.online()).await.is_ok();
                let relay = ep.addr().relay_urls().next().map(|u| u.to_string());
                let changed = {
                    let mut st = state.status.lock().unwrap();
                    let c = st.remote.online != online || st.remote.relay != relay;
                    st.remote.online = online;
                    st.remote.relay = relay;
                    c
                };
                if changed {
                    state.notify();
                }
                tokio::time::sleep(Duration::from_secs(if online { 30 } else { 5 })).await;
            }
        });
    }

    let local_ip: IpAddr = match set.bind.parse::<IpAddr>() {
        Ok(ip) if !ip.is_unspecified() => ip,
        _ => IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let target = SocketAddr::new(local_ip, set.port);
    loop {
        let incoming = tokio::select! {
            i = ep.accept() => i,
            _ = stopped(&state) => {
                ep.close().await;
                state.status.lock().unwrap().remote.online = false;
                return Ok(());
            }
        };
        let Some(incoming) = incoming else { break };
        let Ok(accepting) = incoming.accept() else { continue };
        tokio::spawn(async move {
            match accepting.await {
                Ok(conn) => {
                    if let Err(e) = bridge(conn, target).await {
                        log(format!("remote connection ended: {e:#}"));
                    }
                }
                Err(e) => log(format!("remote connection failed: {e}")),
            }
        });
    }
    anyhow::bail!("remote endpoint closed")
}

async fn stopped(state: &HostState) {
    while !state.stop.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Pipe one remote connection into the local listener until either side closes.
async fn bridge(conn: Connection, target: SocketAddr) -> Result<()> {
    let (mut q_send, mut q_recv) = tokio::time::timeout(Duration::from_secs(15), conn.accept_bi())
        .await
        .context("no stream")??;
    let tcp = tokio::net::TcpStream::connect(target).await.context("local listener")?;
    tcp.set_nodelay(true)?;
    let local = tcp.local_addr()?;
    bridges().lock().unwrap().insert(local, conn.clone());
    log(format!("remote connection via {} (max datagram {:?})", path_label(&conn), conn.max_datagram_size()));
    let (mut t_read, mut t_write) = tcp.into_split();
    let mut up = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut q_recv, &mut t_write).await;
        let _ = t_write.shutdown().await;
    });
    let mut down = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut t_read, &mut q_send).await;
        let _ = q_send.finish();
    });

    let udp = tokio::net::UdpSocket::bind(SocketAddr::new(target.ip(), 0)).await?;
    let host_udp = target;
    let mut buf = vec![0u8; 2048];
    let res = loop {
        tokio::select! {
            dg = conn.read_datagram() => match dg {
                Ok(dg) => { let _ = udp.send_to(&dg, host_udp).await; }
                Err(e) => break Err(anyhow::anyhow!("{e}")),
            },
            r = udp.recv_from(&mut buf) => {
                if let Ok((n, _)) = r {
                    // Over the size limit or congested: dropped like a lost UDP packet.
                    let _ = conn.send_datagram(bytes::Bytes::copy_from_slice(&buf[..n]));
                }
            }
            _ = &mut up => break Ok(()),
            _ = &mut down => break Ok(()),
        }
    };
    up.abort();
    down.abort();
    bridges().lock().unwrap().remove(&local);
    conn.close(0u32.into(), b"bye");
    res
}
