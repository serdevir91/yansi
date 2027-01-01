//! Yansi client: shows a Yansi host's screen and forwards mouse/keyboard.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
mod keymap;
mod render;
mod share;
mod ui;
mod update;
#[cfg(windows)]
mod winhook;

use anyhow::Result;
use clap::Parser;
use config::{Config, SavedHost};
use clientcore::net::{self, Conn, Options, Stats};
use proto::msg::{Msg, BTN_BACK, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use render::{Renderer, UiPaint, YuvFrame};
use std::net::SocketAddr;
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
#[command(name = "yansi", version, about = "Yansi: see and control your other computers and phones")]
struct Args {
    /// Connect to this device right away (a saved name or address), or pair with a pairing link.
    host: Option<String>,
    /// Pair with HOST using the 6-digit code it shows, then connect.
    #[arg(long)]
    code: Option<String>,
    /// Connect with a master key (64 hex chars) instead of a pairing.
    #[arg(long, env = "YANSI_KEY", hide_env_values = true)]
    key: Option<String>,
    /// Debug: drop this percent of video packets.
    #[arg(long, default_value_t = 0, hide = true)]
    drop_pct: u8,
    /// Install the latest release from GitHub (if newer) and exit.
    #[arg(long)]
    update: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum Hotkey {
    Menu,
    Fullscreen,
    Disconnect,
}

pub enum UserEvent {
    Frame,
    Hotkey(Hotkey),
    Closed(u64),
    Connected(u64, std::result::Result<Conn, String>),
    Paired(std::result::Result<SavedHost, String>),
    Discovered(Vec<(SocketAddr, String)>),
    /// Update checker state changed.
    Update,
}

pub struct Session {
    pub conn: Conn,
    pub sid: u64,
    pub name: String,
    pub started: Instant,
    pub we_went_fullscreen: bool,
}

#[derive(Default, Clone)]
pub struct Live {
    pub fps: f64,
    pub mbps: f64,
    pub rtt_ms: f64,
    pub latency_ms: f64,
    pub decode_ms: f64,
    pub lost: u64,
    pub fec: u64,
}

pub struct PairDialog {
    pub name: String,
    pub addr: String,
    pub code: String,
    pub busy: bool,
    pub error: Option<String>,
    pub focus: bool,
}

/// Things the UI asks the app to do after the egui pass.
pub enum Action {
    Connect(usize),
    CancelConnect,
    Forget(usize),
    OpenPair { name: String, addr: String },
    SubmitPair,
    Discover,
    /// Open Yansi Host, or where to get it.
    ShareThisComputer,
    /// Press and release a key on the other side (phone buttons).
    Tap(u16),
    Disconnect,
    SetBitrate(u32),
    ToggleFullscreen,
    CloseMenu,
    SaveConfig,
}

pub struct App {
    pub cfg: Config,
    args: Args,
    renderer: Option<Renderer>,
    egui_ctx: egui::Context,
    egui_state: Option<egui_winit::State>,
    proxy: EventLoopProxy<UserEvent>,
    sid: u64,
    pub session: Option<Session>,
    /// (generation, Mac name) while a connect runs.
    pub connecting: Option<(u64, String)>,
    latest: Arc<Mutex<Option<YuvFrame>>>,
    // launcher state
    pub discovered: Vec<(SocketAddr, String)>,
    pub discovering: bool,
    last_discover: Instant,
    pub add_addr: String,
    pub pair: Option<PairDialog>,
    pub banner: Option<(String, bool)>, // (text, is_error)
    pub confirm_forget: Option<usize>,
    pub show_settings: bool,
    pub actions: Vec<Action>,
    pub updater: update::Updater,
    // streaming overlay
    pub menu_open: bool,
    pub hint_until: Instant,
    pub live: Live,
    next_repaint: Option<Instant>,
    // stats
    shown: u64,
    lat_sum_us: i64,
    dec_sum_us: u64,
    stat_t: Instant,
    last_rx_bytes: u64,
    last_lost: u64,
    last_fec: u64,
    mods_down: [bool; 3], // ctrl, alt, shift (for hotkeys)
    /// Cmd / Win held (to tell shortcuts from text).
    super_down: bool,
    last_inbox: Instant,
    /// Yansi Host is installed on this computer.
    pub host_here: bool,
    /// Windows keyboard hook installed / currently routing keys to the Mac.
    hook_ok: bool,
    hook_on: Option<(bool, bool)>,
    /// Mouse buttons currently held over the stream (drag in progress).
    buttons_held: u8,
}

impl App {
    fn send(&self, m: Msg) {
        if let Some(s) = &self.session {
            if !self.cfg.settings.view_only {
                let _ = s.conn.ctrl.send(m);
            }
        }
    }

    fn hotkey(&self) -> bool {
        self.mods_down.iter().all(|&m| m)
    }

    /// egui is drawn (and gets input) in the launcher and while the in-stream menu is open.
    fn ui_interactive(&self) -> bool {
        self.session.is_none() || self.menu_open
    }

    fn ui_visible(&self) -> bool {
        self.ui_interactive() || Instant::now() < self.hint_until
    }

    fn window(&self) -> Option<Arc<Window>> {
        self.renderer.as_ref().map(|r| r.window.clone())
    }

    fn redraw(&self) {
        if let Some(r) = &self.renderer {
            r.window.request_redraw();
        }
    }

    fn discover(&mut self) {
        if self.discovering {
            return;
        }
        self.discovering = true;
        self.last_discover = Instant::now();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let found = config::discover(proto::DEFAULT_PORT, Duration::from_millis(1200));
            let _ = proxy.send_event(UserEvent::Discovered(found));
        });
    }

    fn start_connect(&mut self, h: SavedHost) {
        let Some(key) = h.key() else {
            self.banner = Some(("This saved device has a broken key. Forget it and pair again.".into(), true));
            return;
        };
        self.sid += 1;
        let sid = self.sid;
        self.connecting = Some((sid, h.name.clone()));
        self.banner = None;
        let s = &self.cfg.settings;
        let opts = Options {
            bitrate_kbps: s.bitrate_mbps * 1000,
            fps: s.fps,
            fec_pct: s.fec_pct,
            view_only: s.view_only,
            drop_pct: self.args.drop_pct,
            remote_kbps: s.remote_mbps.max(1) * 1000,
            relay: s.relay_url.clone(),
        };
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let t = net::Target { lan: &h.addr, remote_id: &h.remote_id, relay: &opts.relay };
            let r = net::connect(&t, &key, &h.device_id(), &opts).map_err(|e| format!("{e:#}"));
            let _ = proxy.send_event(UserEvent::Connected(sid, r));
        });
        self.redraw();
    }

    fn submit_pair(&mut self) {
        let Some(p) = &mut self.pair else { return };
        if p.busy {
            return;
        }
        p.busy = true;
        p.error = None;
        let (addr, code, name) = (p.addr.clone(), p.code.clone(), config::device_name());
        let relay = self.cfg.settings.relay_url.clone();
        let proxy = self.proxy.clone();
        let install = proto::pair::unhex::<16>(&self.cfg.install_id).unwrap_or_default();
        std::thread::spawn(move || {
            let r = pair_with(&addr, &code, &name, &relay, &install)
                .map_err(|e| {
                    let t = format!("{e:#}");
                    if t.contains("wrong code") || t.contains("code") && t.contains("wrong") {
                        "Wrong code. Check the code on the other device and try again.".to_string()
                    } else if t.contains("6 digits") {
                        "The code has 6 digits.".to_string()
                    } else {
                        format!("Pairing failed. Make sure the other device shows a pairing code. ({t})")
                    }
                });
            let _ = proxy.send_event(UserEvent::Paired(r));
        });
    }

    /// Ask for the code, or pair right away when `addr` is a whole pairing link.
    fn open_pair(&mut self, name: String, addr: String) {
        let mut d = PairDialog { name, addr, code: String::new(), busy: false, error: None, focus: true };
        if proto::link::is_link(&d.addr) {
            match proto::link::PairLink::parse(&d.addr) {
                Ok(l) => {
                    d.name = l.name;
                    d.code = l.code;
                    d.focus = false;
                    self.pair = Some(d);
                    self.add_addr.clear();
                    self.submit_pair();
                }
                Err(e) => self.banner = Some((format!("{e:#}"), true)),
            }
            return;
        }
        self.pair = Some(d);
    }

    /// The other side is a phone: type text, show phone buttons.
    pub fn phone(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.conn.android.load(Ordering::Relaxed))
    }

    /// Phones that scanned this computer's code and let it open their screen.
    fn import_inbox(&mut self) {
        self.last_inbox = Instant::now();
        let new = self.cfg.import_inbox();
        if let Some(n) = new.last() {
            self.banner = Some((format!("{n} can be opened here while it shares its screen."), false));
            self.redraw();
        }
    }

    fn end_session(&mut self, banner: Option<(String, bool)>) {
        if let Some(s) = self.session.take() {
            s.conn.close();
            if s.we_went_fullscreen {
                if let Some(w) = self.window() {
                    w.set_fullscreen(None);
                }
            }
        }
        self.menu_open = false;
        self.mods_down = [false; 3];
        self.buttons_held = 0;
        if let Some(r) = &mut self.renderer {
            r.clear_video();
            r.window.set_title("Yansi");
            r.window.set_cursor_visible(true);
        }
        if banner.is_some() {
            self.banner = banner;
        }
        self.redraw();
    }

    fn toggle_fullscreen(&mut self) {
        if let Some(w) = self.window() {
            let fs = w.fullscreen().is_some();
            w.set_fullscreen(if fs { None } else { Some(Fullscreen::Borderless(None)) });
            if !fs {
                self.hint_until = Instant::now() + Duration::from_secs(4);
            }
            if let Some(s) = &mut self.session {
                s.we_went_fullscreen = !fs;
            }
        }
    }

    fn set_menu(&mut self, open: bool) {
        if self.menu_open == open {
            return;
        }
        self.menu_open = open;
        // The Mac must not keep keys pressed while we talk to the menu.
        if open {
            if let Some(s) = &self.session {
                let _ = s.conn.ctrl.send(Msg::ReleaseAll);
            }
        }
        self.mods_down = [false; 3];
        self.buttons_held = 0;
        self.redraw();
    }

    fn run_actions(&mut self) {
        let actions = std::mem::take(&mut self.actions);
        for a in actions {
            match a {
                Action::Connect(i) => {
                    if let Some(h) = self.cfg.hosts.get(i).cloned() {
                        self.start_connect(h);
                    }
                }
                Action::CancelConnect => {
                    self.sid += 1;
                    self.connecting = None;
                }
                Action::Forget(i) => {
                    if i < self.cfg.hosts.len() {
                        self.cfg.hosts.remove(i);
                        self.cfg.save();
                    }
                    self.confirm_forget = None;
                }
                Action::OpenPair { name, addr } => {
                    self.open_pair(name, addr);
                }
                Action::ShareThisComputer => {
                    if let Err(e) = share::open_host() {
                        self.banner = Some((e, true));
                    }
                }
                Action::Tap(keycode) => {
                    self.send(Msg::Key { keycode, down: true });
                    self.send(Msg::Key { keycode, down: false });
                }
                Action::SubmitPair => self.submit_pair(),
                Action::Discover => self.discover(),
                Action::Disconnect => self.end_session(None),
                Action::SetBitrate(kbps) => self.send_ctrl(Msg::SetBitrate { kbps }),
                Action::ToggleFullscreen => self.toggle_fullscreen(),
                Action::CloseMenu => self.set_menu(false),
                Action::SaveConfig => self.cfg.save(),
            }
        }
    }

    /// Control messages that are allowed even in view-only mode.
    fn send_ctrl(&self, m: Msg) {
        if let Some(s) = &self.session {
            let _ = s.conn.ctrl.send(m);
        }
    }

    fn update_stats(&mut self) {
        let Some(s) = &self.session else { return };
        let secs = self.stat_t.elapsed().as_secs_f64();
        if secs < 1.0 {
            return;
        }
        // Remember how to reach this Mac from anywhere.
        let rid = s.conn.remote_id.lock().unwrap().clone();
        if let Some(rid) = rid {
            let name = s.name.clone();
            if let Some(h) = self.cfg.hosts.iter_mut().find(|h| h.name == name) {
                if h.remote_id != rid {
                    h.remote_id = rid;
                    self.cfg.save();
                }
            }
        }
        // A phone that was turned sends another shape than it announced.
        if let (Some(s), Some((w, h))) = (&mut self.session, self.renderer.as_ref().and_then(|r| r.picture())) {
            (s.conn.width, s.conn.height) = (w, h);
        }
        let Some(s) = &self.session else { return };
        let st = &s.conn.stats;
        let rx = st.rx_bytes.load(Ordering::Relaxed);
        let lost = st.frames_lost.load(Ordering::Relaxed);
        let fec = st.fec_recovered.load(Ordering::Relaxed);
        let n = self.shown.max(1) as f64;
        self.live = Live {
            fps: self.shown as f64 / secs,
            mbps: (rx - self.last_rx_bytes) as f64 * 8.0 / secs / 1e6,
            rtt_ms: st.rtt_us.load(Ordering::Relaxed) as f64 / 1000.0,
            latency_ms: if self.shown > 0 { self.lat_sum_us as f64 / n / 1000.0 } else { 0.0 },
            decode_ms: if self.shown > 0 { self.dec_sum_us as f64 / n / 1000.0 } else { 0.0 },
            lost: lost - self.last_lost,
            fec: fec - self.last_fec,
        };
        let title = format!(
            "Yansi - {}  {}x{}  {:.0} fps  {:.1} Mbit/s  rtt {:.1} ms  ({})",
            s.name, s.conn.width, s.conn.height, self.live.fps, self.live.mbps, self.live.rtt_ms, s.conn.path_label()
        );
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

    fn paint(&mut self) {
        let Some(window) = self.window() else { return };
        let frame = self.latest.lock().unwrap().take();
        if let (Some(f), Some(r)) = (&frame, &mut self.renderer) {
            if self.session.is_some() {
                r.upload(f);
            }
        }
        let ui = if self.ui_visible() {
            let raw = self.egui_state.as_mut().unwrap().take_egui_input(&window);
            let ctx = self.egui_ctx.clone();
            let out = ctx.run_ui(raw, |ui| ui::draw(self, ui));
            self.egui_state.as_mut().unwrap().handle_platform_output(&window, out.platform_output);
            let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
            if delay.is_zero() {
                window.request_redraw();
            } else if delay < Duration::from_secs(3600) {
                self.next_repaint = Some(Instant::now() + delay);
            }
            let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
            Some(UiPaint { prims, textures: out.textures_delta, ppp: out.pixels_per_point })
        } else {
            None
        };
        if let Some(r) = &mut self.renderer {
            r.draw(ui);
        }
        if let Some(f) = frame {
            if let Some(s) = &self.session {
                let off = s.conn.stats.clock_offset_us.load(Ordering::Relaxed);
                self.lat_sum_us += proto::now_us() as i64 - (f.capture_us as i64 - off);
                self.dec_sum_us += f.decode_us;
                self.shown += 1;
            }
        }
        self.update_stats();
        self.run_actions();
    }

    fn forward_input(&mut self, el: &ActiveEventLoop, event: &WindowEvent) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let Some(r) = &self.renderer else { return };
                let (x, y, w, h) = r.video_rect();
                let nx = (position.x as f32 - x) / w;
                let ny = (position.y as f32 - y) / h;
                if (0.0..=1.0).contains(&nx) && (0.0..=1.0).contains(&ny) {
                    self.send(Msg::MouseMove { x: nx, y: ny });
                } else if self.buttons_held > 0 {
                    // Dragging past the picture edge: keep following at the edge.
                    self.send(Msg::MouseMove { x: nx.clamp(0.0, 1.0), y: ny.clamp(0.0, 1.0) });
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    MouseButton::Left => BTN_LEFT,
                    MouseButton::Right => BTN_RIGHT,
                    MouseButton::Middle => BTN_MIDDLE,
                    MouseButton::Back => BTN_BACK,
                    MouseButton::Forward => BTN_FORWARD,
                    _ => return,
                };
                let down = *state == ElementState::Pressed;
                self.buttons_held = if down { self.buttons_held.saturating_add(1) } else { self.buttons_held.saturating_sub(1) };
                self.send(Msg::MouseButton { button: b, down });
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                // A Windows wheel notch scrolls 3 lines; on the Mac one line event is one line.
                MouseScrollDelta::LineDelta(x, y) => {
                    let k = if cfg!(windows) { 3.0 } else { 1.0 };
                    self.send(Msg::Scroll { dx: *x * k, dy: *y * k, pixels: false })
                }
                MouseScrollDelta::PixelDelta(p) => self.send(Msg::Scroll { dx: p.x as f32, dy: p.y as f32, pixels: true }),
            },
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let down = event.state == ElementState::Pressed;
                if self.hotkey_key(code, down) {
                    return;
                }
                // A phone has no keyboard layout of its own: send what this keyboard types.
                // AltGr (Ctrl+Alt on Windows) makes characters too, plain Ctrl or Cmd shortcuts.
                if self.phone() && !self.super_down && self.mods_down[0] <= self.mods_down[1] {
                    if let Some(t) = event.text.as_ref().filter(|t| !t.chars().any(char::is_control)) {
                        if down {
                            self.send(Msg::Text { text: t.to_string() });
                        }
                        return;
                    }
                }
                let Some(mut mac) = keymap::mac_keycode(code) else { return };
                if self.cfg.settings.swap_ctrl_cmd {
                    mac = keymap::swap_ctrl_cmd(mac);
                }
                if self.cfg.settings.iso_swap {
                    mac = keymap::iso_swap(mac);
                }
                self.send(Msg::Key { keycode: mac, down });
            }
            _ => {}
        }
        let _ = el;
    }

    /// Ctrl+Alt+Shift + M (menu) / F (fullscreen) / Q (disconnect). True if handled.
    fn hotkey_key(&mut self, code: KeyCode, down: bool) -> bool {
        if code == KeyCode::F11 {
            if down {
                self.toggle_fullscreen();
            }
            return true;
        }
        match code {
            KeyCode::ControlLeft | KeyCode::ControlRight => self.mods_down[0] = down,
            KeyCode::AltLeft | KeyCode::AltRight => self.mods_down[1] = down,
            KeyCode::ShiftLeft | KeyCode::ShiftRight => self.mods_down[2] = down,
            KeyCode::SuperLeft | KeyCode::SuperRight => self.super_down = down,
            _ => {}
        }
        if !(down && self.hotkey()) {
            return false;
        }
        match code {
            KeyCode::KeyM => {
                let open = !self.menu_open;
                self.set_menu(open);
                true
            }
            KeyCode::KeyF => {
                self.toggle_fullscreen();
                true
            }
            KeyCode::KeyQ => {
                self.end_session(None);
                true
            }
            _ => false,
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Yansi")
            .with_inner_size(winit::dpi::LogicalSize::new(980.0, 680.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(560.0, 420.0))
            .with_window_icon(
                winit::window::Icon::from_rgba(include_bytes!("../../assets/icon-64.rgba").to_vec(), 64, 64).ok(),
            );
        let window = Arc::new(el.create_window(attrs).expect("window"));
        match Renderer::new(window.clone(), self.cfg.settings.vsync) {
            Ok(r) => self.renderer = Some(r),
            Err(e) => {
                fatal(&format!("GPU init failed: {e:#}"));
                el.exit();
                return;
            }
        }
        #[cfg(windows)]
        {
            self.hook_ok = winhook::install();
        }
        self.egui_state = Some(egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(8192),
        ));
        window.request_redraw();
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        let _ = el;
        match ev {
            UserEvent::Frame | UserEvent::Update => self.redraw(),
            UserEvent::Hotkey(h) => match h {
                Hotkey::Menu => {
                    let open = !self.menu_open;
                    self.set_menu(open);
                }
                Hotkey::Fullscreen => self.toggle_fullscreen(),
                Hotkey::Disconnect => self.end_session(None),
            },
            UserEvent::Closed(sid) => {
                if self.session.as_ref().is_some_and(|s| s.sid == sid) {
                    let name = self.session.as_ref().unwrap().name.clone();
                    self.end_session(Some((format!("Connection to {name} was lost."), true)));
                }
            }
            UserEvent::Connected(sid, r) => {
                let current = self.connecting.as_ref().is_some_and(|(g, _)| *g == sid);
                let name = self.connecting.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
                match r {
                    Ok(conn) if current => {
                        self.connecting = None;
                        self.begin_session(sid, name, conn);
                    }
                    Ok(conn) => conn.close(),
                    Err(e) if current => {
                        self.connecting = None;
                        self.banner = Some((format!("Could not connect to {name}: {e}"), true));
                    }
                    Err(_) => {}
                }
                self.redraw();
            }
            UserEvent::Paired(r) => {
                match r {
                    Ok(h) => {
                        self.pair = None;
                        let h = self.cfg.upsert(h);
                        self.banner = Some((format!("Paired with {}.", h.name), false));
                        self.start_connect(h);
                    }
                    Err(e) => {
                        if let Some(p) = &mut self.pair {
                            p.busy = false;
                            p.error = Some(e);
                            p.code.clear();
                            p.focus = true;
                        }
                    }
                }
                self.redraw();
            }
            UserEvent::Discovered(list) => {
                self.discovering = false;
                self.discovered = list;
                // Saved Macs found at a new address (DHCP) follow it.
                // Only when the saved address no longer answers under that name.
                let mut changed = false;
                for h in &mut self.cfg.hosts {
                    if h.device_id == proto::pair::hex(&[0u8; 16]) || h.ip().is_some_and(|ip| ip.is_loopback()) {
                        continue;
                    }
                    let seen: Vec<_> = self.discovered.iter().filter(|(_, n)| *n == h.name).map(|(a, _)| *a).collect();
                    if !seen.is_empty() && !seen.iter().any(|a| Some(a.ip()) == h.ip()) {
                        h.addr = seen[0].to_string();
                        changed = true;
                    }
                }
                if changed {
                    self.cfg.save();
                }
                self.redraw();
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.sync_hook();
        if self.session.is_none() && self.renderer.is_some() && self.last_discover.elapsed() > Duration::from_secs(15) {
            self.discover();
        }
        if self.session.is_none() && self.last_inbox.elapsed() > Duration::from_secs(3) {
            self.import_inbox();
        }
        if let Some(t) = self.next_repaint {
            if Instant::now() >= t {
                self.next_repaint = None;
                self.redraw();
            }
        }
        // Wake for the hint fading, delayed egui repaints and periodic discovery.
        let mut wake = Instant::now() + Duration::from_secs(5);
        if let Some(t) = self.next_repaint {
            wake = wake.min(t);
        }
        if self.session.is_some() && Instant::now() < self.hint_until {
            wake = wake.min(self.hint_until);
        }
        el.set_control_flow(ControlFlow::WaitUntil(wake));
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(window) = self.window() else { return };
        // Geometry/focus always reach egui; input only when the UI is interactive.
        let is_input = matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::KeyboardInput { .. }
                | WindowEvent::Ime(_)
                | WindowEvent::ModifiersChanged(_)
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::CursorEntered { .. }
        );
        if !is_input || self.ui_interactive() {
            if let Some(st) = &mut self.egui_state {
                let r = st.on_window_event(&window, &event);
                if r.repaint {
                    window.request_redraw();
                }
            }
        }
        match &event {
            WindowEvent::CloseRequested => {
                self.end_session(None);
                el.exit();
            }
            WindowEvent::Resized(s) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(s.width, s.height);
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::Focused(false) => {
                self.mods_down = [false; 3];
                self.super_down = false;
                self.send(Msg::ReleaseAll);
            }
            _ => {}
        }
        if self.session.is_some() {
            if self.menu_open {
                // Hotkeys and Esc still work with the menu open.
                if let WindowEvent::KeyboardInput { event: k, .. } = &event {
                    if let PhysicalKey::Code(code) = k.physical_key {
                        let down = k.state == ElementState::Pressed;
                        if !self.hotkey_key(code, down) && down && code == KeyCode::Escape {
                            self.set_menu(false);
                        }
                    }
                }
            } else {
                self.forward_input(el, &event);
            }
        }
    }
}

impl App {
    /// Route keys through the Windows hook only while streaming with the menu closed.
    fn sync_hook(&mut self) {
        if !self.hook_ok {
            return;
        }
        let s = &self.cfg.settings;
        // Phones get typed text, which the hook cannot see.
        let want = self.session.is_some() && !self.menu_open && !s.view_only && !self.phone();
        let key = want.then_some((s.swap_ctrl_cmd, s.iso_swap));
        if key == self.hook_on {
            return;
        }
        self.hook_on = key;
        #[cfg(windows)]
        {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let target = match (key, &self.session, self.window()) {
                (Some((swap, iso)), Some(sess), Some(w)) => match w.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(h)) => Some(winhook::Target {
                        ctrl: sess.conn.ctrl.clone(),
                        proxy: self.proxy.clone(),
                        hwnd: h.hwnd.get(),
                        swap_ctrl_cmd: swap,
                        iso_swap: iso,
                    }),
                    _ => None,
                },
                _ => None,
            };
            winhook::set_target(target);
        }
    }

    fn begin_session(&mut self, sid: u64, name: String, mut conn: Conn) {
        let frames = std::mem::replace(&mut conn.frames, std::sync::mpsc::channel().1);
        spawn_decoder(sid, frames, conn.ctrl.clone(), self.latest.clone(), self.proxy.clone(), conn.stats.clone());
        if let Some(h) = self.cfg.hosts.iter_mut().find(|h| h.name == name) {
            h.last_used = proto::now_us() / 1_000_000;
        }
        self.cfg.save();
        let mut fs = false;
        if self.cfg.settings.fullscreen {
            if let Some(w) = self.window() {
                if w.fullscreen().is_none() {
                    w.set_fullscreen(Some(Fullscreen::Borderless(None)));
                    fs = true;
                }
            }
        }
        if self.cfg.settings.share_clipboard && !self.cfg.settings.view_only {
            spawn_clipboard(&mut conn);
        }
        self.session = Some(Session { conn, sid, name, started: Instant::now(), we_went_fullscreen: fs });
        self.banner = None;
        self.hint_until = Instant::now() + Duration::from_secs(5);
        self.stat_t = Instant::now();
        self.shown = 0;
        self.last_rx_bytes = 0;
        self.last_lost = 0;
        self.last_fec = 0;
        self.live = Live::default();
        self.redraw();
    }
}

