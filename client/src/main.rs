//! Yansi client: shows a Yansi host's screen and forwards mouse/keyboard.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod keymap;
mod net;
mod render;
mod setup;

use anyhow::{Context, Result};
use clap::Parser;
use net::{Conn, Options, Stats};
use proto::msg::{Msg, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use render::{Renderer, YuvFrame};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

#[derive(Parser, Clone)]
#[command(name = "yansi", about = "Yansi client: low-latency remote control of a Mac")]
struct Args {
    /// Host address (ip, ip:port or name). Falls back to yansi.cfg next to the program.
    host: Option<String>,
    /// Pairing key (64 hex chars, from `yansi-host key`).
    #[arg(long, env = "YANSI_KEY")]
    key: Option<String>,
    /// Video bitrate in Mbit/s.
    #[arg(long)]
    bitrate: Option<u32>,
    /// Frame rate cap.
    #[arg(long)]
    fps: Option<u16>,
    /// Forward error correction overhead in percent (0 disables).
    #[arg(long)]
    fec: Option<u8>,
    /// Only watch, never send input.
    #[arg(long)]
    view_only: bool,
    /// Wait for vertical sync (smoother, +1 frame latency).
    #[arg(long)]
    vsync: bool,
    /// Swap Ctrl and Cmd (Windows habits: Ctrl+C acts as Cmd+C).
    #[arg(long)]
    swap_ctrl_cmd: bool,
    /// Swap the two ISO keys (< > and the key under Esc) if they come out wrong.
    #[arg(long)]
    iso_swap: bool,
    /// Start fullscreen.
    #[arg(long)]
    fullscreen: bool,
    /// Debug: drop this percent of video packets.
    #[arg(long, default_value_t = 0)]
    drop_pct: u8,
}

/// Settings from `yansi.cfg` (key=value lines) next to the executable.
fn apply_config_file(a: &mut Args) {
    let dir = setup::exe_dir();
    for name in setup::CONFIG_NAMES {
        if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
            apply_config_text(a, &text);
        }
    }
}

fn apply_config_text(a: &mut Args, text: &str) {
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim().to_string();
        if v.is_empty() || v.contains("PASTE") {
            continue; // untouched template value
        }
        match k.trim() {
            "host" if a.host.is_none() => a.host = Some(v),
            "key" if a.key.is_none() => a.key = Some(v),
            "bitrate" if a.bitrate.is_none() => a.bitrate = v.parse().ok(),
            "fps" if a.fps.is_none() => a.fps = v.parse().ok(),
            "fec" if a.fec.is_none() => a.fec = v.parse().ok(),
            "swap_ctrl_cmd" => a.swap_ctrl_cmd |= v == "true" || v == "1",
            "iso_swap" => a.iso_swap |= v == "true" || v == "1",
            "fullscreen" => a.fullscreen |= v == "true" || v == "1",
            "vsync" => a.vsync |= v == "true" || v == "1",
            _ => {}
        }
    }
}

enum UserEvent {
    Frame,
    Closed,
}

struct App {
    args: Args,
    conn: Option<Conn>,
    ctrl: Sender<Msg>,
    stats: Arc<Stats>,
    latest: Arc<Mutex<Option<YuvFrame>>>,
    renderer: Option<Renderer>,
    host_size: (u32, u32),
    // stats
    shown: u64,
    lat_sum_us: i64,
    dec_sum_us: u64,
    stat_t: Instant,
    last_rx_bytes: u64,
    last_lost: u64,
    last_fec: u64,
    mods_down: [bool; 3], // ctrl, alt, shift (for hotkeys)
    error: Option<String>,
}

impl App {
    fn send(&self, m: Msg) {
        if !self.args.view_only {
            let _ = self.ctrl.send(m);
        }
    }

    fn hotkey(&self) -> bool {
        self.mods_down.iter().all(|&m| m)
    }

