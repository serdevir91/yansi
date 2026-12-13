//! Launcher (saved Macs, discovery, pairing, settings) and the in-stream menu.
#![allow(deprecated)] // egui 0.38 renames (Id::new, horizontal_align); old names still work.

use crate::{Action, App};
use egui::{Color32, CornerRadius, RichText, Stroke, Vec2};
use std::time::Instant;

const ACCENT: Color32 = Color32::from_rgb(0x4c, 0x8d, 0xff);
const OK: Color32 = Color32::from_rgb(0x3d, 0xd6, 0x8c);
const BAD: Color32 = Color32::from_rgb(0xff, 0x5c, 0x5c);
const CARD: Color32 = Color32::from_rgb(0x1f, 0x22, 0x29);
const BG: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
const DIM: Color32 = Color32::from_rgb(0x9a, 0xa1, 0xad);

pub fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(0x11, 0x13, 0x17);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(7);
    }
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x2a, 0x2e, 0x37);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x34, 0x39, 0x44);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size.y = 26.0;
        use egui::{FontFamily::Proportional, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.5, Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5, egui::FontFamily::Monospace));
    });
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).size(15.0).strong().color(Color32::WHITE));
}

fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong()).fill(ACCENT)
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
    let ctx = ui.ctx().clone();
    if app.show_settings {
        egui::Panel::right("settings")
            .resizable(false)
            .exact_size(320.0)
            .frame(egui::Frame::new().fill(CARD).inner_margin(egui::Margin::same(16)))
            .show(ui, |ui| settings(app, ui));
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::same(20)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Yansi").size(28.0).strong().color(Color32::WHITE));
                ui.label(RichText::new("control your Mac from here").color(DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if app.show_settings { "Close settings" } else { "Settings" };
                    if ui.button(label).clicked() {
                        app.show_settings = !app.show_settings;
                    }
                });
            });
            if let Some((text, err)) = app.banner.clone() {
                ui.add_space(6.0);
                let c = if err { BAD } else { OK };
                egui::Frame::new()
                    .fill(c.gamma_multiply(0.18))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(text).color(Color32::WHITE));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("x").clicked() {
                                    app.banner = None;
                                }
                            });
                        });
                    });
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                saved_hosts(app, ui);
                discovered(app, ui);
                add_by_address(app, ui);
                ui.add_space(10.0);
                ui.label(
                    RichText::new(
                        "While connected: F11 toggles fullscreen, Ctrl + Alt + Shift + M opens the menu, Ctrl + Alt + Shift + Q disconnects.",
                    )
                    .color(DIM)
                    .small(),
                );
            });
        });
    let _ = ctx;
}

fn online(app: &App, ip: Option<std::net::IpAddr>, name: &str) -> bool {
    app.discovered.iter().any(|(a, n)| Some(a.ip()) == ip || n == name)
}

fn saved_hosts(app: &mut App, ui: &mut egui::Ui) {
    section(ui, "Your Macs");
    if app.cfg.hosts.is_empty() {
        card(ui, |ui| {
            ui.label(RichText::new("No Macs yet. Pair one from the list below.").color(DIM));
        });
        return;
    }
    let hosts = app.cfg.hosts.clone();
    for (i, h) in hosts.iter().enumerate() {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&h.name).size(17.0).strong().color(Color32::WHITE));
                        if online(app, h.ip(), &h.name) {
                            ui.label(RichText::new("online").color(OK).small());
                        }
                    });
                    let kind = if h.device_id == proto::pair::hex(&[0u8; 16]) { " · master key" } else { "" };
                    ui.label(RichText::new(format!("{}{kind}", h.addr)).color(DIM).small());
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
                        if ui.button(RichText::new("Forget").color(BAD).strong()).clicked() {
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
        ui.add_space(4.0);
    }
}

fn discovered(app: &mut App, ui: &mut egui::Ui) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Macs on this network").size(15.0).strong().color(Color32::WHITE));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| {
            if app.discovering {
                ui.spinner();
            } else if ui.small_button("Refresh").clicked() {
                app.actions.push(Action::Discover);
            }
        });
    });
    let new: Vec<_> = app
        .discovered
        .iter()
        .filter(|(a, n)| !app.cfg.hosts.iter().any(|h| h.ip() == Some(a.ip()) || &h.name == n))
        .cloned()
        .collect();
    if new.is_empty() {
        card(ui, |ui| {
            let t = if app.discovering {
                "Looking for Macs running Yansi Host..."
            } else if app.discovered.is_empty() {
                "No Mac found. Is Yansi Host running on the Mac, on the same network?"
            } else {
                "All Macs found here are already paired."
            };
            ui.label(RichText::new(t).color(DIM));
        });
        return;
    }
    for (addr, name) in new {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&name).size(16.0).strong().color(Color32::WHITE));
                    ui.label(RichText::new(addr.ip().to_string()).color(DIM).small());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(primary("Pair")).clicked() {
                        app.actions.push(Action::OpenPair { name: name.clone(), addr: addr.to_string() });
                    }
                });
            });
        });
        ui.add_space(4.0);
    }
}

fn add_by_address(app: &mut App, ui: &mut egui::Ui) {
    section(ui, "Add a Mac by address");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut app.add_addr).hint_text("192.168.1.20 or mac.local").desired_width(260.0),
            );
            let go = ui.add_enabled(!app.add_addr.trim().is_empty(), egui::Button::new("Pair")).clicked()
                || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !app.add_addr.trim().is_empty());
            if go {
                let a = app.add_addr.trim().to_string();
                app.actions.push(Action::OpenPair { name: a.clone(), addr: a });
            }
        });
        ui.label(
            RichText::new("Use this when the Mac is not found automatically (another subnet, VPN).").color(DIM).small(),
        );
    });
}

