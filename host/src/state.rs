//! Shared host state: settings, paired devices, pairing window, live status, log.

use proto::crypto::MASTER_DEVICE;
use proto::link::PairLink;
use proto::pair::{hex, unhex};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const PAIR_WINDOW: Duration = Duration::from_secs(120);
pub const PAIR_MAX_FAILURES: u32 = 3;

pub use crate::platform::sys::{computer_name, data_dir, write_private};

pub fn master_key_path() -> PathBuf {
    data_dir().join("key")
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub port: u16,
    pub bind: String,
    /// Index into ScreenCaptureKit's display list.
    pub display: usize,
    /// Capture scale, 0.5..=1.0.
    pub scale: f32,
    pub show_cursor: bool,
    /// Packet pacing in Mbit/s (0 = auto).
    pub pace_mbps: u32,
    /// Answer LAN discovery broadcasts.
    pub discovery: bool,
    /// Share clipboard text with the connected device.
    pub clipboard: bool,
    /// Accept paired devices from outside the LAN (iroh: hole punching, relay fallback).
    pub remote_access: bool,
    /// Own iroh relay URL (empty = the public relays).
    pub relay_url: String,
    /// Keep the Mac from sleeping while remote access is on (display may still sleep).
    pub keep_awake: bool,
    /// Install host updates from GitHub by itself while no device is connected (macOS).
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            port: proto::DEFAULT_PORT,
            bind: "0.0.0.0".into(),
            display: 0,
            scale: 1.0,
            show_cursor: false,
            pace_mbps: 0,
            discovery: true,
            clipboard: true,
            remote_access: true,
            relay_url: String::new(),
            keep_awake: true,
            auto_update: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub key: String,
    pub added: u64,
    #[serde(default)]
    pub last_seen: u64,
    /// Which installation this is, to recognise it when it pairs again (empty = older viewer).
    #[serde(default)]
    pub install: String,
}

pub struct Pairing {
    pub code: String,
    pub started: Instant,
    pub failures: u32,
}

impl Pairing {
    pub fn remaining(&self) -> Duration {
        PAIR_WINDOW.saturating_sub(self.started.elapsed())
    }
}

#[derive(Clone)]
pub struct SessionInfo {
    pub id: u32,
    pub device: String,
    pub peer: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub since: Instant,
}

#[derive(Default, Clone)]
pub struct RemoteStatus {
    /// Endpoint id paired devices dial from anywhere.
    pub id: Option<String>,
    pub online: bool,
    /// Home relay in use.
    pub relay: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Status {
    pub remote: RemoteStatus,
    pub listening: Option<String>,
    pub error: Option<String>,
    pub session: Option<SessionInfo>,
    pub stats: String,
    /// Short message for the UI ("Paired with ...").
    pub notice: Option<(String, Instant)>,
}

pub struct HostState {
    pub settings: Mutex<Settings>,
    pub devices: Mutex<Vec<Device>>,
    pub status: Mutex<Status>,
    pub pairing: Mutex<Option<Pairing>>,
    pub log: Mutex<VecDeque<String>>,
    pub repaint: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// Set by the UI to end the current session.
    pub kick: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pub host_name: String,
    /// Another launch asked us to show the window.
    pub show_request: std::sync::atomic::AtomicBool,
    /// Ends `server::run` and remote access (Android: screen sharing was switched off).
    pub stop: std::sync::atomic::AtomicBool,
}

static STATE: OnceLock<Arc<HostState>> = OnceLock::new();

/// The shared state from code without a handle to it (macOS reopen handler).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn global() -> Option<Arc<HostState>> {
    STATE.get().cloned()
}

/// IPv4 addresses of this device, the most likely LAN address first.
pub fn lan_ips() -> Vec<std::net::Ipv4Addr> {
    let mut v: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => Some(v4),
            _ => None,
        })
        .collect();
    proto::link::sort_lan(&mut v);
    v
}

