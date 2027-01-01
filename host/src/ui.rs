//! Settings window + menu-bar icon.

use crate::state::{log, now_secs, HostState, Settings};
use crate::platform::{self, capture, login, sys};
use crate::platform::sys::MACHINE;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};


pub fn run(state: Arc<HostState>, background: bool) -> anyhow::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Yansi Host")
        .with_inner_size([560.0, 760.0])
        .with_min_inner_size([460.0, 420.0])
        .with_visible(!background);
    if let Some(icon) = platform::ui::window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        event_loop_builder: Some(Box::new(platform::ui::configure_event_loop)),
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
    crate::state::lan_ips().iter().map(|ip| ip.to_string()).collect()
}

/// QR code painted as a white tile (`text` = a pairing link). `side` in points.
fn qr(ui: &mut egui::Ui, text: &str, side: f32) {
    let Ok(code) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Low) else { return };
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), Color32::WHITE);
    // 3 modules of quiet zone; snap modules to whole pixels so they stay sharp.
    let n = code.size();
    let px = ui.ctx().pixels_per_point();
    let m = ((side * px) / (n + 6) as f32).floor() / px;
    let origin = rect.center() - Vec2::splat(m * n as f32 / 2.0);
    let origin = egui::pos2((origin.x * px).round() / px, (origin.y * px).round() / px);
    for y in 0..n {
        for x in 0..n {
            if code.get_module(x, y) {
                let at = origin + Vec2::new(x as f32 * m, y as f32 * m);
                p.rect_filled(egui::Rect::from_min_size(at, Vec2::splat(m)), CornerRadius::ZERO, Color32::BLACK);
            }
        }
    }
}

/// 44x44 image: a small monitor with a stand (macOS: template, tinted by the system).
fn tray_icon_image() -> Icon {
    let (w, h) = (44u32, 44u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut set = |x: u32, y: u32, a: u8| {
        let i = ((y * w + x) * 4) as usize;
        let [r, g, b] = platform::ui::TRAY_RGB;
        px[i..i + 4].copy_from_slice(&[r, g, b, a]);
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

// ---- Theme: keep in step with client/src/ui.rs so both apps look like one product. ----

const BG: Color32 = Color32::from_rgb(0x10, 0x12, 0x17);
const CARD: Color32 = Color32::from_rgb(0x19, 0x1c, 0x23);
const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x3a);
const FIELD: Color32 = Color32::from_rgb(0x0c, 0x0e, 0x12);
const WIDGET: Color32 = Color32::from_rgb(0x26, 0x2a, 0x34);
const WIDGET_HI: Color32 = Color32::from_rgb(0x31, 0x36, 0x42);
const TEXT: Color32 = Color32::from_rgb(0xee, 0xf0, 0xf4);
const BODY: Color32 = Color32::from_rgb(0xc8, 0xcd, 0xd5);
const DIM: Color32 = Color32::from_rgb(0x8b, 0x93, 0xa1);
const ACCENT: Color32 = Color32::from_rgb(0x5b, 0x8c, 0xff);
const ACCENT_HI: Color32 = Color32::from_rgb(0x7a, 0xa2, 0xff);
const OK: Color32 = Color32::from_rgb(0x34, 0xd3, 0x99);
const WARN: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24);
const BAD: Color32 = Color32::from_rgb(0xf8, 0x71, 0x71);
const GREY: Color32 = Color32::from_rgb(0x80, 0x88, 0x96);

fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = FIELD;
    v.faint_bg_color = CARD;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.75);
    v.selection.stroke = Stroke::new(1.0, TEXT);
    v.hyperlink_color = ACCENT_HI;
    v.slider_trailing_fill = true;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, BODY);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    for (w, fill) in [
        (&mut v.widgets.inactive, WIDGET),
        (&mut v.widgets.hovered, WIDGET_HI),
        (&mut v.widgets.active, WIDGET_HI),
        (&mut v.widgets.open, WIDGET),
    ] {
        w.corner_radius = CornerRadius::same(8);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
    }
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x3a, 0x40, 0x4d));
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.7));
    v.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(14.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.slider_width = 200.0;
        use eframe::egui::{FontFamily::Proportional, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Heading, FontId::new(22.0, Proportional));
        s.text_styles.insert(TextStyle::Body, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.5, Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5, eframe::egui::FontFamily::Monospace));
    });
}