fn pair_dialog(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(p) = &mut app.pair else { return };
    let mut close = false;
    let mut submit = false;
    egui::Modal::new(egui::Id::new("pair")).show(&ctx, |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new(format!("Pair with {}", p.name)).size(18.0).strong().color(Color32::WHITE));
        ui.add_space(4.0);
        ui.label("1. On the Mac, click the Yansi icon in the menu bar and choose Pair New Device.");
        ui.label("2. Type the 6-digit code it shows:");
        ui.add_space(6.0);
        let r = ui.add_enabled(
            !p.busy,
            egui::TextEdit::singleline(&mut p.code)
                .font(egui::FontId::monospace(30.0))
                .hint_text("000000")
                .char_limit(7)
                .desired_width(200.0)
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
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if p.busy {
                ui.spinner();
                ui.label("Pairing...");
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
    ui.label(RichText::new("Settings").size(18.0).strong().color(Color32::WHITE));
    egui::ScrollArea::vertical().show(ui, |ui| {
        section(ui, "Picture");
        ui.label("Bitrate");
        ui.add(egui::Slider::new(&mut s.bitrate_mbps, 5..=150).suffix(" Mbit/s"));
        ui.label(RichText::new("Higher = sharper. 30-60 is good on 5 GHz Wi-Fi, 100+ on cable.").color(DIM).small());
        ui.label("Frame rate");
        ui.horizontal(|ui| {
            for f in [30u16, 60, 120] {
                ui.selectable_value(&mut s.fps, f, format!("{f} fps"));
            }
        });
        ui.label("Loss protection");
        ui.add(egui::Slider::new(&mut s.fec_pct, 0..=50).suffix(" %"));
        ui.label(RichText::new("Extra repair data against Wi-Fi packet loss.").color(DIM).small());

        section(ui, "Keyboard");
        ui.checkbox(&mut s.swap_ctrl_cmd, "Ctrl works as Cmd (Ctrl+C copies)");
        ui.checkbox(&mut s.iso_swap, "Swap the < > key and the key under Esc");

        section(ui, "Clipboard");
        ui.checkbox(&mut s.share_clipboard, "Share copied text with the Mac (both ways)");

        section(ui, "Window");
        ui.checkbox(&mut s.fullscreen, "Go fullscreen when connected");
        ui.checkbox(&mut s.vsync, "VSync (smoother, about 1 frame more delay)");
        ui.checkbox(&mut s.view_only, "View only (never send mouse or keyboard)");
        if s.vsync != before.vsync {
            ui.label(RichText::new("VSync applies after restarting Yansi.").color(DIM).small());
        }

        section(ui, "About");
        ui.label(RichText::new(format!("Yansi {}", env!("CARGO_PKG_VERSION"))).color(DIM));
        ui.label(RichText::new(format!("This computer: {}", crate::config::device_name())).color(DIM).small());
        ui.label(RichText::new(crate::config::config_path().display().to_string()).color(DIM).small());
    });
    if app.cfg.settings != before {
        app.actions.push(Action::SaveConfig);
    }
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
                    .fill(Color32::from_black_alpha(190))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(egui::Margin::symmetric(14, 6))
                    .show(ui, |ui| {
                        ui.label(RichText::new("F11 fullscreen  ·  Ctrl + Alt + Shift + M  Yansi menu").color(Color32::WHITE));
                    });
            });
        return;
    }
    let Some(s) = &app.session else { return };
    let name = s.name.clone();
    let mins = s.started.elapsed().as_secs() / 60;
    let (w, h) = (s.conn.width, s.conn.height);
    let live = app.live.clone();
    egui::Window::new("menu")
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 16.0])
        .frame(
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(0x1f, 0x22, 0x29, 245))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(egui::Margin::same(16)),
        )
        .show(&ctx, |ui| {
            ui.set_width(360.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&name).size(18.0).strong().color(Color32::WHITE));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{mins} min")).color(DIM));
                });
            });
            egui::Grid::new("live").num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                let stat = |ui: &mut egui::Ui, k: &str, v: String| {
                    ui.label(RichText::new(k).color(DIM).small());
                    ui.label(RichText::new(v).monospace().color(Color32::WHITE));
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
            ui.separator();
            ui.label("Bitrate");
            let r = ui.add(egui::Slider::new(&mut app.cfg.settings.bitrate_mbps, 5..=150).suffix(" Mbit/s"));
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                app.actions.push(Action::SetBitrate(app.cfg.settings.bitrate_mbps * 1000));
                app.actions.push(Action::SaveConfig);
            }
            if ui.checkbox(&mut app.cfg.settings.swap_ctrl_cmd, "Ctrl works as Cmd").changed() {
                app.actions.push(Action::SaveConfig);
            }
            if ui.checkbox(&mut app.cfg.settings.iso_swap, "Swap < > and the key under Esc").changed() {
                app.actions.push(Action::SaveConfig);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add(primary("Back to Mac")).clicked() {
                    app.actions.push(Action::CloseMenu);
                }
                if ui.button("Fullscreen").clicked() {
                    app.actions.push(Action::ToggleFullscreen);
                }
                if ui.button(RichText::new("Disconnect").color(BAD)).clicked() {
                    app.actions.push(Action::Disconnect);
                }
            });
            ui.label(RichText::new("Esc or Ctrl + Alt + Shift + M returns to the Mac.").color(DIM).small());
        });
    let _ = Instant::now();
}
