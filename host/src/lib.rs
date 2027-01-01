//! Yansi host as a library: the desktop app (main.rs) and the Android app (android/rust) share
//! the server, pairing and remote access; `platform` holds what differs per system.

pub mod platform;
pub mod remote;
pub mod server;
pub mod state;
#[cfg(not(target_os = "android"))]
pub mod ui;
#[cfg(not(target_os = "android"))]
pub mod update;

/// Start a fresh copy of the host and end this one.
#[cfg(not(target_os = "android"))]
pub fn restart() -> ! {
    platform::sys::restart()
}

/// Read the master key, or make one. Only used by older clients and `yansi-host key`.
pub fn load_or_create_master_key(rotate: bool) -> anyhow::Result<[u8; 32]> {
    let p = state::master_key_path();
    if !rotate {
        if let Ok(s) = std::fs::read_to_string(&p) {
            return proto::parse_key(&s);
        }
    }
    let key = proto::crypto::random_nonce();
    state::write_private(&p, proto::key_to_hex(&key).as_bytes())?;
    Ok(key)
}
