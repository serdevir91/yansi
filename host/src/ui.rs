//! Settings window + menu-bar icon.

use crate::state::{log, now_secs, HostState, Settings};
use crate::{capture, login, server};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

const ACCENT: Color32 = Color32::from_rgb(0x4c, 0x8d, 0xff);
const OK: Color32 = Color32::from_rgb(0x3d, 0xd6, 0x8c);
const WARN: Color32 = Color32::from_rgb(0xff, 0xb0, 0x3b);
const BAD: Color32 = Color32::from_rgb(0xff, 0x5c, 0x5c);
const CARD: Color32 = Color32::from_rgb(0x1f, 0x22, 0x29);
const BG: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
const DIM: Color32 = Color32::from_rgb(0x9a, 0xa1, 0xad);

pub fn run(state: Arc<HostState>, background: bool) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Yansi Host")
            .with_inner_size([560.0, 760.0])
            .with_min_inner_size([460.0, 420.0])
            .with_visible(!background),
        event_loop_builder: Some(Box::new(|b| {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            // Menu-bar app: no Dock icon.
            b.with_activation_policy(ActivationPolicy::Accessory);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Yansi Host",
        options,
        Box::new(move |cc| Ok(Box::new(HostApp::new(cc, state, !background)))),
    )
    .map_err(|e| anyhow::anyhow!("window: {e}"))
}

enum Action {
    Show,
    Pair,
    Quit,
}

struct Tray {
    _icon: TrayIcon,
    status: MenuItem,
    open: MenuItem,
    pair: MenuItem,
    quit: MenuItem,
    last_text: String,
}

struct HostApp {
    state: Arc<HostState>,
    tray: Option<Tray>,
    menu_rx: std::sync::mpsc::Receiver<MenuEvent>,
    visible: bool,
    displays: Vec<String>,
    perms: (bool, bool),
    perms_checked: Instant,
    ips: Vec<String>,
    port_text: String,
    bind_all: bool,
    bind_text: String,
    login_on: bool,
    confirm_remove: Option<String>,
    confirm_rotate: bool,
    show_master: bool,
    master: Option<String>,
    started_with: Settings,
}

fn lan_ips() -> Vec<String> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(v4) if !v4.is_link_local() => Some(v4.to_string()),
            _ => None,
        })
        .collect()
}

/// 44x44 template image: a small monitor with a stand.
fn tray_icon_image() -> Icon {
    let (w, h) = (44u32, 44u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut set = |x: u32, y: u32, a: u8| {
        let i = ((y * w + x) * 4) as usize;
        px[i..i + 4].copy_from_slice(&[0, 0, 0, a]);
    };
    for y in 0..h {
        for x in 0..w {
            let screen_outer = (4..40).contains(&x) && (7..31).contains(&y);
            let screen_inner = (8..36).contains(&x) && (11..27).contains(&y);
            let neck = (19..25).contains(&x) && (31..35).contains(&y);
            let foot = (12..32).contains(&x) && (35..38).contains(&y);
            // A play triangle inside the screen.
            let tri = (18..28).contains(&x) && {
                let dy = (y as i32 - 19).abs();
                (x as i32 - 18) <= (10 - 2 * dy) && (14..25).contains(&y)
            };
            if (screen_outer && !screen_inner) || neck || foot || tri {
                set(x, y, 255);
            }
        }
    }
    Icon::from_rgba(px, w, h).expect("icon")
}

fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(0x11, 0x13, 0x17);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT;
    v.widgets.inactive.corner_radius = CornerRadius::same(7);
    v.widgets.hovered.corner_radius = CornerRadius::same(7);
    v.widgets.active.corner_radius = CornerRadius::same(7);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x2a, 0x2e, 0x37);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x34, 0x39, 0x44);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size.y = 26.0;
        use eframe::egui::{FontFamily::Proportional, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5, eframe::egui::FontFamily::Monospace));
    });
}

fn card<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(15.0).strong().color(Color32::WHITE));
            ui.add_space(4.0);
            add(ui)
        })
        .inner
}

fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong()).fill(ACCENT)
}

