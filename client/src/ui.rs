//! Launcher (saved Macs, discovery, pairing, settings) and the in-stream menu.
#![allow(deprecated)] // egui 0.38 renames (Id::new, horizontal_align); old names still work.

use crate::{Action, App};
use egui::{Color32, CornerRadius, RichText, Stroke, Vec2};

// ---- Theme: keep in step with host/src/ui.rs so both apps look like one product. ----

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

pub fn setup_style(ctx: &egui::Context) {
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
        use egui::{FontFamily::Proportional, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Heading, FontId::new(22.0, Proportional));
        s.text_styles.insert(TextStyle::Body, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.5, Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5, egui::FontFamily::Monospace));
    });
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    ui.add_space(8.0);
    r
}

/// Small upper-case section header (launcher lists, settings groups).
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(title.to_uppercase()).size(12.0).strong().color(DIM));
    ui.add_space(2.0);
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

/// Key name drawn as a small key cap.
fn keycap(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(Color32::from_white_alpha(22))
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(40)))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(TEXT)).extend());
        });
}

/// The one main action of a card.
fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(ACCENT)
        .stroke(Stroke::new(1.0, ACCENT_HI))
}

/// Destructive action (Disconnect, Forget).
fn danger(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(BAD))
        .fill(BAD.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, BAD.gamma_multiply(0.40)))
}

/// Secondary explanatory text.
fn note(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(DIM).small()
}

/// Pill for a connection path label from `Conn::path_label`.
fn path_pill(label: &str) -> (&'static str, Color32) {
    if label.contains("relay") {
        ("Internet, relay", WARN)
    } else if label.contains("internet") {
        ("Internet, direct", OK)
    } else {
        ("Local network", ACCENT_HI)
    }
}

/// "abcdefgh...12345678" for long ids (display only).
fn short_id(id: &str) -> String {
    if id.len() > 20 && id.is_ascii() {
        format!("{}…{}", &id[..8], &id[id.len() - 8..])
    } else {
        id.to_string()
    }
}

pub fn draw(app: &mut App, ui: &mut egui::Ui) {
    if app.session.is_some() {
        overlay(app, ui);
    } else {
        launcher(app, ui);
        pair_dialog(app, ui);
    }
}

fn launcher(app: &mut App, ui: &mut egui::Ui) {
    if app.show_settings {
        egui::Panel::right("settings")
            .resizable(false)
            .exact_size(340.0)
            .frame(
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .inner_margin(egui::Margin::symmetric(20, 18)),
            )
            .show(ui, |ui| settings(app, ui));
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(24, 20)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Yansi").size(28.0).strong().color(TEXT));
                ui.label(RichText::new("your other devices, on this screen").color(DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if app.show_settings { "Close settings" } else { "Settings" };
                    if ui.button(label).clicked() {
                        app.show_settings = !app.show_settings;
                    }
                });
            });
            if let Some((text, err)) = app.banner.clone() {
                ui.add_space(8.0);
                let c = if err { BAD } else { OK };
                egui::Frame::new()
                    .fill(c.gamma_multiply(0.14))
                    .stroke(Stroke::new(1.0, c.gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(text).color(TEXT));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("×").on_hover_text("Dismiss").clicked() {
                                    app.banner = None;
                                }
                            });
                        });
                    });
            }
            update_banner(app, ui);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                saved_hosts(app, ui);
                discovered(app, ui);
                add_by_address(app, ui);
                share_card(app, ui);
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(note("While connected:"));
                    keycap(ui, "F11");
                    ui.label(note("fullscreen,"));
                    keycap(ui, "Ctrl + Alt + Shift + M");
                    ui.label(note("menu,"));
                    keycap(ui, "Ctrl + Alt + Shift + Q");
                    ui.label(note("disconnect"));
                });
            });
        });
}

fn online(app: &App, ip: Option<std::net::IpAddr>, name: &str) -> bool {
    app.discovered.iter().any(|(a, n)| Some(a.ip()) == ip || n == name)
}