/// Rounded card with a title and an optional status pill on the right.
fn card<R>(ui: &mut egui::Ui, title: &str, pill_spec: Option<(&str, Color32)>, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(16.0).strong().color(TEXT));
                if let Some((text, color)) = pill_spec {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        pill(ui, text, color);
                    });
                }
            });
            ui.add_space(2.0);
            add(ui)
        })
        .inner;
    ui.add_space(10.0);
    r
}

/// Status chip: tinted rounded background, painted dot, short label.
/// Painted by hand so it never depends on a glyph the default fonts may lack.
fn pill(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(12.5), color);
    let size = Vec2::new(galley.size().x + 30.0, galley.size().y.max(14.0) + 8.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect(
            rect,
            CornerRadius::same(255),
            color.gamma_multiply(0.14),
            Stroke::new(1.0, color.gamma_multiply(0.45)),
            egui::StrokeKind::Inside,
        );
        p.circle_filled(egui::pos2(rect.left() + 12.0, rect.center().y), 3.5, color);
        let pos = egui::pos2(rect.left() + 21.0, rect.center().y - galley.size().y / 2.0);
        p.galley(pos, galley, color);
    }
    resp
}

/// The one main action of a card.
fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(ACCENT)
        .stroke(Stroke::new(1.0, ACCENT_HI))
}

/// Destructive action (Disconnect, Remove, Quit).
fn danger(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(BAD))
        .fill(BAD.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, BAD.gamma_multiply(0.40)))
}

/// Secondary explanatory text.
fn note(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(DIM).small()
}

/// Amber bar with a message and a "Restart to apply" button.
fn restart_bar(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(WARN.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0, WARN.gamma_multiply(0.4)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(text).color(WARN));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(primary("Restart to apply")).clicked() {
                        crate::restart();
                    }
                });
            });
        });
    ui.add_space(10.0);
}

/// "abcdefgh...12345678" for long ids (the full id is what gets copied).
fn short_id(id: &str) -> String {
    if id.len() > 20 && id.is_ascii() {
        format!("{}…{}", &id[..8], &id[id.len() - 8..])
    } else {
        id.to_string()
    }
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

impl HostApp {
    fn new(cc: &eframe::CreationContext<'_>, state: Arc<HostState>, visible: bool) -> Self {
        setup_style(&cc.egui_ctx);
        {
            let ctx = cc.egui_ctx.clone();
            *state.repaint.lock().unwrap() = Some(Box::new(move || ctx.request_repaint()));
        }
        let (tx, menu_rx) = std::sync::mpsc::channel();
        let tray = Self::make_tray();
        {
            let ctx = cc.egui_ctx.clone();
            let tx = std::sync::Mutex::new(tx);
            let ids = tray.as_ref().map(|t| (t.open.id().clone(), t.pair.id().clone(), t.quit.id().clone()));
            MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
                // Windows: act here too, the hidden window may not run `logic` (no-op on macOS).
                if let Some((open, pair, quit)) = &ids {
                    platform::ui::on_menu_event(e.id == *open || e.id == *pair, e.id == *quit);
                }
                let _ = tx.lock().unwrap().send(e);
                ctx.request_repaint();
            })));
        }
        platform::ui::install_reopen_handler();
        platform::ui::remember_window(cc);
        let set = state.settings.lock().unwrap().clone();
        Self {
            displays: capture::list_displays(),
            perms: sys::check_permissions(false),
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
        let builder = platform::ui::with_tray_icon(TrayIconBuilder::new(), tray_icon_image());
        match builder
            .with_menu(Box::new(menu))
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
        platform::ui::activate_app();
    }

    fn status_line(&self) -> (String, Color32) {
        let st = self.state.status.lock().unwrap();
        if let Some(s) = &st.session {
            return (format!("Streaming to {}", s.device), ACCENT_HI);
        }
        if let Some(e) = &st.error {
            return (format!("Error: {e}"), BAD);
        }
        if !(self.perms.0 && self.perms.1) {
            return ("Needs permissions".into(), WARN);
        }
        match &st.listening {
            Some(_) => ("Ready".into(), OK),
            None => ("Starting".into(), GREY),
        }
    }

    fn save(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.state.settings.lock().unwrap());
        self.state.save_settings();
    }

    /// Port or listen address changed since start.
    fn needs_restart(&self) -> bool {
        let s = self.state.settings.lock().unwrap();
        s.port != self.started_with.port || s.bind != self.started_with.bind
    }

    /// Remote access settings changed since start.
    fn remote_needs_restart(&self) -> bool {
        let s = self.state.settings.lock().unwrap();
        let w = &self.started_with;
        s.remote_access != w.remote_access
            || (s.remote_access && (s.keep_awake != w.keep_awake || s.relay_url.trim() != w.relay_url.trim()))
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
                    platform::ipc::cleanup();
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
            self.perms = sys::check_permissions(false);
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
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(20, 18)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    self.header(ui);
                    self.notice(ui);
                    // Missing permissions block everything else, so show them first.
                    let perms_ok = self.perms.0 && self.perms.1;
                    if sys::NEEDS_PERMISSIONS && !perms_ok {
                        self.permissions_card(ui);
                    }
                    self.session_card(ui);
                    self.pairing_card(ui);
                    self.remote_card(ui, &ctx);
                    self.devices_card(ui);
                    if sys::NEEDS_PERMISSIONS && perms_ok {
                        self.permissions_card(ui);
                    }
                    if let Some(text) = platform::ui::FIREWALL_NOTE {
                        card(ui, "Firewall", None, |ui| {
                            ui.label(note(text));
                        });
                    }
                    self.stream_card(ui);
                    self.network_card(ui);
                    self.updates_card(ui);
                    self.general_card(ui, &ctx);
                    self.advanced_card(ui, &ctx);
                });
            });
    }
}