fn ago(secs: u64) -> String {
    if secs == 0 {
        return "never used".into();
    }
    let d = now_secs().saturating_sub(secs);
    match d {
        0..=59 => "used just now".into(),
        60..=3599 => format!("used {} min ago", d / 60),
        3600..=86399 => format!("used {} h ago", d / 3600),
        _ => format!("used {} days ago", d / 86400),
    }
}

fn open_settings_pane(anchor: &str) {
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
    let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
}

impl HostApp {
    fn new(cc: &eframe::CreationContext<'_>, state: Arc<HostState>, visible: bool) -> Self {
        setup_style(&cc.egui_ctx);
        {
            let ctx = cc.egui_ctx.clone();
            *state.repaint.lock().unwrap() = Some(Box::new(move || ctx.request_repaint()));
        }
        let (tx, menu_rx) = std::sync::mpsc::channel();
        {
            let ctx = cc.egui_ctx.clone();
            let tx = std::sync::Mutex::new(tx);
            MenuEvent::set_event_handler(Some(Arc::new(move |e| {
                let _ = tx.lock().unwrap().send(e);
                ctx.request_repaint();
            })));
        }
        let tray = Self::make_tray();
        install_reopen_handler();
        let set = state.settings.lock().unwrap().clone();
        Self {
            displays: capture::list_displays(),
            perms: server::check_permissions(false),
            perms_checked: Instant::now(),
            ips: lan_ips(),
            port_text: set.port.to_string(),
            bind_all: set.bind == "0.0.0.0",
            bind_text: if set.bind == "0.0.0.0" { String::new() } else { set.bind.clone() },
            login_on: login::enabled(),
            confirm_remove: None,
            confirm_rotate: false,
            show_master: false,
            master: None,
            started_with: set,
            state,
            tray,
            menu_rx,
            visible,
        }
    }

    fn make_tray() -> Option<Tray> {
        let menu = Menu::new();
        let status = MenuItem::new("Yansi: starting", false, None);
        let open = MenuItem::new("Open Yansi Host", true, None);
        let pair = MenuItem::new("Pair New Device...", true, None);
        let quit = MenuItem::new("Quit Yansi Host", true, None);
        let _ = menu.append(&status);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&open);
        let _ = menu.append(&pair);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit);
        match TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(tray_icon_image())
            .with_tooltip("Yansi Host")
            .build()
        {
            Ok(icon) => Some(Tray { _icon: icon, status, open, pair, quit, last_text: String::new() }),
            Err(e) => {
                log(format!("menu-bar icon failed: {e}"));
                None
            }
        }
    }

    fn show(&mut self, ctx: &egui::Context) {
        self.visible = true;
        self.displays = capture::list_displays();
        self.ips = lan_ips();
        self.login_on = login::enabled();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        activate_app();
    }

    fn status_line(&self) -> (String, Color32) {
        let st = self.state.status.lock().unwrap();
        if let Some(s) = &st.session {
            return (format!("Streaming to {}", s.device), ACCENT);
        }
        if let Some(e) = &st.error {
            return (format!("Error: {e}"), BAD);
        }
        if !(self.perms.0 && self.perms.1) {
            return ("Needs permissions".into(), WARN);
        }
        match &st.listening {
            Some(_) => ("Ready".into(), OK),
            None => ("Starting".into(), DIM),
        }
    }

    fn save(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.state.settings.lock().unwrap());
        self.state.save_settings();
    }

    fn needs_restart(&self) -> bool {
        let s = self.state.settings.lock().unwrap();
        s.port != self.started_with.port || s.bind != self.started_with.bind
    }
}