fn saved_hosts(app: &mut App, ui: &mut egui::Ui) {
    section(ui, "Your devices");
    if app.cfg.hosts.is_empty() {
        card(ui, |ui| {
            ui.label(RichText::new("Nothing paired yet. Pair a device from the list below.").color(DIM));
        });
        return;
    }
    let hosts = app.cfg.hosts.clone();
    for (i, h) in hosts.iter().enumerate() {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&h.name).size(17.0).strong().color(TEXT));
                        if online(app, h.ip(), &h.name) {
                            pill(ui, "Online", OK);
                        }
                        if h.remote_id.is_empty() {
                            pill(ui, "This network", GREY)
                                .on_hover_text("Reachable on this network only. Connect once on the same network to enable Anywhere.");
                        } else {
                            pill(ui, "Anywhere", ACCENT_HI).on_hover_text("Reachable from outside this network too.");
                        }
                    });
                    let kind = if h.device_id == proto::pair::hex(&[0u8; 16]) { "  ·  master key" } else { "" };
                    let addr = if h.addr.is_empty() { "Remote ID only".to_string() } else { h.addr.clone() };
                    ui.label(note(format!("{addr}{kind}")));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let connecting_this = app.connecting.as_ref().is_some_and(|(_, n)| *n == h.name);
                    if connecting_this {
                        if ui.button("Cancel").clicked() {
                            app.actions.push(Action::CancelConnect);
                        }
                        ui.spinner();
                        ui.label(RichText::new("Connecting").color(DIM));
                    } else if app.confirm_forget == Some(i) {
                        if ui.add(danger("Forget")).clicked() {
                            app.actions.push(Action::Forget(i));
                        }
                        if ui.button("Keep").clicked() {
                            app.confirm_forget = None;
                        }
                    } else {
                        let enabled = app.connecting.is_none();
                        if ui.add_enabled(enabled, primary("Connect")).clicked() {
                            app.actions.push(Action::Connect(i));
                        }
                        if ui.button("Forget").clicked() {
                            app.confirm_forget = Some(i);
                        }
                    }
                });
            });
        });
    }
}

fn discovered(app: &mut App, ui: &mut egui::Ui) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("ON THIS NETWORK").size(12.0).strong().color(DIM));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.discovering {
                ui.spinner();
            } else if ui.small_button("Refresh").clicked() {
                app.actions.push(Action::Discover);
            }
        });
    });
    ui.add_space(2.0);
    let new: Vec<_> = app
        .discovered
        .iter()
        .filter(|(a, n)| !app.cfg.hosts.iter().any(|h| h.ip() == Some(a.ip()) || &h.name == n))
        .cloned()
        .collect();
    if new.is_empty() {
        card(ui, |ui| {
            let t = if app.discovering {
                "Looking for computers and phones..."
            } else if app.discovered.is_empty() {
                "Nothing found. Start Yansi Host on the other computer, or tap Share this screen in Yansi on the phone."
            } else {
                "Every device found here is already paired."
            };
            ui.label(RichText::new(t).color(DIM));
        });
        return;
    }
    for (addr, name) in new {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new(&name).size(16.0).strong().color(TEXT));
                    ui.label(note(addr.ip().to_string()));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(primary("Pair")).clicked() {
                        app.actions.push(Action::OpenPair { name: name.clone(), addr: addr.to_string() });
                    }
                });
            });
        });
    }
}

fn add_by_address(app: &mut App, ui: &mut egui::Ui) {
    section(ui, "Add a device");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let field_w = (ui.available_width() - 90.0).clamp(200.0, 520.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut app.add_addr)
                    .hint_text("Address, Remote ID or pairing link")
                    .desired_width(field_w),
            );
            let go = ui.add_enabled(!app.add_addr.trim().is_empty(), primary("Pair")).clicked()
                || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !app.add_addr.trim().is_empty());
            if go {
                let a = app.add_addr.trim().to_string();
                app.actions.push(Action::OpenPair { name: a.clone(), addr: a });
            }
        });
        ui.label(note(
            "For a device that is not in the list (other network, VPN). A pairing link, copied in Yansi on the \
             other device, needs no code.",
        ));
    });
}

