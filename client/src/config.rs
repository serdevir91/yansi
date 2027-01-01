//! Saved Macs, client settings (client.json) and LAN discovery.

use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;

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
    /// The Mac's remote id: reach it from outside the LAN (empty = LAN only).
    #[serde(default)]
    pub remote_id: String,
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
    /// Share copied text with the Mac (both ways).
    pub share_clipboard: bool,
    /// Bitrate cap over the internet (lowered automatically on loss).
    pub remote_mbps: u32,
    /// Own iroh relay URL (empty = public relays).
    pub relay_url: String,
    /// Look for a new release at startup.
    pub auto_update: bool,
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
            share_clipboard: true,
            remote_mbps: 12,
            relay_url: String::new(),
            auto_update: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Config {
    pub hosts: Vec<SavedHost>,
    pub settings: Settings,
    pub legacy_imported: bool,
    /// Random id of this installation (hex), sent when pairing.
    pub install_id: String,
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
        if proto::pair::unhex::<16>(&c.install_id).is_none() {
            c.install_id = proto::pair::hex(&proto::crypto::random_nonce()[..16]);
            c.save();
        }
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
                        remote_id: String::new(),
                    });
                }
            }
        }
    }

    /// Take in devices Yansi Host on this computer got at pairing (see host `platform/inbox.rs`).
    /// Returns their names.
    pub fn import_inbox(&mut self) -> Vec<String> {
        let Some(dir) = config_path().parent().map(|d| d.join("inbox")) else { return Vec::new() };
        let mut names = Vec::new();
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if f.extension().is_none_or(|e| e != "link") {
                continue;
            }
            let link = std::fs::read_to_string(&f).ok().and_then(|t| proto::link::PairLink::parse(&t).ok());
            if let Some(l) = link {
                if let Some((id, key)) = l.grant {
                    names.push(l.name.clone());
                    self.upsert(SavedHost {
                        name: l.name,
                        addr: l.addrs.into_iter().next().unwrap_or_default(),
                        device_id: proto::pair::hex(&id),
                        key: proto::pair::hex(&key),
                        last_used: 0,
                        remote_id: l.remote_id,
                    });
                }
            }
            let _ = std::fs::remove_file(f);
        }
        names
    }

    /// Add or replace (same Mac name or same address) a paired host.
    /// Save a paired device in place of its old entry. Returns it as saved.
    pub fn upsert(&mut self, h: SavedHost) -> SavedHost {
        let h = put(&mut self.hosts, h);
        self.save();
        h
    }
}

/// Same remote id or address = the same device. So is the same name, unless the remote ids say
/// these are two devices (two phones of one model): then the new one gets a number.
fn put(hosts: &mut Vec<SavedHost>, mut h: SavedHost) -> SavedHost {
    hosts.retain(|x| {
        let same_id = !h.remote_id.is_empty() && x.remote_id == h.remote_id;
        let same_addr = !h.addr.is_empty() && x.addr == h.addr;
        let same_name = x.name == h.name && (h.remote_id.is_empty() || x.remote_id.is_empty());
        !(same_id || same_addr || same_name)
    });
    let base = h.name.clone();
    let mut n = 2;
    while hosts.iter().any(|x| x.name == h.name) {
        h.name = format!("{base} {n}");
        n += 1;
    }
    hosts.push(h.clone());
    h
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

pub use clientcore::discover;

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, addr: &str, remote_id: &str) -> SavedHost {
        SavedHost { name: name.into(), addr: addr.into(), device_id: String::new(), key: String::new(), last_used: 0, remote_id: remote_id.into() }
    }

    #[test]
    fn two_phones_of_one_model_both_stay() {
        let mut l = Vec::new();
        put(&mut l, host("Pixel 9", "10.0.0.5:9300", "aa"));
        put(&mut l, host("Pixel 9", "10.0.0.6:9300", "bb"));
        let names: Vec<_> = l.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["Pixel 9", "Pixel 9 2"]);
        // Paired again from a new address: still two entries.
        put(&mut l, host("Pixel 9", "10.0.0.9:9300", "aa"));
        assert_eq!(l.len(), 2);
        assert!(l.iter().any(|h| h.name == "Pixel 9" && h.remote_id == "aa" && h.addr == "10.0.0.9:9300"));
    }

    #[test]
    fn pairing_again_replaces_the_old_entry() {
        let mut l = vec![host("Mac", "10.0.0.5:9300", "")];
        put(&mut l, host("Mac", "10.0.0.7:9300", "aa"));
        assert_eq!(l.len(), 1);
        put(&mut l, host("Renamed", "10.0.0.7:9300", "cc"));
        assert_eq!(l.len(), 1);
    }
}