pub fn now_secs() -> u64 {
    proto::now_us() / 1_000_000
}

/// Log to stderr (launchd log file) and to the in-app log.
pub fn log(msg: impl AsRef<str>) {
    let s = proto::now_us() / 1_000_000;
    let line = format!("[{:02}:{:02}:{:02}Z] {}", (s / 3600) % 24, (s / 60) % 60, s % 60, msg.as_ref());
    crate::platform::sys::log_line(&line);
    if let Some(st) = STATE.get() {
        let mut l = st.log.lock().unwrap();
        l.push_back(line);
        while l.len() > 200 {
            l.pop_front();
        }
        drop(l);
        st.notify();
    }
}


/// Add a paired device. When it pairs again its old entry goes. Two devices may have the same
/// name (two phones of one model): the second one gets a number.
fn put_device(devs: &mut Vec<Device>, mut d: Device) {
    devs.retain(|x| {
        if d.install.is_empty() || x.install.is_empty() { x.name != d.name } else { x.install != d.install }
    });
    let base = d.name.clone();
    let mut n = 2;
    while devs.iter().any(|x| x.name == d.name) {
        d.name = format!("{base} {n}");
        n += 1;
    }
    devs.push(d);
}

impl HostState {
    pub fn load() -> Arc<Self> {
        let dir = data_dir();
        let settings = std::fs::read_to_string(dir.join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let devices = std::fs::read_to_string(dir.join("devices.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let st = Arc::new(Self {
            settings: Mutex::new(settings),
            devices: Mutex::new(devices),
            status: Mutex::new(Status::default()),
            pairing: Mutex::new(None),
            log: Mutex::new(VecDeque::new()),
            repaint: Mutex::new(None),
            kick: Mutex::new(None),
            host_name: computer_name(),
            show_request: Default::default(),
            stop: Default::default(),
        });
        let _ = STATE.set(st.clone());
        st
    }

    pub fn notify(&self) {
        if let Some(f) = self.repaint.lock().unwrap().as_ref() {
            f();
        }
    }

    pub fn save_settings(&self) {
        let s = serde_json::to_vec_pretty(&*self.settings.lock().unwrap()).unwrap();
        if let Err(e) = write_private(&data_dir().join("settings.json"), &s) {
            log(format!("cannot save settings: {e}"));
        }
    }

    fn save_devices(&self, devices: &[Device]) {
        let s = serde_json::to_vec_pretty(devices).unwrap();
        if let Err(e) = write_private(&data_dir().join("devices.json"), &s) {
            log(format!("cannot save devices: {e}"));
        }
    }

    /// Key and display name for a device id (the zero id is the master key, if one exists).
    pub fn key_for(&self, id: &[u8; 16]) -> Option<([u8; 32], String)> {
        if *id == MASTER_DEVICE {
            let k = std::fs::read_to_string(master_key_path()).ok()?;
            return proto::parse_key(&k).ok().map(|k| (k, "Master key".into()));
        }
        let idh = hex(id);
        let devs = self.devices.lock().unwrap();
        let d = devs.iter().find(|d| d.id == idh)?;
        Some((unhex::<32>(&d.key)?, d.name.clone()))
    }

    pub fn touch_device(&self, id: &[u8; 16]) {
        let idh = hex(id);
        let mut devs = self.devices.lock().unwrap();
        if let Some(d) = devs.iter_mut().find(|d| d.id == idh) {
            d.last_seen = now_secs();
            let copy = devs.clone();
            drop(devs);
            self.save_devices(&copy);
        }
    }

    /// `install` = the viewer's installation id from the pairing hello (zeros = it sent none).
    pub fn add_device(&self, name: String, id: [u8; 16], key: [u8; 32], install: [u8; 16]) {
        let install = if install == [0; 16] { String::new() } else { hex(&install) };
        let mut devs = self.devices.lock().unwrap();
        put_device(&mut devs, Device { id: hex(&id), name, key: hex(&key), added: now_secs(), last_seen: 0, install });
        let copy = devs.clone();
        drop(devs);
        self.save_devices(&copy);
    }

    pub fn remove_device(&self, id: &str) {
        let mut devs = self.devices.lock().unwrap();
        let name = devs.iter().find(|d| d.id == id).map(|d| d.name.clone());
        devs.retain(|d| d.id != id);
        let copy = devs.clone();
        drop(devs);
        self.save_devices(&copy);
        // Kick it if it is connected right now.
        let connected = self.status.lock().unwrap().session.as_ref().map(|s| s.device.clone());
        if name.is_some() && connected == name {
            self.kick_session();
        }
    }

    pub fn kick_session(&self) {
        if let Some(k) = self.kick.lock().unwrap().as_ref() {
            k();
        }
    }

    pub fn start_pairing(&self) -> String {
        let code = proto::pair::new_code();
        *self.pairing.lock().unwrap() = Some(Pairing { code: code.clone(), started: Instant::now(), failures: 0 });
        log("pairing window opened (2 minutes)");
        self.notify();
        code
    }

    /// Everything a scanner needs to pair with this device now (None = pairing is closed).
    pub fn pair_link(&self) -> Option<PairLink> {
        let code = self.active_code()?;
        Some(PairLink { code, ..self.own_link() })
    }

    /// How this device can be reached, without a pairing code.
    pub fn own_link(&self) -> PairLink {
        let set = self.settings.lock().unwrap().clone();
        let mut ips = lan_ips();
        if let Ok(std::net::IpAddr::V4(ip)) = set.bind.parse::<std::net::IpAddr>() {
            if !ip.is_unspecified() {
                ips = if ip.is_loopback() { Vec::new() } else { vec![ip] };
            }
        }
        let remote_id = if set.remote_access { self.status.lock().unwrap().remote.id.clone().unwrap_or_default() } else { String::new() };
        PairLink {
            name: self.host_name.clone(),
            addrs: ips.iter().map(|ip| format!("{ip}:{}", set.port)).collect(),
            remote_id,
            ..Default::default()
        }
    }

    pub fn cancel_pairing(&self) {
        *self.pairing.lock().unwrap() = None;
        self.notify();
    }

    /// The active code, or None if pairing is closed or expired.
    pub fn active_code(&self) -> Option<String> {
        let mut p = self.pairing.lock().unwrap();
        if p.as_ref().is_some_and(|p| p.remaining().is_zero()) {
            *p = None;
        }
        p.as_ref().map(|p| p.code.clone())
    }

    pub fn pairing_failed(&self) {
        let mut p = self.pairing.lock().unwrap();
        if let Some(pg) = p.as_mut() {
            pg.failures += 1;
            if pg.failures >= PAIR_MAX_FAILURES {
                *p = None;
                drop(p);
                self.set_notice("Pairing stopped after 3 wrong codes. Start again.");
                return;
            }
        }
        drop(p);
        self.set_notice("A device entered a wrong code.");
    }

    pub fn set_notice(&self, s: impl Into<String>) {
        self.status.lock().unwrap().notice = Some((s.into(), Instant::now()));
        self.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_name_devices() {
        let dev = |id: &str, install: &str| Device { id: id.into(), name: "Pixel 9".into(), key: String::new(), added: 0, last_seen: 0, install: install.into() };
        let mut l = vec![dev("1", "aa")];
        // Another phone of the same model.
        put_device(&mut l, dev("2", "bb"));
        assert_eq!(l.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Pixel 9", "Pixel 9 2"]);
        // The first one again: only its old entry goes.
        put_device(&mut l, dev("3", "aa"));
        assert_eq!(l.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["2", "3"]);
        // An older viewer sends no id: same name = same device, as before.
        let mut l = vec![dev("1", "")];
        put_device(&mut l, dev("2", ""));
        assert_eq!(l.len(), 1);
    }
}
