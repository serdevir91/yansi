//! First-run setup: finds Yansi hosts on the LAN, asks for the pairing key in a console
//! window and saves both to yansi.cfg next to the program.

use anyhow::{bail, Context, Result};
use proto::fec::{DISCOVER_LEN, KIND_ANNOUNCE, KIND_DISCOVER};
use std::io::{BufRead, Write};
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Config files tried in order. Windows hides extensions by default, so a renamed
/// "yansi.cfg.example" or a "yansi.cfg.txt" made in Notepad is accepted too.
pub const CONFIG_NAMES: [&str; 3] = ["yansi.cfg", "yansi.cfg.txt", "yansi.cfg.example"];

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

/// True if `h` (host or host:port) resolves to an address.
fn resolvable(h: &str) -> bool {
    use std::net::ToSocketAddrs;
    let with_port = if h.contains(':') { h.to_string() } else { format!("{h}:{}", proto::DEFAULT_PORT) };
    h.contains('.') && with_port.to_socket_addrs().map(|mut a| a.next().is_some()).unwrap_or(false)
}

fn prompt(text: &str) -> Result<String> {
    print!("{text}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        bail!("setup cancelled");
    }
    Ok(line.trim().to_string())
}

/// Write host/key into yansi.cfg, keeping any other settings already there.
fn save(path: &Path, host: &str, key: &str) -> Result<()> {
    let mut lines: Vec<String> = std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| {
            let k = l.split('=').next().unwrap_or("").trim();
            k != "host" && k != "key"
        })
        .map(String::from)
        .collect();
    if lines.is_empty() {
        lines = vec![
            "# Yansi client settings (command-line arguments override these)".into(),
            "bitrate=50".into(),
            "fps=60".into(),
            "fec=10".into(),
            format!("swap_ctrl_cmd={}", cfg!(windows)),
            "fullscreen=false".into(),
            "vsync=false".into(),
        ];
    }
    let mut out = format!("host={host}\nkey={key}\n");
    for l in lines {
        out.push_str(&l);
        out.push('\n');
    }
    std::fs::write(path, out).with_context(|| format!("cannot write {}", path.display()))
}

/// Ask for whatever is missing. Returns (host, key).
pub fn run(host: Option<String>, key: Option<String>) -> Result<(String, String)> {
    #[cfg(windows)]
    let _console = Console::open();
    println!("=== Yansi setup ===\n");

    let host = match host {
        Some(h) => h,
        None => {
            println!("Looking for Macs running Yansi Host on this network...");
            let found = discover(proto::DEFAULT_PORT, Duration::from_millis(1500));
            if found.is_empty() {
                println!("None found (the Mac firewall may block discovery).");
                loop {
                    let h = prompt("Mac IP address (System Settings > Wi-Fi > Details): ")?;
                    if resolvable(&h) {
                        break h;
                    }
                    println!("Not a valid address, e.g. 192.168.1.20");
                }
            } else {
                for (i, (a, n)) in found.iter().enumerate() {
                    println!("  {}) {n}  ({})", i + 1, a.ip());
                }
                loop {
                    let c = prompt("Choose a number, or type an IP address: ")?;
                    if let Ok(i) = c.parse::<usize>() {
                        if (1..=found.len()).contains(&i) {
                            break found[i - 1].0.ip().to_string();
                        }
                    } else if resolvable(&c) {
                        break c;
                    } else {
                        println!("Not a valid choice or address.");
                    }
                }
            }
        }
    };

    let key = match key {
        Some(k) if proto::parse_key(&k).is_ok() => k,
        _ => {
            println!("\nOn the Mac, open Terminal and run:");
            println!("  \"$HOME/Applications/Yansi Host.app/Contents/MacOS/yansi-host\" key");
            println!("Copy the 64-character key and paste it here (right-click pastes).");
            loop {
                let k = prompt("Pairing key: ")?.replace(' ', "");
                if proto::parse_key(&k).is_ok() {
                    break k;
                }
                println!("That is not a valid key (64 characters, 0-9 and a-f). Try again.");
            }
        }
    };

    let path = exe_dir().join("yansi.cfg");
    match save(&path, &host, &key) {
        Ok(()) => println!("\nSaved to {}. Connecting...", path.display()),
        Err(e) => println!("\nCould not save settings ({e:#}); they are used for this run only."),
    }
    std::thread::sleep(Duration::from_millis(800));
    Ok((host, key))
}

/// A console window for the setup questions (the release exe has none of its own).
#[cfg(windows)]
struct Console(bool);

#[cfg(windows)]
impl Console {
    fn open() -> Self {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AllocConsole() -> i32;
        }
        Self(unsafe { AllocConsole() } != 0)
    }
}

#[cfg(windows)]
impl Drop for Console {
    fn drop(&mut self) {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn FreeConsole() -> i32;
        }
        if self.0 {
            unsafe { FreeConsole() };
        }
    }
}