impl HostApp {
    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Yansi").size(26.0).strong().color(TEXT));
            ui.label(RichText::new("Host").size(26.0).color(ACCENT_HI));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (line, color) = self.status_line();
                pill(ui, &line, color);
            });
        });
        let port = self.state.settings.lock().unwrap().port;
        let bound = &self.started_with.bind;
        let addr = if bound != "0.0.0.0" {
            format!("{bound}:{port}")
        } else if self.ips.is_empty() {
            "no network".to_string()
        } else {
            self.ips.iter().map(|ip| format!("{ip}:{port}")).collect::<Vec<_>>().join("   ")
        };
        ui.label(RichText::new(format!("{}   ·   {addr}", self.state.host_name)).color(DIM));
        ui.add_space(12.0);
    }

    fn notice(&mut self, ui: &mut egui::Ui) {
        let n = self.state.status.lock().unwrap().notice.clone();
        if let Some((text, at)) = n {
            if at.elapsed() < Duration::from_secs(8) {
                egui::Frame::new()
                    .fill(ACCENT.gamma_multiply(0.16))
                    .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(text).color(TEXT));
                    });
                ui.add_space(10.0);
            }
        }
    }

    fn pairing_card(&mut self, ui: &mut egui::Ui) {
        let active = self.state.active_code();
        let remaining = self.state.pairing.lock().unwrap().as_ref().map(|p| p.remaining());
        let waiting = active.is_some() && remaining.is_some();
        let chip = if waiting { Some(("Waiting for code", ACCENT_HI)) } else { None };
        card(ui, "Pair a device", chip, |ui| match (active, remaining) {
            (Some(code), Some(rem)) => {
                ui.label("Phone or tablet: open Yansi, tap Scan QR code and point it here.");
                ui.add_space(6.0);
                let link = self.state.pair_link().map(|l| l.encode()).unwrap_or_default();
                ui.vertical_centered(|ui| {
                    qr(ui, &link, 232.0);
                    ui.add_space(8.0);
                    ui.label(format!("Or open Yansi on the other device, choose this {MACHINE} and type:"));
                    ui.add_space(2.0);
                    egui::Frame::new()
                        .fill(FIELD)
                        .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.5)))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(28, 8))
                        .show(ui, |ui| {
                            let spaced = format!("{}  {}", &code[..3], &code[3..]);
                            ui.label(RichText::new(spaced).size(40.0).monospace().strong().color(TEXT));
                        });
                    ui.add_space(4.0);
                    let s = rem.as_secs();
                    ui.label(RichText::new(format!("Code expires in {}:{:02}", s / 60, s % 60)).color(DIM));
                    ui.horizontal(|ui| {
                        // Centre the two buttons by hand (a horizontal row starts at the left).
                        ui.add_space(((ui.available_width() - 230.0) / 2.0).max(0.0));
                        if ui.button("Copy pairing link").on_hover_text("Paste it into Yansi on another computer.").clicked() {
                            ui.ctx().copy_text(link.clone());
                        }
                        if ui.button("Cancel").clicked() {
                            self.state.cancel_pairing();
                        }
                    });
                });
            }
            _ => {
                ui.label(note(platform::ui::PAIR_NOTE));
                ui.add_space(2.0);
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
        let (path, color, lan) = match s.peer.as_str() {
            "internet (direct)" => ("Internet, direct", OK, false),
            "internet (relay)" => ("Internet, relay", WARN, false),
            p if p.starts_with("internet") => ("Internet", OK, false),
            _ => ("Local network", ACCENT_HI, true),
        };
        card(ui, "Now streaming", Some((path, color)), |ui| {
            let mins = s.since.elapsed().as_secs() / 60;
            ui.horizontal(|ui| {
                ui.label(RichText::new(&s.device).color(TEXT).size(17.0).strong());
                if lan {
                    ui.label(RichText::new(&s.peer).color(DIM));
                }
            });
            ui.label(RichText::new(format!("{}x{} at {} fps  ·  connected {} min", s.width, s.height, s.fps, mins)).color(DIM));
            if s.peer == "internet (relay)" {
                ui.label(note("Slow relay: a direct connection was not possible."));
            }
            if !stats.is_empty() {
                egui::Frame::new()
                    .fill(FIELD)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(stats).monospace().color(DIM));
                    });
            }
            if ui.add(danger("Disconnect")).clicked() {
                self.state.kick_session();
            }
        });
    }

    fn remote_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let r = self.state.status.lock().unwrap().remote.clone();
        let mut s = self.state.settings.lock().unwrap().clone();
        let before = s.clone();
        // The pill reflects what is running now (the toggle applies after a restart).
        let running = self.started_with.remote_access;
        let (label, color) = if !running {
            ("Off", GREY)
        } else if r.error.is_some() {
            ("Error", BAD)
        } else if r.online {
            ("Online", OK)
        } else {
            ("Connecting", WARN)
        };
        card(ui, "Remote access", Some((label, color)), |ui| {
            ui.label(note(format!(
                "Connect from anywhere: paired devices reach this {MACHINE} over the internet. \
                 Direct connection when possible, otherwise through a relay."
            )));
            if running {
                if let Some(id) = &r.id {
                    ui.add_space(2.0);
                    egui::Frame::new()
                        .fill(FIELD)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(note("Remote ID"));
                                    ui.label(RichText::new(short_id(id)).monospace().color(TEXT))
                                        .on_hover_text(id.as_str());
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.button("Copy ID").clicked() {
                                        ctx.copy_text(id.clone());
                                    }
                                });
                            });
                        });
                    ui.label(note(
                        "Devices paired on this network pick the ID up on their next connection. \
                         It can also be typed into Yansi on the other device.",
                    ));
                }
                if let Some(relay) = &r.relay {
                    ui.label(note(format!("Home relay: {relay}")));
                }
                if let Some(e) = &r.error {
                    ui.label(RichText::new(e).color(BAD).small());
                }
            }
            ui.add_space(4.0);
            ui.checkbox(&mut s.remote_access, "Allow connections from outside this network");
            ui.add_enabled(
                s.remote_access,
                egui::Checkbox::new(&mut s.keep_awake, format!("Keep this {MACHINE} awake (display can still sleep)")),
            );
            egui::CollapsingHeader::new(RichText::new("Advanced: own relay URL").color(DIM))
                .id_salt("relay")
                .default_open(!s.relay_url.is_empty())
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut s.relay_url)
                            .hint_text("https://relay.example.com")
                            .desired_width(f32::INFINITY),
                    );
                    ui.label(note("Leave empty to use the public relays."));
                });
        });
        if s != before {
            self.save(|cur| *cur = s);
        }
        if self.remote_needs_restart() {
            restart_bar(ui, "Remote access settings changed.");
        }
    }

    fn devices_card(&mut self, ui: &mut egui::Ui) {
        let devices = self.state.devices.lock().unwrap().clone();
        let connected = self.state.status.lock().unwrap().session.as_ref().map(|s| s.device.clone());
        card(ui, "Paired devices", None, |ui| {
            if devices.is_empty() {
                ui.label(note("No devices yet. Pair one above."));
            }
            let n = devices.len();
            for (i, d) in devices.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(&d.name).color(TEXT).strong());
                        if connected.as_deref() == Some(d.name.as_str()) {
                            pill(ui, "Connected", OK);
                        } else {
                            ui.label(note(ago(d.last_seen)));
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.confirm_remove.as_deref() == Some(d.id.as_str()) {
                            if ui.add(danger("Remove")).clicked() {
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
                if i + 1 < n {
                    ui.separator();
                }
            }
        });
    }

    fn permissions_card(&mut self, ui: &mut egui::Ui) {
        let (screen, ax) = self.perms;
        let chip = if screen && ax { ("All set", OK) } else { ("Action needed", BAD) };
        card(ui, "Permissions", Some(chip), |ui| {
            let row = |ui: &mut egui::Ui, ok: bool, name: &str, why: &str, anchor: &str| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(name).color(TEXT));
                        ui.label(note(why));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ok {
                            pill(ui, "Allowed", OK);
                        } else {
                            if ui.add(primary("Open Settings")).clicked() {
                                platform::ui::open_settings_pane(anchor);
                            }
                            pill(ui, "Missing", BAD);
                        }
                    });
                });
            };
            row(ui, screen, "Screen Recording", "Needed to send the picture.", "Privacy_ScreenCapture");
            ui.separator();
            row(ui, ax, "Accessibility", "Needed for mouse and keyboard control.", "Privacy_Accessibility");
            if !(screen && ax) {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Ask again").clicked() {
                        self.perms = sys::check_permissions(true);
                    }
                    if ui.button("Restart Yansi Host").clicked() {
                        crate::restart();
                    }
                });
                ui.label(note("After allowing Yansi Host in System Settings, restart it once."));
            }
        });
    }

    fn stream_card(&mut self, ui: &mut egui::Ui) {
        let mut s = self.state.settings.lock().unwrap().clone();
        let before = s.clone();
        card(ui, "Picture", None, |ui| {
            egui::Grid::new("stream").num_columns(2).spacing([18.0, 12.0]).show(ui, |ui| {
                ui.label(RichText::new("Display").color(DIM));
                let current = self.displays.get(s.display).cloned().unwrap_or_else(|| format!("Display {}", s.display + 1));
                egui::ComboBox::from_id_salt("display").selected_text(current).width(260.0).show_ui(ui, |ui| {
                    for (i, name) in self.displays.iter().enumerate() {
                        ui.selectable_value(&mut s.display, i, name);
                    }
                });
                ui.end_row();

                ui.label(RichText::new("Resolution").color(DIM));
                let mut pct = (s.scale * 100.0).round() as u32;
                ui.add(egui::Slider::new(&mut pct, 50..=100).suffix(" %").step_by(5.0));
                s.scale = pct as f32 / 100.0;
                ui.end_row();

                ui.label(RichText::new("Clipboard").color(DIM));
                ui.checkbox(&mut s.clipboard, "Share copied text with the connected device");
                ui.end_row();

                ui.label(RichText::new(format!("{MACHINE} cursor")).color(DIM));
                ui.checkbox(&mut s.show_cursor, format!("Draw the {MACHINE} cursor into the picture"));
                ui.end_row();

                ui.label(RichText::new("Packet pacing").color(DIM));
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
            ui.add_space(2.0);
            ui.label(note(
                "Quality, frame rate and bitrate are chosen on the viewing computer. Changes here apply on the next connection.",
            ));
        });
        if s != before {
            self.save(|cur| *cur = s);
        }
    }

    fn network_card(&mut self, ui: &mut egui::Ui) {
        let mut s = self.state.settings.lock().unwrap().clone();
        let before = s.clone();
        card(ui, "Local network", None, |ui| {
            ui.checkbox(&mut s.discovery, format!("Let computers on this network find this {MACHINE}"));
            ui.add_space(2.0);
            egui::Grid::new("net").num_columns(2).spacing([18.0, 12.0]).show(ui, |ui| {
                ui.label(RichText::new("Port").color(DIM));
                if ui.add(egui::TextEdit::singleline(&mut self.port_text).desired_width(80.0)).changed() {
                    if let Ok(p) = self.port_text.trim().parse::<u16>() {
                        if p >= 1024 {
                            s.port = p;
                        }
                    }
                }
                ui.end_row();
                ui.label(RichText::new("Listen on").color(DIM));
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
            ui.add_space(2.0);
            ui.label(note(
                "Use Yansi only on networks you trust. Never forward this port on your router: \
                 use Remote access for connections from outside.",
            ));
        });
        if s != before {
            self.save(|cur| *cur = s);
        }
        if self.needs_restart() {
            restart_bar(ui, "Port or address changed.");
        }
    }

    fn updates_card(&mut self, ui: &mut egui::Ui) {
        use crate::update::{self, State};
        let st = update::get();
        let chip = matches!(st, State::Available(_)).then_some(("New version", ACCENT));
        card(ui, "Updates", chip, |ui| {
            let mut auto = self.state.settings.lock().unwrap().auto_update;
            if update::SELF_INSTALL
                && ui.checkbox(&mut auto, "Install updates automatically when no device is connected").changed()
            {
                self.save(|s| s.auto_update = auto);
            }
            match &st {
                State::Idle => {}
                State::Checking => {
                    ui.label(note("Checking for updates…"));
                }
                State::UpToDate => {
                    ui.label(note(format!("Version {} is the latest.", env!("CARGO_PKG_VERSION"))));
                }
                State::Available(r) => {
                    ui.label(RichText::new(format!("Yansi Host {} is available.", r.version)).color(TEXT));
                    if self.state.status.lock().unwrap().session.is_some() {
                        ui.label(note("Updating restarts Yansi Host and ends the current session."));
                    }
                    ui.horizontal(|ui| {
                        if ui.add(primary(if update::SELF_INSTALL { "Update now" } else { "Download" })).clicked() {
                            update::install(r.clone());
                        }
                        if ui.button("What's new").clicked() {
                            update::open_url(&r.page);
                        }
                    });
                }
                State::Installing(step) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(step).color(TEXT));
                    });
                }
                State::Failed(e) => {
                    ui.label(RichText::new(format!("Update failed: {e}")).color(WARN));
                }
            }
            if ui.add_enabled(!update::busy(), egui::Button::new("Check for updates")).clicked() {
                update::check();
            }
        });
    }

    fn general_card(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        card(ui, "General", None, |ui| {
            if ui.checkbox(&mut self.login_on, "Start Yansi Host when I log in").changed() {
                let r = if self.login_on { login::enable() } else { login::disable() };
                if let Err(e) = r {
                    log(format!("start at login: {e}"));
                    self.login_on = login::enabled();
                }
            }
            ui.label(note(platform::ui::TRAY_CLOSE_NOTE));
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if ui.button("Restart").clicked() {
                    crate::restart();
                }
                if ui.add(danger("Quit Yansi Host")).clicked() {
                    platform::ipc::cleanup();
                    std::process::exit(0);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(DIM).small());
                });
            });
        });
    }

    fn advanced_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::CollapsingHeader::new(RichText::new("Advanced").color(DIM)).id_salt("adv").show(ui, |ui| {
            if self.master.is_none() {
                self.master = std::fs::read_to_string(crate::state::master_key_path()).ok().map(|s| s.trim().to_string());
            }
            let master_chip = if self.master.is_some() { ("On", WARN) } else { ("Off", GREY) };
            card(ui, "Master key (older clients)", Some(master_chip), |ui| {
                ui.label(note(
                    "Clients before 0.2 connect with one shared key instead of a pairing code. Leave it off unless you need it.",
                ));
                match self.master.clone() {
                    Some(k) => {
                        egui::Frame::new()
                            .fill(FIELD)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if self.show_master {
                                    ui.label(RichText::new(&k).monospace().small().color(TEXT));
                                } else {
                                    ui.label(RichText::new("•".repeat(24)).monospace().color(DIM));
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
                                if ui.add(danger("Really make a new key?")).clicked() {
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
                        if ui.button("Create master key").clicked() {
                            let _ = crate::load_or_create_master_key(false);
                            self.master = None;
                        }
                    }
                }
            });
            card(ui, "Log", None, |ui| {
                let lines: Vec<String> = self.state.log.lock().unwrap().iter().cloned().collect();
                egui::Frame::new()
                    .fill(FIELD)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical().max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for l in lines {
                                ui.label(RichText::new(l).monospace().small().color(DIM));
                            }
                        });
                    });
                if ui.button("Copy log").clicked() {
                    let all = self.state.log.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
                    ctx.copy_text(all);
                }
            });
        });
    }
}