impl eframe::App for HostApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut actions = Vec::new();
        while let Ok(e) = self.menu_rx.try_recv() {
            if let Some(t) = &self.tray {
                if e.id == *t.open.id() {
                    actions.push(Action::Show);
                } else if e.id == *t.pair.id() {
                    actions.push(Action::Pair);
                } else if e.id == *t.quit.id() {
                    actions.push(Action::Quit);
                }
            }
        }
        if self.state.show_request.swap(false, Ordering::SeqCst) {
            actions.push(Action::Show);
        }
        for a in actions {
            match a {
                Action::Show => self.show(ctx),
                Action::Pair => {
                    self.state.start_pairing();
                    self.show(ctx);
                }
                Action::Quit => {
                    log("quit from menu");
                    let _ = std::fs::remove_file(crate::state::data_dir().join("host.sock"));
                    std::process::exit(0);
                }
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.visible = false;
            self.confirm_remove = None;
            self.confirm_rotate = false;
            self.show_master = false;
        }

        if self.visible && self.perms_checked.elapsed() > Duration::from_secs(2) {
            self.perms = server::check_permissions(false);
            self.perms_checked = Instant::now();
        }

        let (line, _) = self.status_line();
        let pairing = self.state.pairing.lock().unwrap().is_some();
        let text = if pairing { "Yansi: waiting for pairing code".to_string() } else { format!("Yansi: {line}") };
        if let Some(t) = &mut self.tray {
            if t.last_text != text {
                t.status.set_text(&text);
                t.last_text = text;
            }
        }
        if pairing || self.visible {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::same(16)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    self.header(ui);
                    self.notice(ui);
                    self.pairing_card(ui);
                    ui.add_space(6.0);
                    self.session_card(ui);
                    self.devices_card(ui);
                    ui.add_space(6.0);
                    self.permissions_card(ui);
                    ui.add_space(6.0);
                    self.stream_card(ui);
                    ui.add_space(6.0);
                    self.network_card(ui);
                    ui.add_space(6.0);
                    self.general_card(ui, &ctx);
                    ui.add_space(6.0);
                    self.advanced_card(ui, &ctx);
                });
            });
    }
}

