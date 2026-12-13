//! Client networking shared by the desktop and Android clients:
//! pairing, connecting, UDP video receive with FEC, LAN discovery.

pub mod net;
pub mod remote;

use proto::fec::{DISCOVER_LEN, KIND_ANNOUNCE, KIND_DISCOVER};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

/// Broadcast a discovery request and collect answers for `wait`.
pub fn discover(port: u16, wait: Duration) -> Vec<(SocketAddr, String)> {
    let mut found: Vec<(SocketAddr, String)> = Vec::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return found };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(100)));
    let mut req = vec![0u8; DISCOVER_LEN];
    req[0] = KIND_DISCOVER;
    req[1..5].copy_from_slice(proto::MAGIC);
    let start = Instant::now();
    let mut sent = 0;
    let mut buf = [0u8; 256];
    while start.elapsed() < wait {
        if sent < 3 && start.elapsed() >= Duration::from_millis(sent * 300) {
            // Limited broadcast plus a directed broadcast on every IPv4 interface
            // (Windows sends 255.255.255.255 on one interface only).
            let _ = sock.send_to(&req, ("255.255.255.255", port));
            for b in broadcast_addrs() {
                let _ = sock.send_to(&req, (b, port));
            }
            sent += 1;
        }
        if let Ok((n, src)) = sock.recv_from(&mut buf) {
            if n >= 5 && buf[0] == KIND_ANNOUNCE && &buf[1..5] == proto::MAGIC {
                let name = String::from_utf8_lossy(&buf[5..n]).into_owned();
                if !found.iter().any(|(a, _)| a.ip() == src.ip()) {
                    found.push((src, name));
                }
            }
        }
    }
    found
}

fn broadcast_addrs() -> Vec<std::net::Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => v4.broadcast,
            _ => None,
        })
        .collect()
}