    fn update_title(&mut self) {
        let secs = self.stat_t.elapsed().as_secs_f64();
        if secs < 1.0 {
            return;
        }
        let rx = self.stats.rx_bytes.load(Ordering::Relaxed);
        let lost = self.stats.frames_lost.load(Ordering::Relaxed);
        let fec = self.stats.fec_recovered.load(Ordering::Relaxed);
        let rtt = self.stats.rtt_us.load(Ordering::Relaxed) as f64 / 1000.0;
        let fps = self.shown as f64 / secs;
        let mbps = (rx - self.last_rx_bytes) as f64 * 8.0 / secs / 1e6;
        let lat = if self.shown > 0 { self.lat_sum_us as f64 / self.shown as f64 / 1000.0 } else { 0.0 };
        let dec = if self.shown > 0 { self.dec_sum_us as f64 / self.shown as f64 / 1000.0 } else { 0.0 };
        let title = format!(
            "Yansi  {}x{}  {fps:.0} fps  {mbps:.1} Mbps  rtt {rtt:.1} ms  latency ~{lat:.0} ms  decode {dec:.1} ms  fec {}  lost {}",
            self.host_size.0,
            self.host_size.1,
            fec - self.last_fec,
            lost - self.last_lost
        );
        println!("{title}");
        if let Some(r) = &self.renderer {
            r.window.set_title(&title);
        }
        self.stat_t = Instant::now();
        self.shown = 0;
        self.lat_sum_us = 0;
        self.dec_sum_us = 0;
        self.last_rx_bytes = rx;
        self.last_lost = lost;
        self.last_fec = fec;
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let (w, h) = self.host_size;
        let mut attrs = Window::default_attributes()
            .with_title("Yansi")
            .with_inner_size(winit::dpi::PhysicalSize::new(w.min(1600), h.min(900)));
        if self.args.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = Arc::new(el.create_window(attrs).expect("window"));
        match Renderer::new(window, self.args.vsync) {
            Ok(r) => self.renderer = Some(r),
            Err(e) => {
                self.error = Some(format!("GPU init failed: {e:#}"));
                el.exit();
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Frame => {
                if let Some(r) = &self.renderer {
                    r.window.request_redraw();
                }
            }
            UserEvent::Closed => {
                self.error = Some("connection to host lost".into());
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(s.width, s.height);
                    r.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                let frame = self.latest.lock().unwrap().take();
                let Some(r) = &mut self.renderer else { return };
                if let Some(f) = frame {
                    r.upload(&f);
                    r.draw();
                    let off = self.stats.clock_offset_us.load(Ordering::Relaxed);
                    let capture_client = f.capture_us as i64 - off;
                    self.lat_sum_us += proto::now_us() as i64 - capture_client;
                    self.dec_sum_us += f.decode_us;
                    self.shown += 1;
                } else {
                    r.draw();
                }
                self.update_title();
            }
            WindowEvent::Focused(false) => {
                self.mods_down = [false; 3];
                self.send(Msg::ReleaseAll);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let Some(r) = &self.renderer else { return };
                let (x, y, w, h) = r.video_rect();
                let nx = (position.x as f32 - x) / w;
                let ny = (position.y as f32 - y) / h;
                if (0.0..=1.0).contains(&nx) && (0.0..=1.0).contains(&ny) {
                    self.send(Msg::MouseMove { x: nx, y: ny });
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    MouseButton::Left => BTN_LEFT,
                    MouseButton::Right => BTN_RIGHT,
                    MouseButton::Middle => BTN_MIDDLE,
                    _ => return,
                };
                self.send(Msg::MouseButton { button: b, down: state == ElementState::Pressed });
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => self.send(Msg::Scroll { dx: x, dy: y, pixels: false }),
                MouseScrollDelta::PixelDelta(p) => {
                    self.send(Msg::Scroll { dx: p.x as f32, dy: p.y as f32, pixels: true })
                }
            },
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let down = event.state == ElementState::Pressed;
                match code {
                    KeyCode::ControlLeft | KeyCode::ControlRight => self.mods_down[0] = down,
                    KeyCode::AltLeft | KeyCode::AltRight => self.mods_down[1] = down,
                    KeyCode::ShiftLeft | KeyCode::ShiftRight => self.mods_down[2] = down,
                    _ => {}
                }
                // Client hotkeys: Ctrl+Alt+Shift + F (fullscreen) / Q (quit).
                if down && self.hotkey() {
                    match code {
                        KeyCode::KeyF => {
                            if let Some(r) = &self.renderer {
                                let fs = r.window.fullscreen().is_some();
                                r.window.set_fullscreen(if fs { None } else { Some(Fullscreen::Borderless(None)) });
                            }
                            return;
                        }
                        KeyCode::KeyQ => {
                            self.send(Msg::ReleaseAll);
                            el.exit();
                            return;
                        }
                        _ => {}
                    }
                }
                let Some(mut mac) = keymap::mac_keycode(code) else { return };
                if self.args.swap_ctrl_cmd {
                    mac = keymap::swap_ctrl_cmd(mac);
                }
                if self.args.iso_swap {
                    mac = keymap::iso_swap(mac);
                }
                self.send(Msg::Key { keycode: mac, down });
            }
            _ => {}
        }
    }
}

