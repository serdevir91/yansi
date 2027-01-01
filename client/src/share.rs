//! "Share this computer's screen": that is Yansi Host, a separate program. Open it if it is
//! installed here, else its download page.

use std::path::PathBuf;
use std::process::Command;

/// Product page with the downloads for every system.
pub const PAGE: &str = "https://erdevirlabs.com/apps/yansi/";

pub fn host_path() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let found: Vec<Option<PathBuf>> = if cfg!(windows) {
        vec![
            env("LOCALAPPDATA").map(|d| d.join("Programs").join("Yansi Host").join("yansi-host.exe")),
            Some(crate::config::exe_dir().join("yansi-host.exe")),
        ]
    } else {
        vec![env("HOME").map(|h| h.join("Applications/Yansi Host.app")), Some("/Applications/Yansi Host.app".into())]
    };
    found.into_iter().flatten().find(|p| p.exists())
}

pub fn open_host() -> Result<(), String> {
    let r = match host_path() {
        // A second launch makes the running host show its window.
        Some(p) if cfg!(windows) => Command::new(p).spawn(),
        Some(p) => Command::new("/usr/bin/open").arg(p).spawn(),
        None if cfg!(windows) => Command::new("cmd").args(["/C", "start", "", PAGE]).spawn(),
        None => Command::new("/usr/bin/open").arg(PAGE).spawn(),
    };
    r.map(|_| ()).map_err(|e| format!("Could not open Yansi Host: {e}"))
}