/// The other direction: this computer's screen on a phone or another computer.
fn share_card(app: &mut App, ui: &mut egui::Ui) {
    section(ui, "This computer's screen");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 190.0).max(160.0));
                ui.label(RichText::new("Show it on a phone or another computer").size(16.0).strong().color(TEXT));
                ui.label(note("Yansi Host shows a QR code: scan it with Yansi on the phone. One scan pairs both ways."));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if app.host_here { "Open Yansi Host" } else { "Get Yansi Host" };
                if ui.button(label).clicked() {
                    app.actions.push(Action::ShareThisComputer);
                }
            });
        });
    });
}

fn pair_dialog(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(p) = &mut app.pair else { return };
    let mut close = false;
    let mut submit = false;
    egui::Modal::new(egui::Id::new("pair"))
        .frame(
            egui::Frame::new()
                .fill(CARD)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(egui::Margin::same(22)),
        )
        .show(&ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(format!("Pair with {}", short_id(&p.name))).size(19.0).strong().color(TEXT));
            ui.add_space(6.0);
            if !p.busy || !proto::link::is_link(&p.addr) {
                ui.label("1. On a computer: click the Yansi Host icon (menu bar or tray), then Pair New Device. On a phone: open Yansi, then Share this screen.");
                ui.label("2. Type the 6-digit code it shows:");
            }
            ui.add_space(8.0);
            let r = ui.add_enabled(
                !p.busy,
                egui::TextEdit::singleline(&mut p.code)
                    .font(egui::FontId::monospace(30.0))
                    .hint_text("000000")
                    .char_limit(7)
                    .desired_width(200.0)
                    .margin(egui::Margin::symmetric(10, 8))
                    .horizontal_align(egui::Align::Center),
            );
            if p.focus {
                r.request_focus();
                p.focus = false;
            }
            p.code.retain(|c| c.is_ascii_digit());
            let ready = p.code.len() == 6;
            if ready && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if let Some(e) = &p.error {
                ui.label(RichText::new(e).color(BAD));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if p.busy {
                    ui.spinner();
                    ui.label(RichText::new("Pairing...").color(DIM));
                } else {
                    if ui.add_enabled(ready, primary("Pair")).clicked() {
                        submit = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                }
            });
            // Auto-submit when the 6th digit is typed.
            if ready && !p.busy && r.changed() {
                submit = true;
            }
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !p.busy {
        close = true;
    }
    if close {
        app.pair = None;
    } else if submit {
        app.actions.push(Action::SubmitPair);
    }
}

fn settings(app: &mut App, ui: &mut egui::Ui) {
    let before = app.cfg.settings.clone();
    let s = &mut app.cfg.settings;
    ui.label(RichText::new("Settings").size(20.0).strong().color(TEXT));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().slider_width = 180.0;
        section(ui, "Picture");
        ui.label("Bitrate");
        ui.add(egui::Slider::new(&mut s.bitrate_mbps, 5..=150).suffix(" Mbit/s"));
        ui.label(note("Higher = sharper. 30-60 is good on 5 GHz Wi-Fi, 100+ on cable."));
        ui.label("Frame rate");
        ui.horizontal(|ui| {
            for f in [30u16, 60, 120] {
                ui.selectable_value(&mut s.fps, f, format!("{f} fps"));
            }
        });
        ui.label("Loss protection");
        ui.add(egui::Slider::new(&mut s.fec_pct, 0..=50).suffix(" %"));
        ui.label(note("Extra repair data against Wi-Fi packet loss."));

        section(ui, "Internet");
        ui.label("Bitrate over the internet");
        ui.add(egui::Slider::new(&mut s.remote_mbps, 1..=50).suffix(" Mbit/s"));
        ui.label(note("Lowered automatically when the connection is weak."));
        ui.label("Own relay URL (optional)");
        ui.add(
            egui::TextEdit::singleline(&mut s.relay_url)
                .hint_text("https://relay.example.com")
                .desired_width(f32::INFINITY),
        );
        ui.label(note("Leave empty to use the public relays."));

        section(ui, "Keyboard");
        ui.checkbox(&mut s.swap_ctrl_cmd, "Ctrl works as Cmd on a Mac (Ctrl+C copies)");
        ui.checkbox(&mut s.iso_swap, "Swap the < > key and the key under Esc");

        section(ui, "Clipboard");
        ui.checkbox(&mut s.share_clipboard, "Share copied text with the other device (both ways)");

        section(ui, "Window");
        ui.checkbox(&mut s.fullscreen, "Go fullscreen when connected");
        ui.checkbox(&mut s.vsync, "VSync (smoother, about 1 frame more delay)");
        ui.checkbox(&mut s.view_only, "View only (never send mouse or keyboard)");
        if s.vsync != before.vsync {
            ui.label(RichText::new("VSync applies after restarting Yansi.").color(WARN).small());
        }

        section(ui, "Updates");
        let store = crate::update::store_package();
        if !store {
            ui.checkbox(&mut s.auto_update, "Check for updates when Yansi starts");
        }
        ui.horizontal(|ui| {
            let busy = app.updater.busy();
            let check = if store { "Check in Microsoft Store" } else { "Check for updates" };
            if ui.add_enabled(!busy, egui::Button::new(check)).clicked() {
                app.updater.check(false);
            }
            if let Some(r) = match app.updater.get() {
                crate::update::State::Available(r) => Some(r),
                _ => None,
            } {
                let label = if crate::update::SELF_INSTALL { "Install" } else { "Download" };
                if ui.add(primary(label)).clicked() {
                    app.updater.install(r);
                }
            }
        });
        let (text, color) = update_status(&app.updater.get());
        if !text.is_empty() {
            ui.label(RichText::new(text).color(color).small());
        }

        section(ui, "About");
        ui.label(RichText::new(format!("Yansi {}", env!("CARGO_PKG_VERSION"))).color(BODY));
        ui.label(note(format!("This computer: {}", crate::config::device_name())));
        ui.label(note(crate::config::config_path().display().to_string()));
    });
    if app.cfg.settings != before {
        app.actions.push(Action::SaveConfig);
    }
}