impl HostApp {
    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Yansi").size(26.0).strong().color(Color32::WHITE));
            ui.label(RichText::new("Host").size(26.0).color(ACCENT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (line, color) = self.status_line();
                egui::Frame::new()
                    .fill(color.gamma_multiply(0.18))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.label(RichText::new(format!("● {line}")).color(color).strong());
                    });
            });
        });
        let port = self.state.settings.lock().unwrap().port;
        let addr = if self.ips.is_empty() {
            "no network".to_string()
        } else {
            self.ips.iter().map(|ip| format!("{ip}:{port}")).collect::<Vec<_>>().join("   ")
        };
        ui.label(RichText::new(format!("{}   ·   {addr}", self.state.host_name)).color(DIM));
        ui.add_space(8.0);
    }

    fn notice(&mut self, ui: &mut egui::Ui) {
        let n = self.state.status.lock().unwrap().notice.clone();
        if let Some((text, at)) = n {
            if at.elapsed() < Duration::from_secs(8) {
                egui::Frame::new()
                    .fill(ACCENT.gamma_multiply(0.2))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(text).color(Color32::WHITE));
                    });
                ui.add_space(6.0);
            }
        }
    }

    fn pairing_card(&mut self, ui: &mut egui::Ui) {
        let active = self.state.active_code();
        let remaining = self.state.pairing.lock().unwrap().as_ref().map(|p| p.remaining());
        card(ui, "Pair a device", |ui| match (active, remaining) {
            (Some(code), Some(rem)) => {
                ui.label("On the other computer, open Yansi, choose this Mac and type:");
                ui.add_space(4.0);
                ui.vertical_centered(|ui| {
                    let spaced = format!("{}  {}", &code[..3], &code[3..]);
                    ui.label(RichText::new(spaced).size(52.0).monospace().strong().color(Color32::WHITE));
                    let s = rem.as_secs();
                    ui.label(RichText::new(format!("Code expires in {}:{:02}", s / 60, s % 60)).color(DIM));
                    if ui.button("Cancel").clicked() {
                        self.state.cancel_pairing();
                    }
                });
            }
            _ => {
                ui.label(
                    RichText::new("Connect a Windows PC or another Mac with a 6-digit code. No keys to copy.").color(DIM),
                );
                if ui.add(primary("Pair new device")).clicked() {
                    self.state.start_pairing();
                }
            }
        });
    }

    fn session_card(&mut self, ui: &mut egui::Ui) {
        let (sess, stats) = {
            let st = self.state.status.lock().unwrap();
            (st.session.clone(), st.stats.clone())
        };
        let Some(s) = sess else { return };
        card(ui, "Now streaming", |ui| {
            let mins = s.since.elapsed().as_secs() / 60;
            ui.label(
                RichText::new(format!("{} ({})", s.device, s.peer)).color(Color32::WHITE).size(15.0),
            );
            ui.label(
                RichText::new(format!("{}x{} at {} fps · connected {} min", s.width, s.height, s.fps, mins)).color(DIM),
            );
            if !stats.is_empty() {
                ui.label(RichText::new(stats).monospace().color(DIM));
            }
            if ui.button(RichText::new("Disconnect").color(BAD)).clicked() {
                self.state.kick_session();
            }
        });
        ui.add_space(6.0);
    }

    fn devices_card(&mut self, ui: &mut egui::Ui) {
        let devices = self.state.devices.lock().unwrap().clone();
        let connected = self.state.status.lock().unwrap().session.as_ref().map(|s| s.device.clone());
        card(ui, "Paired devices", |ui| {
            if devices.is_empty() {
                ui.label(RichText::new("No devices yet. Pair one above.").color(DIM));
            }
            for d in &devices {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&d.name).color(Color32::WHITE).strong());
                        let state = if connected.as_deref() == Some(d.name.as_str()) {
                            "connected now".to_string()
                        } else {
                            ago(d.last_seen)
                        };
                        ui.label(RichText::new(state).color(DIM).small());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.confirm_remove.as_deref() == Some(d.id.as_str()) {
                            if ui.button(RichText::new("Remove").color(BAD).strong()).clicked() {
                                self.state.remove_device(&d.id);
                                log(format!("removed device {}", d.name));
                                self.confirm_remove = None;
                            }
                            if ui.button("Keep").clicked() {
                                self.confirm_remove = None;
                            }
                        } else if ui.button("Remove").clicked() {
                            self.confirm_remove = Some(d.id.clone());
                        }
                    });
                });
                ui.separator();
            }
        });
    }

    fn permissions_card(&mut self, ui: &mut egui::Ui) {
        let (screen, ax) = self.perms;
        card(ui, "Permissions", |ui| {
            let row = |ui: &mut egui::Ui, ok: bool, name: &str, why: &str, anchor: &str| {
                ui.horizontal(|ui| {
                    let (icon, c) = if ok { ("●", OK) } else { ("●", BAD) };
                    ui.label(RichText::new(icon).color(c).strong().size(18.0));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(name).color(Color32::WHITE));
                        ui.label(RichText::new(why).color(DIM).small());
                    });
                    if !ok {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Open Settings").clicked() {
                                open_settings_pane(anchor);
                            }
                        });
                    }
                });
            };
            row(ui, screen, "Screen Recording", "Needed to send the picture.", "Privacy_ScreenCapture");
            row(ui, ax, "Accessibility", "Needed for mouse and keyboard control.", "Privacy_Accessibility");
            if !(screen && ax) {
                ui.horizontal(|ui| {
                    if ui.button("Ask again").clicked() {
                        self.perms = server::check_permissions(true);
                    }
                    if ui.button("Restart Yansi Host").clicked() {
                        crate::restart();
                    }
                });
                ui.label(
                    RichText::new("After allowing Yansi Host in System Settings, restart it once.").color(DIM).small(),
                );
            }
        });
    }

    fn stream_card(&mut self, ui: &mut egui::Ui) {
        let mut s = self.state.settings.lock().unwrap().clone();
        let before = s.clone();
        card(ui, "Picture", |ui| {
            egui::Grid::new("stream").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                ui.label("Display");
                let current = self.displays.get(s.display).cloned().unwrap_or_else(|| format!("Display {}", s.display + 1));
                egui::ComboBox::from_id_salt("display").selected_text(current).width(260.0).show_ui(ui, |ui| {
                    for (i, name) in self.displays.iter().enumerate() {
                        ui.selectable_value(&mut s.display, i, name);
                    }
                });
                ui.end_row();

                ui.label("Resolution");
                let mut pct = (s.scale * 100.0).round() as u32;
                ui.add(egui::Slider::new(&mut pct, 50..=100).suffix(" %").step_by(5.0));
                s.scale = pct as f32 / 100.0;
                ui.end_row();

                ui.label("Clipboard");
                ui.checkbox(&mut s.clipboard, "Share copied text with the connected device");
                ui.end_row();

                ui.label("Mac cursor");
                ui.checkbox(&mut s.show_cursor, "Draw the Mac cursor into the picture");
                ui.end_row();

                ui.label("Packet pacing");
                ui.horizontal(|ui| {
                    let mut auto = s.pace_mbps == 0;
                    if ui.checkbox(&mut auto, "Auto").changed() {
                        s.pace_mbps = if auto { 0 } else { 400 };
                    }
                    if !auto {
                        ui.add(egui::Slider::new(&mut s.pace_mbps, 50..=1000).suffix(" Mbit/s"));
                    }
                });
                ui.end_row();
            });
            ui.label(
                RichText::new("Quality, frame rate and bitrate are chosen on the viewing computer. Changes here apply on the next connection.")
                    .color(DIM)
                    .small(),
            );
        });
        if s != before {
            self.save(|cur| *cur = s);
        }
    }

    fn network_card(&mut self, ui: &mut egui::Ui) {
        let mut s = self.state.settings.lock().unwrap().clone();
        let before = s.clone();
        card(ui, "Network", |ui| {
            ui.checkbox(&mut s.discovery, "Let computers on this network find this Mac");
            egui::Grid::new("net").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                ui.label("Port");
                if ui.add(egui::TextEdit::singleline(&mut self.port_text).desired_width(80.0)).changed() {
                    if let Ok(p) = self.port_text.trim().parse::<u16>() {
                        if p >= 1024 {
                            s.port = p;
                        }
                    }
                }
                ui.end_row();
                ui.label("Listen on");
                ui.horizontal(|ui| {
                    if ui.radio(self.bind_all, "All networks").clicked() {
                        self.bind_all = true;
                        s.bind = "0.0.0.0".into();
                    }
                    if ui.radio(!self.bind_all, "Only this address").clicked() {
                        self.bind_all = false;
                    }
                });
                ui.end_row();
                if !self.bind_all {
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.bind_text).hint_text("192.168.1.10").desired_width(140.0));
                        for ip in self.ips.clone() {
                            if ui.small_button(&ip).clicked() {
                                self.bind_text = ip;
                            }
                        }
                    });
                    if self.bind_text.trim().parse::<std::net::IpAddr>().is_ok() {
                        s.bind = self.bind_text.trim().to_string();
                    }
                    ui.end_row();
                }
            });
            ui.label(
                RichText::new("Use Yansi only on networks you trust. Never forward this port on your router.")
                    .color(DIM)
                    .small(),
            );
        });
        if s != before {
            self.save(|cur| *cur = s);
        }
        if self.needs_restart() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Port or address changed.").color(WARN));
                if ui.add(primary("Restart to apply")).clicked() {
                    crate::restart();
                }
            });
        }
    }

    fn general_card(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        card(ui, "General", |ui| {
            if ui.checkbox(&mut self.login_on, "Start Yansi Host when I log in").changed() {
                let r = if self.login_on { login::enable() } else { login::disable() };
                if let Err(e) = r {
                    log(format!("start at login: {e}"));
                    self.login_on = login::enabled();
                }
            }
            ui.label(
                RichText::new("Closing this window keeps Yansi running in the menu bar.").color(DIM).small(),
            );
            ui.horizontal(|ui| {
                if ui.button("Restart").clicked() {
                    crate::restart();
                }
                if ui.button(RichText::new("Quit Yansi Host").color(BAD)).clicked() {
                    let _ = std::fs::remove_file(crate::state::data_dir().join("host.sock"));
                    std::process::exit(0);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).color(DIM));
                });
            });
        });
    }

    fn advanced_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::CollapsingHeader::new(RichText::new("Advanced").color(DIM)).id_salt("adv").show(ui, |ui| {
            card(ui, "Master key (older clients)", |ui| {
                ui.label(
                    RichText::new(
                        "Clients before 0.2 connect with one shared key instead of a pairing code. Leave it off unless you need it.",
                    )
                    .color(DIM)
                    .small(),
                );
                if self.master.is_none() {
                    self.master = std::fs::read_to_string(crate::state::master_key_path()).ok().map(|s| s.trim().to_string());
                }
                match self.master.clone() {
                    Some(k) => {
                        ui.horizontal(|ui| {
                            if self.show_master {
                                ui.label(RichText::new(&k).monospace().small());
                            } else {
                                ui.label(RichText::new("•".repeat(24)).monospace());
                            }
                        });
                        ui.horizontal(|ui| {
                            let label = if self.show_master { "Hide" } else { "Show" };
                            if ui.button(label).clicked() {
                                self.show_master = !self.show_master;
                            }
                            if ui.button("Copy").clicked() {
                                ctx.copy_text(k.clone());
                            }
                            if self.confirm_rotate {
                                if ui.button(RichText::new("Really make a new key?").color(BAD)).clicked() {
                                    let _ = crate::load_or_create_master_key(true);
                                    self.master = None;
                                    self.confirm_rotate = false;
                                    log("master key rotated");
                                }
                            } else if ui.button("New key").clicked() {
                                self.confirm_rotate = true;
                            }
                            if ui.button("Turn off").clicked() {
                                let _ = std::fs::remove_file(crate::state::master_key_path());
                                self.master = None;
                                self.show_master = false;
                                log("master key removed");
                            }
                        });
                    }
                    None => {
                        ui.label(RichText::new("Off").color(DIM));
                        if ui.button("Create master key").clicked() {
                            let _ = crate::load_or_create_master_key(false);
                            self.master = None;
                        }
                    }
                }
            });
            ui.add_space(6.0);
            card(ui, "Log", |ui| {
                let lines: Vec<String> = self.state.log.lock().unwrap().iter().cloned().collect();
                egui::ScrollArea::vertical().max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                    for l in lines {
                        ui.label(RichText::new(l).monospace().small().color(DIM));
                    }
                });
                if ui.button("Copy log").clicked() {
                    let all = self.state.log.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
                    ctx.copy_text(all);
                }
            });
        });
    }
}