fn spawn_decoder(conn_frames: std::sync::mpsc::Receiver<proto::fec::Frame>, ctrl: Sender<Msg>, latest: Arc<Mutex<Option<YuvFrame>>>, proxy: EventLoopProxy<UserEvent>, stats: Arc<Stats>) {
    std::thread::spawn(move || {
        use openh264::formats::YUVSource;
        net::boost_thread();
        let mut dec = match openh264::decoder::Decoder::new() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("decoder init failed: {e}");
                let _ = proxy.send_event(UserEvent::Closed);
                return;
            }
        };
        let mut last_err_kf = Instant::now() - Duration::from_secs(1);
        loop {
            let f = match conn_frames.recv_timeout(Duration::from_millis(500)) {
                Ok(f) => f,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if stats.closed.load(Ordering::SeqCst) {
                        let _ = proxy.send_event(UserEvent::Closed);
                        return;
                    }
                    continue;
                }
                Err(_) => {
                    let _ = proxy.send_event(UserEvent::Closed);
                    return;
                }
            };
            let t = Instant::now();
            match dec.decode(&f.data) {
                Ok(Some(yuv)) => {
                    let (w, h) = yuv.dimensions();
                    let (ys, us, _vs) = yuv.strides();
                    let frame = YuvFrame {
                        width: w as u32,
                        height: h as u32,
                        y: yuv.y().to_vec(),
                        u: yuv.u().to_vec(),
                        v: yuv.v().to_vec(),
                        y_stride: ys as u32,
                        uv_stride: us as u32,
                        capture_us: f.capture_us,
                        decode_us: t.elapsed().as_micros() as u64,
                    };
                    *latest.lock().unwrap() = Some(frame);
                    if proxy.send_event(UserEvent::Frame).is_err() {
                        return;
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    if last_err_kf.elapsed() > Duration::from_millis(250) {
                        eprintln!("decode error: {e}");
                        last_err_kf = Instant::now();
                        let _ = ctrl.send(Msg::RequestKeyframe);
                    }
                }
            }
        }
    });
}

fn run() -> Result<()> {
    let mut args = Args::parse();
    apply_config_file(&mut args);
    let key_ok = args.key.as_deref().is_some_and(|k| proto::parse_key(k).is_ok());
    if args.host.is_none() || !key_ok {
        let (h, k) = setup::run(args.host.clone(), args.key.clone())?;
        args.host = Some(h);
        args.key = Some(k);
    }
    let host = args.host.clone().context("no host")?;
    let key = proto::parse_key(args.key.as_deref().context("no key")?)?;
    let opts = Options {
        bitrate_kbps: args.bitrate.unwrap_or(40) * 1000,
        fps: args.fps.unwrap_or(60),
        fec_pct: args.fec.unwrap_or(10),
        view_only: args.view_only,
        drop_pct: args.drop_pct,
    };
    let mut conn = net::connect(&host, &key, &opts)?;
    println!("connected to {host}: {}x{}", conn.width, conn.height);

    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let latest = Arc::new(Mutex::new(None));
    let frames = std::mem::replace(&mut conn.frames, std::sync::mpsc::channel().1);
    spawn_decoder(frames, conn.ctrl.clone(), latest.clone(), event_loop.create_proxy(), conn.stats.clone());
    let mut app = App {
        args: args.clone(),
        ctrl: conn.ctrl.clone(),
        stats: conn.stats.clone(),
        host_size: (conn.width, conn.height),
        conn: Some(conn),
        latest,
        renderer: None,
        shown: 0,
        lat_sum_us: 0,
        dec_sum_us: 0,
        stat_t: Instant::now(),
        last_rx_bytes: 0,
        last_lost: 0,
        last_fec: 0,
        mods_down: [false; 3],
        error: None,
    };
    event_loop.run_app(&mut app)?;
    let _ = app.ctrl.send(Msg::ReleaseAll);
    drop(app.conn.take());
    std::thread::sleep(Duration::from_millis(50));
    if let Some(e) = app.error {
        anyhow::bail!(e);
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("yansi: {e:#}");
        #[cfg(windows)]
        message_box(&format!("{e:#}"));
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn message_box(text: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, flags: u32) -> i32;
    }
    let w = |s: &str| OsStr::new(s).encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), w(text).as_ptr(), w("Yansi").as_ptr(), 0x10);
    }
}
