//! Shared host state: settings, paired devices, pairing window, live status, log.

use proto::crypto::MASTER_DEVICE;
use proto::pair::{hex, unhex};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const PAIR_WINDOW: Duration = Duration::from_secs(120);
pub const PAIR_MAX_FAILURES: u32 = 3;

pub fn data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/Yansi")
}

pub fn master_key_path() -> PathBuf {
    data_dir().join("key")
}

pub fn write_private(path: &PathBuf, data: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(tmp, path)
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
}

static STATE: OnceLock<Arc<HostState>> = OnceLock::new();

pub fn global() -> Option<Arc<HostState>> {
    STATE.get().cloned()
}

pub fn now_secs() -> u64 {
    proto::now_us() / 1_000_000
}

/// Log to stderr (launchd log file) and to the in-app log.
pub fn log(msg: impl AsRef<str>) {
    let s = proto::now_us() / 1_000_000;
    let line = format!("[{:02}:{:02}:{:02}Z] {}", (s / 3600) % 24, (s / 60) % 60, s % 60, msg.as_ref());
    eprintln!("{line}");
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

pub fn computer_name() -> String {
    std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mac".into())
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

    pub fn add_device(&self, name: String, id: [u8; 16], key: [u8; 32]) {
        let mut devs = self.devices.lock().unwrap();
        // Same name again (re-pair): keep the list tidy and drop the old entry.
        devs.retain(|d| d.name != name);
        devs.push(Device { id: hex(&id), name, key: hex(&key), added: now_secs(), last_seen: 0 });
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
