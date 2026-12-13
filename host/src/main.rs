//! Yansi host: low-latency screen streaming + remote control (macOS; Windows experimental).
//! Runs as a menu-bar / tray app with a settings window; `--headless` runs without UI.
// Release builds on Windows are GUI apps (no console window); CLI commands attach to the
// parent console instead (see platform::sys::attach_console).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod platform;
mod remote;
mod server;
mod state;
mod ui;
mod update;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use platform::{capture, encoder, ipc, sys};
use state::{log, HostState};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "yansi-host", version, about = "Yansi host: low-latency screen streaming + remote control")]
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
    /// Show or hide this computer's on-screen keyboard (what a client's Keyboard button does).
    Osk,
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

/// If another copy runs, ask it to show its window and return true.
fn already_running() -> bool {
    ipc::request(b"show", false).is_ok()
}

fn listen_for_show(state: Arc<HostState>) {
    ipc::listen(move |cmd| match cmd {
        b"show" => {
            state.show_request.store(true, Ordering::SeqCst);
            state.notify();
            // Windows: a hidden eframe window gets no frames, so show it from here.
            platform::ui::wake_window();
            None
        }
        b"rstr" => {
            log("restart requested");
            crate::restart();
        }
        b"pair" => Some(state.start_pairing()),
        _ => None,
    });
}

/// Start a fresh copy of the host and end this one.
pub fn restart() -> ! {
    sys::restart()
}

fn main() -> Result<()> {
    sys::attach_console();
    sys::init_process();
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
            let (screen, ax) = sys::check_permissions(true);
            println!("Screen Recording: {}", if screen { "granted" } else { "MISSING" });
            println!("Accessibility:    {}", if ax { "granted" } else { "MISSING" });
            return Ok(());
        }
        Some(Cmd::Pair) => {
            let code = ipc::request(b"pair", true).map_err(|_| anyhow::anyhow!("Yansi Host is not running"))?;
            println!("Pairing code: {} {} (valid for 2 minutes)", &code[..3.min(code.len())], &code[3.min(code.len())..]);
            return Ok(());
        }
        Some(Cmd::Osk) => {
            platform::osk::toggle_now();
            return Ok(());
        }
        Some(Cmd::Restart) => {
            ipc::request(b"rstr", false).map_err(|_| anyhow::anyhow!("Yansi Host is not running"))?;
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
    update::start(state.clone());

    if args.headless {
        let (screen, ax) = sys::check_permissions(true);
        if !screen || !ax {
            log("waiting for Screen Recording / Accessibility permission");
        }
        loop {
            std::thread::park();
        }
    }
    // Fresh install: ask macOS once for what is missing (adds Yansi Host to both lists).
    let (screen, ax) = sys::check_permissions(false);
    if !screen || !ax {
        sys::check_permissions(true);
    }
    ui::run(state, args.background)
}

fn dump(display: usize, scale: f32, path: &PathBuf, seconds: u64, kbps: u32, fps: u32) -> Result<()> {
    let (screen, _) = sys::check_permissions(true);
    if !screen {
        bail!("Screen Recording permission missing");
    }
    let disp = capture::pick_display_strict(display)?;
    let (w, h) = capture::stream_size(&disp, scale);
    let (tx, rx) = mpsc::channel();
    let enc = Arc::new(encoder::Encoder::new(w, h, fps, kbps * 1000, None, tx)?);
    let e2 = enc.clone();
    let first = Arc::new(AtomicBool::new(true));
    let cap = capture::Capture::start(disp.id, w, h, fps, true, move |frame| {
        e2.encode(&frame, proto::now_us(), first.swap(false, Ordering::SeqCst));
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
