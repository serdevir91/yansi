//! Yansi host: low-latency Mac screen streaming + remote control.
//! Runs as a menu-bar app with a settings window; `--headless` runs without UI.

mod capture;
mod clipboard;
mod input;
mod login;
mod remote;
mod server;
mod state;
mod ui;
mod vt;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use state::{log, HostState};
use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "yansi-host", version, about = "Yansi host: low-latency Mac screen streaming + remote control")]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Start hidden in the menu bar (used by "Start at login").
    #[arg(long)]
    background: bool,
    /// Run only the server, no window or menu-bar icon.
    #[arg(long)]
    headless: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the master key (creates one on first run). Pairing codes are easier.
    Key,
    /// Make a new master key (clients using the old one stop working).
    RotateKey,
    /// Check Screen Recording and Accessibility permissions.
    Check,
    /// Open a 2-minute pairing window in the running host and print the code.
    Pair,
    /// Show the window of the running host.
    Show,
    /// Restart the running host (applies port/address changes made in settings.json).
    Restart,
    /// Debug: capture + encode to an .h264 file without networking.
    Dump {
        path: PathBuf,
        #[arg(long, default_value_t = 5)]
        seconds: u64,
        #[arg(long, default_value_t = 40000)]
        kbps: u32,
        #[arg(long, default_value_t = 60)]
        fps: u32,
        #[arg(long, default_value_t = 0)]
        display: usize,
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
    },
}

/// Read the master key, or make one. Only used by older clients and `yansi-host key`.
pub fn load_or_create_master_key(rotate: bool) -> Result<[u8; 32]> {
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

fn sock_path() -> PathBuf {
    state::data_dir().join("host.sock")
}

/// If another copy runs, ask it to show its window and return true.
fn already_running() -> bool {
    if let Ok(mut s) = UnixStream::connect(sock_path()) {
        let _ = s.write_all(b"show");
        return true;
    }
    false
}

fn listen_for_show(state: Arc<HostState>) {
    let p = sock_path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::remove_file(&p);
    let Ok(l) = UnixListener::bind(&p) else { return };
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 4];
            let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
            if c.read_exact(&mut buf).is_err() {
                continue;
            }
            match &buf {
                b"show" => {
                    state.show_request.store(true, Ordering::SeqCst);
                    state.notify();
                }
                b"rstr" => {
                    log("restart requested");
                    crate::restart();
                }
                b"pair" => {
                    let code = state.start_pairing();
                    let _ = c.write_all(code.as_bytes());
                }
                _ => {}
            }
        }
    });
}

/// Replace this process with a fresh copy (same PID, so launchd keeps tracking it).
pub fn restart() -> ! {
    use std::os::unix::process::CommandExt;
    let _ = std::fs::remove_file(sock_path());
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("yansi-host"));
    let err = std::process::Command::new(exe).exec();
    eprintln!("restart failed: {err}");
    std::process::exit(1);
}

fn main() -> Result<()> {
    let args = Args::parse();
    match &args.cmd {
        Some(Cmd::Key) => {
            println!("{}", proto::key_to_hex(&load_or_create_master_key(false)?));
            return Ok(());
        }
        Some(Cmd::RotateKey) => {
            println!("{}", proto::key_to_hex(&load_or_create_master_key(true)?));
            return Ok(());
        }
        Some(Cmd::Check) => {
            let (screen, ax) = server::check_permissions(true);
            println!("Screen Recording: {}", if screen { "granted" } else { "MISSING" });
            println!("Accessibility:    {}", if ax { "granted" } else { "MISSING" });
            return Ok(());
        }
        Some(Cmd::Pair) => {
            let mut s = UnixStream::connect(sock_path())
                .map_err(|_| anyhow::anyhow!("Yansi Host is not running"))?;
            s.write_all(b"pair")?;
            let mut code = String::new();
            s.set_read_timeout(Some(Duration::from_secs(3)))?;
            s.read_to_string(&mut code)?;
            println!("Pairing code: {} {} (valid for 2 minutes)", &code[..3.min(code.len())], &code[3.min(code.len())..]);
            return Ok(());
        }
        Some(Cmd::Restart) => {
            let mut s = UnixStream::connect(sock_path()).map_err(|_| anyhow::anyhow!("Yansi Host is not running"))?;
            s.write_all(b"rstr")?;
            return Ok(());
        }
        Some(Cmd::Show) => {
            if !already_running() {
                bail!("Yansi Host is not running");
            }
            return Ok(());
        }
        Some(Cmd::Dump { path, seconds, kbps, fps, display, scale }) => {
            return dump(*display, *scale, path, *seconds, *kbps, *fps);
        }
        None => {}
    }

    if already_running() {
        if args.headless {
            bail!("Yansi Host is already running");
        }
        return Ok(());
    }

    let state = HostState::load();
    log(format!("Yansi Host {} starting on {}", env!("CARGO_PKG_VERSION"), state.host_name));
    listen_for_show(state.clone());
    {
        let st = state.clone();
        std::thread::spawn(move || {
            if let Err(e) = server::run(st) {
                log(format!("server stopped: {e:#}"));
            }
        });
    }
    remote::start(state.clone());

    if args.headless {
        let (screen, ax) = server::check_permissions(true);
        if !screen || !ax {
            log("waiting for Screen Recording / Accessibility permission");
        }
        loop {
            std::thread::park();
        }
    }
    // Fresh install: ask macOS once for what is missing (adds Yansi Host to both lists).
    let (screen, ax) = server::check_permissions(false);
    if !screen || !ax {
        server::check_permissions(true);
    }
    ui::run(state, args.background)
}

fn dump(display: usize, scale: f32, path: &PathBuf, seconds: u64, kbps: u32, fps: u32) -> Result<()> {
    let (screen, _) = server::check_permissions(true);
    if !screen {
        bail!("Screen Recording permission missing");
    }
    let display_id = capture::pick_display(display)?.display_id;
    let disp = core_graphics::display::CGDisplay::new(display_id);
    let even = |v: f32| ((v.round() as u32) & !1).max(2);
    let (w, h) = (even(disp.pixels_wide() as f32 * scale), even(disp.pixels_high() as f32 * scale));
    let (tx, rx) = mpsc::channel();
    let enc = Arc::new(vt::Encoder::new(w, h, fps, kbps * 1000, None, tx)?);
    let e2 = enc.clone();
    let first = Arc::new(AtomicBool::new(true));
    let cap = capture::Capture::start(display_id, w, h, fps, true, move |pb| {
        e2.encode(pb, proto::now_us(), first.swap(false, Ordering::SeqCst));
    })?;
    let mut file = std::fs::File::create(path)?;
    let t0 = Instant::now();
    let (mut n, mut bytes, mut lat) = (0u64, 0u64, 0u64);
    while t0.elapsed() < Duration::from_secs(seconds) {
        if let Ok(f) = rx.recv_timeout(Duration::from_millis(100)) {
            lat += proto::now_us().saturating_sub(f.capture_us);
            n += 1;
            bytes += f.data.len() as u64;
            file.write_all(&f.data)?;
        }
    }
    drop(cap);
    println!(
        "{w}x{h}: {n} frames in {seconds}s, {:.1} Mbps, encode latency {:.2} ms avg",
        bytes as f64 * 8.0 / seconds as f64 / 1e6,
        lat as f64 / n.max(1) as f64 / 1000.0
    );
    Ok(())
}