fn update_status(st: &crate::update::State) -> (String, Color32) {
    use crate::update::State;
    match st {
        State::Idle => (String::new(), DIM),
        State::Checking => ("Checking…".into(), DIM),
        State::UpToDate => (format!("Yansi {} is the latest version.", env!("CARGO_PKG_VERSION")), OK),
        State::Available(r) => (format!("Yansi {} is available.", r.version), ACCENT),
        State::Downloading(p) => (format!("Downloading the update… {p} %"), DIM),
        State::Installing => ("Installing. Yansi restarts by itself.".into(), DIM),
        State::Failed(e) => (format!("Update failed: {e}"), BAD),
        State::Store => ("Microsoft Store keeps Yansi up to date.".into(), DIM),
    }
}

/// "New version" strip on the start screen.
fn update_banner(app: &mut App, ui: &mut egui::Ui) {
    use crate::update::State;
    let st = app.updater.get();
    let show = match &st {
        State::Available(_) => !*app.updater.dismissed.lock().unwrap(),
        State::Downloading(_) | State::Installing => true,
        _ => false,
    };
    if !show {
        return;
    }
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(ACCENT.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(update_status(&st).0).color(TEXT));
                if let State::Downloading(p) = st {
                    ui.add(egui::ProgressBar::new(p as f32 / 100.0).desired_width(160.0));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let State::Available(r) = st {
                        if ui.small_button("×").on_hover_text("Later").clicked() {
                            *app.updater.dismissed.lock().unwrap() = true;
                        }
                        let label = if crate::update::SELF_INSTALL { "Update now" } else { "Download" };
                        if ui.add(primary(label)).clicked() {
                            app.updater.install(r);
                        }
                    }
                });
            });
        });
}

