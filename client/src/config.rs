//! Saved Macs, client settings (client.json) and LAN discovery.

use proto::fec::{DISCOVER_LEN, KIND_ANNOUNCE, KIND_DISCOVER};
use serde::{Deserialize, Serialize};
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Old 0.1 config files next to the program (host= / key=), imported once.
const LEGACY_NAMES: [&str; 3] = ["yansi.cfg", "yansi.cfg.txt", "yansi.cfg.example"];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SavedHost {
    pub name: String,
    /// "ip:port" or a host name.
    pub addr: String,
    /// Hex device id given by the Mac at pairing (all zeros = master key).
    pub device_id: String,
    pub key: String,
    #[serde(default)]
    pub last_used: u64,
}

impl SavedHost {
    pub fn device_id(&self) -> [u8; 16] {
        proto::pair::unhex::<16>(&self.device_id).unwrap_or([0; 16])
    }
    pub fn key(&self) -> Option<[u8; 32]> {
        proto::pair::unhex::<32>(&self.key)
    }
    pub fn ip(&self) -> Option<std::net::IpAddr> {
        self.addr.parse::<SocketAddr>().ok().map(|a| a.ip()).or_else(|| self.addr.parse().ok())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub bitrate_mbps: u32,
    pub fps: u16,
    pub fec_pct: u8,
    /// Windows habits: Ctrl+C acts as Cmd+C on the Mac.
    pub swap_ctrl_cmd: bool,
    pub iso_swap: bool,
    pub vsync: bool,
    pub fullscreen: bool,
    pub view_only: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bitrate_mbps: 40,
            fps: 60,
            fec_pct: 10,
            swap_ctrl_cmd: cfg!(windows),
            iso_swap: false,
            vsync: false,
            fullscreen: false,
            view_only: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Config {
    pub hosts: Vec<SavedHost>,
    pub settings: Settings,
    pub legacy_imported: bool,
}

/// Windows: %APPDATA%\Yansi\client.json, macOS: ~/Library/Application Support/Yansi/client.json.
pub fn config_path() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.map(|b| b.join("Yansi").join("client.json")).unwrap_or_else(|| exe_dir().join("client.json"))
}

impl Config {
    pub fn load() -> Self {
        let mut c: Config = std::fs::read_to_string(config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if !c.legacy_imported {
            c.import_legacy();
            c.legacy_imported = true;
            c.save();
        }
        c
    }

    pub fn save(&self) {
        let p = config_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap()).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            let _ = std::fs::rename(tmp, p);
        }
    }

    fn import_legacy(&mut self) {
        let dir = exe_dir();
        for name in LEGACY_NAMES {
            let Ok(text) = std::fs::read_to_string(dir.join(name)) else { continue };
            let (mut host, mut key) = (None, None);
            for line in text.lines() {
                let Some((k, v)) = line.trim().split_once('=') else { continue };
                let v = v.trim();
                if v.is_empty() || v.contains("PASTE") || line.trim().starts_with('#') {
                    continue;
                }
                match k.trim() {
                    "host" => host = Some(v.to_string()),
                    "key" => key = proto::parse_key(v).ok(),
                    _ => {}
                }
            }
            if let (Some(h), Some(k)) = (host, key) {
                if !self.hosts.iter().any(|x| x.addr == h) {
                    self.hosts.push(SavedHost {
                        name: h.clone(),
                        addr: h,
                        device_id: proto::pair::hex(&[0u8; 16]),
                        key: proto::pair::hex(&k),
                        last_used: 0,
                    });
                }
            }
        }
    }

    /// Add or replace (same Mac name or same address) a paired host.
    pub fn upsert(&mut self, h: SavedHost) {
        self.hosts.retain(|x| x.name != h.name && x.addr != h.addr);
        self.hosts.push(h);
        self.save();
    }
}

/// This computer's name, sent to the Mac at pairing.
pub fn device_name() -> String {
    let n = std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| {
            std::process::Command::new("scutil")
                .args(["--get", "ComputerName"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_default();
    if n.trim().is_empty() { "Yansi client".into() } else { n.trim().chars().take(60).collect() }
}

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