/// Bring this menu-bar (accessory) app to the front so its window is not hidden behind others.
fn activate_app() {
    use std::ffi::c_void;
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const std::ffi::c_char) -> *mut c_void;
        fn sel_registerName(name: *const std::ffi::c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    unsafe {
        let send: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
        let send_bool: extern "C" fn(*mut c_void, *mut c_void, bool) = std::mem::transmute(objc_msgSend as *const c_void);
        let app = send(objc_getClass(c"NSApplication".as_ptr()), sel_registerName(c"sharedApplication".as_ptr()));
        if !app.is_null() {
            send_bool(app, sel_registerName(c"activateIgnoringOtherApps:".as_ptr()), true);
        }
    }
}

/// Finder double-click / `open` on the running app: show the window.
/// winit's app delegate has no reopen handler, so we add one at runtime.
fn install_reopen_handler() {
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn object_getClass(obj: *mut c_void) -> *mut c_void;
        fn class_addMethod(cls: *mut c_void, sel: *mut c_void, imp: *const c_void, types: *const c_char) -> bool;
        fn objc_msgSend();
    }
    extern "C" fn reopen(_this: *mut c_void, _cmd: *mut c_void, _app: *mut c_void, _visible: bool) -> bool {
        if let Some(st) = crate::state::global() {
            st.show_request.store(true, Ordering::SeqCst);
            st.notify();
        }
        true
    }
    unsafe {
        let send: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);
        let app = send(objc_getClass(c"NSApplication".as_ptr()), sel_registerName(c"sharedApplication".as_ptr()));
        if app.is_null() {
            return;
        }
        let delegate = send(app, sel_registerName(c"delegate".as_ptr()));
        if delegate.is_null() {
            return;
        }
        let cls = object_getClass(delegate);
        let sel = sel_registerName(c"applicationShouldHandleReopen:hasVisibleWindows:".as_ptr());
        class_addMethod(cls, sel, reopen as *const c_void, c"c@:@c".as_ptr());
    }
}