fn overlay(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    if !app.menu_open {
        // Short hint after connecting / entering fullscreen.
        egui::Area::new(egui::Id::new("hint"))
            .anchor(egui::Align2::CENTER_TOP, [0.0, 14.0])
            .interactable(false)
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(0x10, 0x12, 0x17, 215))
                    .stroke(Stroke::new(1.0, Color32::from_white_alpha(28)))
                    .corner_radius(CornerRadius::same(255))
                    .inner_margin(egui::Margin::symmetric(16, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            keycap(ui, "F11");
                            ui.label(RichText::new("fullscreen").color(BODY));
                            ui.label(RichText::new("·").color(DIM));
                            keycap(ui, "Ctrl + Alt + Shift + M");
                            ui.label(RichText::new("Yansi menu").color(BODY));
                        });
                    });
            });
        return;
    }
    let Some(s) = &app.session else { return };
    let name = s.name.clone();
    let mins = s.started.elapsed().as_secs() / 60;
    let (w, h) = (s.conn.width, s.conn.height);
    let path = s.conn.path_label();
    let internet = path.contains("internet");
    let live = app.live.clone();
    let phone = app.phone();
    egui::Window::new("menu")
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 16.0])
        .frame(
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(0x19, 0x1c, 0x23, 248))
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(egui::Margin::same(18)),
        )
        .show(&ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&name).size(18.0).strong().color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{mins} min")).color(DIM));
                });
            });
            ui.horizontal(|ui| {
                let (label, color) = path_pill(path);
                pill(ui, label, color).on_hover_text(format!("Connection: {path}"));
            });
            if path.contains("relay") {
                ui.label(RichText::new("Slow relay: direct connection was not possible.").color(WARN).small());
            }
            egui::Frame::new()
                .fill(FIELD)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::Grid::new("live").num_columns(4).spacing([14.0, 4.0]).show(ui, |ui| {
                        let stat = |ui: &mut egui::Ui, k: &str, v: String| {
                            ui.label(RichText::new(k).color(DIM).small());
                            ui.label(RichText::new(v).monospace().color(TEXT));
                        };
                        stat(ui, "picture", format!("{w}x{h}"));
                        stat(ui, "frames", format!("{:.0} fps", live.fps));
                        ui.end_row();
                        stat(ui, "data", format!("{:.1} Mbit/s", live.mbps));
                        stat(ui, "ping", format!("{:.1} ms", live.rtt_ms));
                        ui.end_row();
                        stat(ui, "delay", format!("~{:.0} ms", live.latency_ms));
                        stat(ui, "decode", format!("{:.1} ms", live.decode_ms));
                        ui.end_row();
                        stat(ui, "repaired", live.fec.to_string());
                        stat(ui, "lost", live.lost.to_string());
                        ui.end_row();
                    });
                });
            ui.add_space(2.0);
            if internet {
                // Over the internet the bitrate is capped and adapted automatically; the cap is
                // read when connecting.
                ui.label("Bitrate over the internet");
                let r = ui.add(egui::Slider::new(&mut app.cfg.settings.remote_mbps, 1..=50).suffix(" Mbit/s"));
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    app.actions.push(Action::SaveConfig);
                }
                ui.label(note("Applies on the next connection. Lowered automatically when the connection is weak."));
            } else {
                ui.label("Bitrate");
                let r = ui.add(egui::Slider::new(&mut app.cfg.settings.bitrate_mbps, 5..=150).suffix(" Mbit/s"));
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    app.actions.push(Action::SetBitrate(app.cfg.settings.bitrate_mbps * 1000));
                    app.actions.push(Action::SaveConfig);
                }
            }
            if phone {
                ui.horizontal(|ui| {
                    for (label, key) in [
                        ("Back", proto::msg::KEY_PHONE_BACK),
                        ("Home", proto::msg::KEY_PHONE_HOME),
                        ("Recent apps", proto::msg::KEY_PHONE_RECENTS),
                    ] {
                        if ui.button(label).clicked() {
                            app.actions.push(Action::Tap(key));
                        }
                    }
                });
                ui.label(note("In the picture: right click = Back, middle click = Home, Esc = Back."));
            }
            if ui.checkbox(&mut app.cfg.settings.swap_ctrl_cmd, "Ctrl works as Cmd").changed() {
                app.actions.push(Action::SaveConfig);
            }
            if ui.checkbox(&mut app.cfg.settings.iso_swap, "Swap < > and the key under Esc").changed() {
                app.actions.push(Action::SaveConfig);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add(primary("Back")).clicked() {
                    app.actions.push(Action::CloseMenu);
                }
                if ui.button("Fullscreen").clicked() {
                    app.actions.push(Action::ToggleFullscreen);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(danger("Disconnect")).clicked() {
                        app.actions.push(Action::Disconnect);
                    }
                });
            });
            ui.label(note("Esc or Ctrl + Alt + Shift + M closes this menu."));
        });
}