fn spawn_decoder(sid: u64, conn_frames: std::sync::mpsc::Receiver<proto::fec::Frame>, ctrl: Sender<Msg>, latest: Arc<Mutex<Option<YuvFrame>>>, proxy: EventLoopProxy<UserEvent>, stats: Arc<Stats>) {
    std::thread::spawn(move || {
        use openh264::formats::YUVSource;
        net::boost_thread();
        let mut dec = match openh264::decoder::Decoder::new() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("decoder init failed: {e}");
                let _ = proxy.send_event(UserEvent::Closed(sid));
                return;
            }
        };
        let mut last_err_kf = Instant::now() - Duration::from_secs(1);
        loop {
            let f = match conn_frames.recv_timeout(Duration::from_millis(500)) {
                Ok(f) => f,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if stats.closed.load(Ordering::SeqCst) {
                        let _ = proxy.send_event(UserEvent::Closed(sid));
                        return;
                    }
                    continue;
                }
                Err(_) => {
                    let _ = proxy.send_event(UserEvent::Closed(sid));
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

/// Pair with `addr` (address, Remote ID or pairing link).
fn pair_with(addr: &str, code: &str, name: &str, relay: &str, install: &[u8; 16]) -> Result<SavedHost> {
    let (d, first, rid) = if proto::link::is_link(addr) {
        let l = proto::link::PairLink::parse(addr)?;
        let d = net::pair_link(&l, relay, name, install, None)?;
        (d, l.addrs.first().cloned().unwrap_or_default(), l.remote_id)
    } else {
        let rid = if clientcore::remote::is_remote_id(addr) { addr.trim().to_lowercase() } else { String::new() };
        (net::pair(&net::Target { lan: addr, remote_id: "", relay }, code, name, install, None)?, String::new(), rid)
    };
    Ok(SavedHost {
        name: d.paired.host_name,
        addr: d.addr.map(|a| a.to_string()).unwrap_or(first),
        device_id: proto::pair::hex(&d.paired.device_id),
        key: proto::pair::hex(&d.paired.key),
        last_used: 0,
        remote_id: rid,
    })
}

/// Two-way clipboard text sync for one session.
fn spawn_clipboard(conn: &mut Conn) {
    let host_msgs = std::mem::replace(&mut conn.host_msgs, std::sync::mpsc::channel().1);
    let ctrl = conn.ctrl.clone();
    let stats = conn.stats.clone();
    std::thread::spawn(move || {
        let Ok(mut cb) = arboard::Clipboard::new() else { return };
        // Only changes after connecting are shared.
        let mut last = cb.get_text().unwrap_or_default();
        while !stats.closed.load(Ordering::SeqCst) {
            match host_msgs.recv_timeout(Duration::from_millis(400)) {
                Ok(Msg::Clipboard { text }) => {
                    if text != last && cb.set_text(text.clone()).is_ok() {
                        last = text;
                    }
                }
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            if let Ok(t) = cb.get_text() {
                if t != last && !t.is_empty() && t.len() <= proto::msg::MAX_CLIPBOARD {
                    last = t.clone();
                    if ctrl.send(Msg::Clipboard { text: t }).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

fn run() -> Result<()> {
    let args = Args::parse();
    if args.update {
        return update::Updater::new(|| {}).update_now();
    }
    let mut cfg = Config::load();
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let egui_ctx = egui::Context::default();
    ui::setup_style(&egui_ctx);

    // Command line shortcuts: `yansi HOST --code 123456` pairs; `yansi HOST --key HEX` uses a master key.
    let mut initial_connect = None;
    let mut initial_pair = None;
    if let Some(h) = &args.host {
        if let Some(code) = &args.code {
            initial_pair = Some((h.clone(), code.clone()));
        } else if let Some(k) = &args.key {
            let key = proto::parse_key(k)?;
            initial_connect = Some(SavedHost {
                name: h.clone(),
                addr: h.clone(),
                device_id: proto::pair::hex(&[0u8; 16]),
                key: proto::pair::hex(&key),
                last_used: 0,
                remote_id: String::new(),
            });
        } else if proto::link::is_link(h) {
            initial_pair = Some((h.clone(), String::new()));
        } else if let Some(saved) = cfg.hosts.iter().find(|x| x.name.eq_ignore_ascii_case(h) || x.addr == *h) {
            initial_connect = Some(saved.clone());
        }
    }
    cfg.settings.fps = cfg.settings.fps.clamp(15, 240);

    let upd_proxy = proxy.clone();
    let updater = update::Updater::new(move || {
        let _ = upd_proxy.send_event(UserEvent::Update);
    });
    if cfg.settings.auto_update {
        updater.check(true);
    }
    let mut app = App {
        cfg,
        updater,
        args,
        renderer: None,
        egui_ctx,
        egui_state: None,
        proxy,
        sid: 0,
        session: None,
        connecting: None,
        latest: Arc::new(Mutex::new(None)),
        discovered: Vec::new(),
        discovering: false,
        last_discover: Instant::now() - Duration::from_secs(60),
        add_addr: String::new(),
        pair: None,
        banner: None,
        confirm_forget: None,
        show_settings: false,
        actions: Vec::new(),
        menu_open: false,
        hint_until: Instant::now(),
        live: Live::default(),
        next_repaint: None,
        shown: 0,
        lat_sum_us: 0,
        dec_sum_us: 0,
        stat_t: Instant::now(),
        last_rx_bytes: 0,
        last_lost: 0,
        last_fec: 0,
        mods_down: [false; 3],
        super_down: false,
        last_inbox: Instant::now(),
        host_here: share::host_path().is_some(),
        hook_ok: false,
        hook_on: None,
        buttons_held: 0,
    };
    if let Some(h) = initial_connect {
        app.start_connect(h);
    } else if let Some((addr, code)) = initial_pair {
        if code.is_empty() {
            app.open_pair(addr.clone(), addr);
        } else {
            app.pair = Some(PairDialog { name: addr.clone(), addr, code, busy: false, error: None, focus: false });
            app.submit_pair();
        }
    }
    app.import_inbox();
    app.discover();
    event_loop.run_app(&mut app)?;
    app.end_session(None);
    std::thread::sleep(Duration::from_millis(50));
    Ok(())
}

fn fatal(text: &str) {
    eprintln!("yansi: {text}");
    #[cfg(windows)]
    message_box(text);
}

fn main() {
    if let Err(e) = run() {
        fatal(&format!("{e:#}"));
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
