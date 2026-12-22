//! Modal dialogs (confirm, rename), the "Save session" popover and the settings window.

use super::theme::*;
use super::App;
use crate::model::DspState;
use crate::settings::{self, Settings};
use egui::{Align2, Color32, CornerRadius, Key, Pos2, Rect, Sense, Stroke, Vec2};

/// What a confirm dialog does when OK is pressed.
#[derive(Clone, Debug)]
pub enum Action {
    StorePreset(u8, String),
    SaveSession(String),
    DeleteSession(String),
    DeleteLibrary(crate::library::Kind, String),
}

#[derive(Clone)]
pub struct Confirm {
    pub title: String,
    pub text: String,
    pub ok: String,
    pub danger: bool,
    pub action: Action,
    /// false in the frame it opens: the Enter or click that opened it must not also answer it
    pub shown: bool,
}

/// Settings window state while it is open.
pub struct SettingsUi {
    pub buf: Settings,
    /// the saved token when `buf` last took it over
    pub seen_token: String,
    pub dev_id: u8,
    pub firewall: Option<bool>,
    /// (true = adding, false = removing the rule, result)
    pub fw_rx: Option<std::sync::mpsc::Receiver<(bool, Result<bool, String>)>>,
    pub check_rx: Option<std::sync::mpsc::Receiver<Option<bool>>>,
    pub lan_ip: Option<String>,
}

/// Dim the window and block clicks behind a dialog. Returns true when the backdrop was clicked.
fn backdrop(ctx: &egui::Context, id: &str) -> bool {
    let screen = ctx.screen_rect();
    let r = egui::Area::new(egui::Id::new(("backdrop", id)))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(120));
            resp.clicked()
        });
    r.inner
}

/// A centred dialog card above the backdrop.
fn dialog<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new(("dialog", id)))
        .order(egui::Order::Tooltip)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(Pos2::new(screen.center().x, screen.center().y - 40.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(BG2)
                .stroke(Stroke::new(1.0_f32, LINE2))
                .corner_radius(CornerRadius::same(12))
                .shadow(egui::epaint::Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(160) })
                .inner_margin(20.0)
                .show(ui, |ui| {
                    ui.set_width(width - 40.0);
                    add(ui)
                })
                .inner
        })
        .inner
}

fn dialog_buttons(ui: &mut egui::Ui, ok: &str, danger: bool) -> (bool, bool) {
    let mut res = (false, false);
    ui.add_space(14.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let b = egui::Button::new(egui::RichText::new(ok).font(semibold(12.5)).color(Color32::from_rgb(0x0e, 0x10, 0x13)))
            .fill(if danger { WARN } else { ACCENT })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(92.0, 30.0));
        if ui.add(b).on_hover_text("Enter").clicked() {
            res.0 = true;
        }
        let c = egui::Button::new(egui::RichText::new("Cancel").size(12.5))
            .fill(BG3)
            .stroke(Stroke::new(1.0_f32, LINE2))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(80.0, 30.0));
        if ui.add(c).on_hover_text("Esc").clicked() {
            res.1 = true;
        }
        ui.label(egui::RichText::new("Enter = OK · Esc = cancel").color(TEXT4).size(11.0));
    });
    res
}

impl App {
    /// A modal dialog is open (keyboard shortcuts and pop-ups wait).
    pub fn modal_open(&self) -> bool {
        self.confirm.is_some() || self.rename.is_some() || self.settings_ui.is_some() || self.parts.is_some()
    }

    pub fn ask(&mut self, title: impl Into<String>, text: impl Into<String>, ok: impl Into<String>, danger: bool, action: Action) {
        self.confirm = Some(Confirm { title: title.into(), text: text.into(), ok: ok.into(), danger, action, shown: false });
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context, s: &mut DspState) {
        if let Some(c) = self.confirm.clone() {
            let outside = backdrop(ctx, "confirm");
            let (ok, cancel) = dialog(ctx, "confirm", 420.0, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::hover());
                    let col = if c.danger { WARN } else { ACCENT };
                    ui.painter().circle(r.center(), 10.0, col.gamma_multiply(0.18), Stroke::new(1.2_f32, col));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, if c.danger { "!" } else { "?" }, semibold(13.0), col);
                    ui.label(egui::RichText::new(&c.title).font(semibold(16.0)).color(TEXT));
                });
                ui.add_space(8.0);
                ui.label(egui::RichText::new(&c.text).color(TEXT2).size(13.0));
                dialog_buttons(ui, &c.ok, c.danger)
            });
            let (enter, esc) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if !c.shown {
                if let Some(x) = self.confirm.as_mut() {
                    x.shown = true;
                }
                ctx.request_repaint();
            } else if ok || enter {
                self.confirm = None;
                self.run_action(c.action);
            } else if cancel || esc || outside {
                self.confirm = None;
            }
        }

        if let Some((ch, mut name, fresh)) = self.rename.clone() {
            let outside = backdrop(ctx, "rename");
            let len = if ch < 4 { crate::model::INPUT_NAME_LEN } else { crate::model::OUTPUT_NAME_LEN };
            let (ok, cancel) = dialog(ctx, "rename", 380.0, |ui| {
                ui.label(egui::RichText::new(format!("Rename {}", crate::links::label(ch))).font(semibold(16.0)));
                ui.add_space(8.0);
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY).char_limit(len).font(semibold(14.0)).hint_text(format!("up to {len} characters")));
                if fresh {
                    r.request_focus();
                }
                ui.label(egui::RichText::new("Kept in the unit and in presets. Linked channels keep their own names.").color(TEXT3).size(11.5));
                dialog_buttons(ui, "Rename", false)
            });
            let (enter, esc) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if ok || enter {
                self.rename = None;
                self.touch(format!("rename{ch}"));
                if ch < 4 {
                    s.inputs[ch].name = name;
                } else {
                    s.outputs[ch - 4].name = name;
                }
            } else if cancel || esc || outside {
                self.rename = None;
            } else {
                self.rename = Some((ch, name, false));
            }
        }

        if let Some((name, mut pick)) = self.parts.clone() {
            let outside = backdrop(ctx, "parts");
            let (ok, cancel) = dialog(ctx, "parts", 420.0, |ui| {
                ui.label(egui::RichText::new(format!("Load parts of “{name}”")).font(semibold(16.0)));
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Only the ticked sections are taken from the session, for every channel. Everything else stays as it is now.").color(TEXT3).size(11.5));
                ui.add_space(8.0);
                egui::Grid::new("partsgrid").num_columns(3).spacing([18.0, 6.0]).show(ui, |ui| {
                    for (i, (_, label)) in crate::library::PARTS.iter().enumerate() {
                        ui.checkbox(&mut pick[i], *label);
                        if i % 3 == 2 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(4.0);
                dialog_buttons(ui, "Load", false)
            });
            let esc = ctx.input(|i| i.key_pressed(Key::Escape));
            if ok {
                let chosen: Vec<String> = crate::library::PARTS.iter().zip(pick.iter()).filter(|(_, on)| **on).map(|(p, _)| p.0.to_string()).collect();
                if chosen.is_empty() {
                    self.toast("Tick at least one part");
                    self.parts = Some((name, pick));
                } else {
                    self.parts = None;
                    self.history.undo.push(s.clone());
                    self.history.break_group();
                    match self.engine.load_snapshot_parts(&name, &chosen) {
                        Ok(k) => self.toast_ok(format!("Loaded {} from “{name}” ({k} values sent) — undo with Ctrl+Z", chosen.join(", "))),
                        Err(e) => self.toast(e),
                    }
                }
            } else if cancel || esc || outside {
                self.parts = None;
            } else {
                self.parts = Some((name, pick));
            }
        }

        self.settings_window(ctx);
    }

    fn run_action(&mut self, a: Action) {
        match a {
            Action::StorePreset(slot, name) => self.do_store_preset(slot, &name),
            Action::SaveSession(name) => match self.engine.save_snapshot(&name) {
                Ok(_) => self.toast_ok(format!("Session “{name}” saved — settings and measurements")),
                Err(e) => self.toast(e),
            },
            Action::DeleteSession(name) => match self.engine.delete_snapshot(&name) {
                Ok(()) => self.toast(format!("Deleted “{name}”")),
                Err(e) => self.toast(e),
            },
            Action::DeleteLibrary(kind, name) => match crate::library::delete(&self.engine.data_dir, kind, &name) {
                Ok(()) => {
                    self.toast(format!("Deleted “{name}” from the library"));
                    self.reload_library();
                }
                Err(e) => self.toast(e),
            },
        }
    }

    pub(super) fn do_store_preset(&mut self, slot: u8, name: &str) {
        match self.engine.store_preset(slot, name) {
            Ok(()) => {
                let n = self.engine.shared.lock().unwrap().preset_names.get(slot as usize).cloned().unwrap_or_default();
                self.toast_ok(format!("Saved to preset {:02} “{n}”", slot + 1));
                self.popup = None;
            }
            Err(e) => self.toast(e),
        }
    }

    /// Ask before overwriting a used slot; save straight away into an empty one.
    pub(super) fn request_store_preset(&mut self, slot: usize, name: &str) {
        if !self.engine.link.is_online() {
            self.toast("Connect to the unit to save presets");
            return;
        }
        let existing = self.engine.shared.lock().unwrap().preset_names.get(slot).cloned().unwrap_or_default();
        if existing.is_empty() {
            self.do_store_preset(slot as u8, name);
        } else {
            let new = if name.trim().is_empty() { format!("Preset {}", slot + 1) } else { name.trim().to_string() };
            self.ask(
                format!("Overwrite preset {:02}?", slot + 1),
                format!("Slot {:02} holds “{existing}”. It will be replaced by the current settings as “{new}”.", slot + 1),
                "Overwrite",
                true,
                Action::StorePreset(slot as u8, name.to_string()),
            );
        }
    }

    pub(super) fn request_save_session(&mut self, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.toast("Give the session a name");
            return;
        }
        if self.engine.snapshot_exists(&name) {
            self.ask("Overwrite session?", format!("A session called “{name}” exists on this computer. Replace it?"), "Overwrite", true, Action::SaveSession(name));
        } else {
            self.run_action(Action::SaveSession(name));
        }
    }

    // ------------------------------------------------------------ save-session popover

    pub(super) fn session_popover(&mut self, ui: &mut egui::Ui, s: &DspState) {
        caption(ui, "Save session on this computer");
        ui.label(egui::RichText::new("Everything: all settings of the 8 channels, the REW measurements on the EQ graphs and the calibration choices. Presets in the unit hold only the settings.").color(TEXT3).size(11.5));
        ui.add_space(4.0);
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.snap_name).desired_width(ui.available_width() - 74.0).hint_text("Session name"));
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            if flat_button(ui, "Save", true).clicked() {
                go = true;
            }
        });
        if go {
            let n = self.snap_name.clone();
            self.request_save_session(&n);
        }
        let n_meas = self.engine.rew.all_curves().iter().filter(|c| c.is_some()).count();
        ui.label(egui::RichText::new(format!("Includes {n_meas} measurement{} from REW.", if n_meas == 1 { "" } else { "s" })).color(TEXT4).size(11.0));
        ui.add_space(8.0);
        hairline(ui);
        ui.add_space(6.0);
        caption(ui, "Saved sessions — click to load");
        let list = self.engine.list_sessions();
        if list.is_empty() {
            ui.label(egui::RichText::new("None yet").color(TEXT4).size(11.5));
        }
        let mut load = None;
        let mut del = None;
        let mut parts = None;
        egui::ScrollArea::vertical().id_salt("sessions").max_height(280.0).show(ui, |ui| {
            for (n, t, m) in list {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
                let p = ui.painter();
                if resp.hovered() {
                    p.rect_filled(r, CornerRadius::same(5), BG3);
                }
                p.text(Pos2::new(r.left() + 10.0, r.top() + 11.0), Align2::LEFT_CENTER, &n, regular(12.5), TEXT);
                let meta = format!("{}{}", fmt_time(t), if m > 0 { format!("  ·  {m} measurement{}", if m == 1 { "" } else { "s" }) } else { String::new() });
                p.text(Pos2::new(r.left() + 10.0, r.top() + 25.0), Align2::LEFT_CENTER, meta, regular(10.5), TEXT4);
                let xr = Rect::from_center_size(Pos2::new(r.right() - 16.0, r.center().y), Vec2::splat(20.0));
                let xresp = ui.interact(xr, ui.id().with(("del", &n)), Sense::click());
                let pr = Rect::from_min_max(Pos2::new(r.right() - 110.0, r.top() + 6.0), Pos2::new(r.right() - 66.0, r.bottom() - 6.0));
                let presp = ui.interact(pr, ui.id().with(("parts", &n)), Sense::click());
                if resp.hovered() || xresp.hovered() || presp.hovered() {
                    let c = if xresp.hovered() { DANGER } else { TEXT3 };
                    p.line_segment([xr.center() + Vec2::new(-4.0, -4.0), xr.center() + Vec2::new(4.0, 4.0)], Stroke::new(1.4_f32, c));
                    p.line_segment([xr.center() + Vec2::new(4.0, -4.0), xr.center() + Vec2::new(-4.0, 4.0)], Stroke::new(1.4_f32, c));
                    p.text(Pos2::new(r.right() - 34.0, r.center().y), Align2::RIGHT_CENTER, "load", regular(11.0), ACCENT);
                    if presp.hovered() {
                        p.rect_filled(pr, CornerRadius::same(4), BG4);
                    }
                    p.text(pr.center(), Align2::CENTER_CENTER, "parts…", regular(11.0), if presp.hovered() { TEXT } else { TEXT2 });
                }
                if xresp.on_hover_text("Delete").clicked() {
                    del = Some(n.clone());
                } else if presp.on_hover_text("Load only some sections (e.g. only the delays, or EQ + crossover) and keep the rest").clicked() {
                    parts = Some(n.clone());
                } else if resp.clicked() {
                    load = Some(n.clone());
                }
            }
        });
        if let Some(n) = load {
            self.history.undo.push(s.clone());
            self.history.break_group();
            match self.engine.load_snapshot(&n) {
                Ok(k) => self.toast_ok(format!("Loaded “{n}” ({k} values sent) — undo with Ctrl+Z")),
                Err(e) => self.toast(e),
            }
            self.snap_name = n;
        }
        if let Some(n) = parts {
            self.parts = Some((n, [false; crate::library::PARTS.len()]));
        }
        if let Some(n) = del {
            self.ask("Delete session?", format!("“{n}” will be removed from this computer. This cannot be undone."), "Delete", true, Action::DeleteSession(n));
        }
    }

    // ------------------------------------------------------------ settings window

    pub fn open_settings(&mut self) {
        let buf = self.engine.settings();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(settings::firewall_rule_exists());
        });
        self.settings_ui = Some(SettingsUi { seen_token: buf.token.clone(), buf, dev_id: self.engine.link.device_id(), firewall: None, fw_rx: None, check_rx: Some(rx), lan_ip: settings::local_ip() });
        self.popup = None;
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.settings_ui.take() else { return };
        if let Some(rx) = &st.check_rx {
            if let Ok(v) = rx.try_recv() {
                st.firewall = v;
                st.check_rx = None;
            }
        }
        if let Some(rx) = &st.fw_rx {
            if let Ok(r) = rx.try_recv() {
                st.fw_rx = None;
                match r {
                    (true, Ok(true)) => {
                        st.firewall = Some(true);
                        self.toast_ok("Windows firewall now lets openTracksDSP through on private networks");
                    }
                    (true, Ok(false)) => self.toast("The firewall rule was not added"),
                    (false, Ok(true)) => {
                        st.firewall = Some(false);
                        self.toast_ok("Firewall rule removed — other devices are blocked again");
                    }
                    (false, Ok(false)) => self.toast("The firewall rule is still there"),
                    (_, Err(e)) => self.toast(e),
                }
            }
        }
        let outside = backdrop(ctx, "settings");
        let cur = self.engine.settings();
        let mut close = false;
        let mut apply = false;
        dialog(ctx, "settings", 560.0, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Settings").font(semibold(18.0)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(egui::RichText::new("×").size(18.0)).frame(false)).on_hover_text("Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(10.0);
            egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() - 220.0).show(ui, |ui| {
                // ---- web & API
                caption(ui, "Web interface & API");
                field_row(ui, "Port", |ui| {
                    ui.add_sized([110.0, 26.0], dv(&mut st.buf.port).range(1024..=65535).speed(1.0));
                    ui.label(egui::RichText::new("1024 – 65535").color(TEXT4).size(11.0));
                });
                field_row(ui, "Access", |ui| {
                    if let Some(i) = segmented(ui, &["This computer", "Whole network"], st.buf.network as usize, 260.0, 26.0) {
                        st.buf.network = i == 1;
                    }
                });
                field_row(ui, "Token", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut st.buf.token).desired_width(200.0).hint_text("none — anyone may connect"));
                });
                if st.buf.network && st.buf.token.trim().is_empty() {
                    ui.label(egui::RichText::new("Tip: with network access, set a token so only people who know it can change the unit.").color(WARN).size(11.5));
                } else if !st.buf.token.trim().is_empty() {
                    ui.label(egui::RichText::new("The page asks for the token once, or open the address below that carries it.").color(TEXT4).size(11.0));
                }
                field_row(ui, "HTTPS", |ui| {
                    if let Some(i) = segmented(ui, &["Off", "On"], st.buf.tls as usize, 140.0, 26.0) {
                        st.buf.tls = i == 1;
                    }
                    ui.label(egui::RichText::new("encrypted, self-signed certificate").color(TEXT4).size(11.0));
                });
                if st.buf.tls {
                    ui.label(
                        egui::RichText::new("Browsers warn about a self-signed certificate the first time: choose “Advanced → continue”. MCP clients must then use https:// too.")
                            .color(TEXT4)
                            .size(11.0),
                    );
                }
                ui.add_space(4.0);
                let addr_now = self.web.clone().unwrap_or_default();
                let port_now = if addr_now.is_empty() { st.buf.port.to_string() } else { addr_now.rsplit(':').next().unwrap_or("").to_string() };
                let sch = if self.web.is_some() { crate::web::scheme() } else if st.buf.tls { "https" } else { "http" };
                // the address carries the saved token, so it can be opened (or sent to a phone) as it is
                let tq = cur.token().map(|t| format!("?token={}", url_encode(&t))).unwrap_or_default();
                let local = format!("{sch}://127.0.0.1:{port_now}/{tq}");
                address_line(ui, "This computer", &local);
                if addr_now.starts_with("0.0.0.0") {
                    match &st.lan_ip {
                        Some(ip) => address_line(ui, "Other devices", &format!("{sch}://{ip}:{port_now}/{tq}")),
                        None => {
                            ui.label(egui::RichText::new("No network address found (not connected to a network?)").color(TEXT3).size(11.5));
                        }
                    }
                } else if self.web.is_some() {
                    ui.label(egui::RichText::new("Only this computer can connect. Choose “Whole network” and Apply to use it from a phone or tablet.").color(TEXT3).size(11.5));
                } else {
                    ui.label(egui::RichText::new("The web server is not running.").color(WARN).size(11.5));
                }

                ui.add_space(10.0);
                hairline(ui);
                ui.add_space(8.0);
                caption(ui, "Windows firewall");
                #[cfg(windows)]
                {
                    let (txt, col) = match st.firewall {
                        Some(true) => ("openTracksDSP is allowed through the firewall on private networks.", OK),
                        Some(false) => ("Not allowed yet: other devices may be blocked by the firewall.", WARN),
                        None => ("Checking…", TEXT3),
                    };
                    ui.label(egui::RichText::new(txt).color(col).size(12.0));
                    ui.horizontal(|ui| {
                        let busy = st.fw_rx.is_some();
                        let mut run: Option<bool> = None;
                        if busy {
                            flat_button(ui, "Waiting for Windows…", false);
                        } else if st.firewall == Some(true) {
                            if flat_button(ui, "Remove firewall rule…", false)
                                .on_hover_text("Opens Windows' administrator prompt and deletes the rule again, so other devices are blocked.")
                                .clicked()
                            {
                                run = Some(false);
                            }
                        } else if flat_button(ui, "Allow through firewall…", st.firewall == Some(false))
                            .on_hover_text("Opens Windows' administrator prompt and adds an inbound rule for this program (private and domain networks).")
                            .clicked()
                        {
                            run = Some(true);
                        }
                        if let Some(add) = run {
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let r = if add { settings::firewall_allow() } else { settings::firewall_remove() };
                                let _ = tx.send((add, r));
                            });
                            st.fw_rx = Some(rx);
                        }
                    });
                    ui.label(egui::RichText::new("If your network is set to “Public” in Windows, switch it to “Private” or the rule does not apply.").color(TEXT4).size(11.0));
                }
                #[cfg(not(windows))]
                {
                    ui.label(egui::RichText::new("Open the port above in your system's firewall to reach the page from other devices.").color(TEXT3).size(11.5));
                }

                ui.add_space(10.0);
                hairline(ui);
                ui.add_space(8.0);
                caption(ui, "Unit");
                field_row(ui, "Device ID", |ui| {
                    ui.add_sized([110.0, 26.0], dv(&mut st.dev_id).range(1..=250).speed(0.2));
                    ui.label(egui::RichText::new("1 unless the unit was set otherwise").color(TEXT4).size(11.0));
                });
                field_row(ui, "Meters", |ui| {
                    if let Some(i) = segmented(ui, &["Off", "On"], st.buf.meters as usize, 140.0, 26.0) {
                        st.buf.meters = i == 1;
                    }
                    ui.label(egui::RichText::new("ask the unit for levels").color(TEXT4).size(11.0));
                });

                ui.add_space(10.0);
                hairline(ui);
                ui.add_space(8.0);
                caption(ui, "REW (Room EQ Wizard)");
                field_row(ui, "API address", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut st.buf.rew).desired_width(200.0).hint_text(self.engine.rew.addr()));
                });

                ui.add_space(10.0);
                hairline(ui);
                ui.add_space(8.0);
                caption(ui, "Data folder");
                ui.horizontal(|ui| {
                    let d = self.engine.data_dir.display().to_string();
                    ui.label(egui::RichText::new(&d).font(mono(11.5)).color(TEXT2));
                    if flat_button(ui, "Open", false).clicked() {
                        #[cfg(windows)]
                        let _ = std::process::Command::new("explorer").arg(&d).spawn();
                        #[cfg(not(windows))]
                        let _ = std::process::Command::new("xdg-open").arg(&d).spawn();
                    }
                });
                ui.label(egui::RichText::new("Sessions, the last state, measurements and these settings are kept here.").color(TEXT4).size(11.0));
            });
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // changed on the web page while this window is open: show it, do not undo it
                if cur.token != st.seen_token {
                    st.buf.token = cur.token.clone();
                    st.seen_token = cur.token.clone();
                }
                let dirty = st.buf != cur || st.dev_id != self.engine.link.device_id();
                let b = egui::Button::new(egui::RichText::new("Apply").font(semibold(12.5)).color(Color32::from_rgb(0x0e, 0x10, 0x13)))
                    .fill(if dirty { ACCENT } else { BG4 })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(92.0, 30.0));
                if ui.add_enabled(dirty, b).clicked() {
                    apply = true;
                }
                if flat_button(ui, "Close", false).clicked() {
                    close = true;
                }
            });
        });
        if apply {
            let web_changed = st.buf.port != cur.port || st.buf.network != cur.network || st.buf.token != cur.token || st.buf.tls != cur.tls;
            if st.dev_id != self.engine.link.device_id() {
                self.engine.link.reconfigure(self.engine.link.config(), st.dev_id);
            }
            match self.engine.set_settings(st.buf.clone()) {
                Ok(()) => {
                    if web_changed && self.web.is_some() {
                        let dir = self.engine.data_dir.clone();
                        match crate::web::WebConfig::from_settings(&st.buf, &dir, st.buf.bind(), st.buf.token()).and_then(|c| crate::web::restart(self.engine.clone(), c)) {
                            Ok(a) => {
                                self.engine.log(format!("web interface now on {}://{a}/", crate::web::scheme()));
                                self.web = Some(a);
                                self.toast_ok("Settings saved — web server restarted");
                            }
                            Err(e) => {
                                // the new address does not work (port taken?): go back to the old one
                                let back = crate::web::WebConfig::from_settings(&cur, &dir, cur.bind(), cur.token()).and_then(|c| crate::web::restart(self.engine.clone(), c));
                                let _ = self.engine.set_settings(cur.clone());
                                st.buf = cur.clone();
                                self.web = back.ok();
                                self.toast(format!("{e} — kept the previous web settings"));
                            }
                        }
                    } else {
                        self.toast_ok("Settings saved");
                    }
                }
                Err(e) => self.toast(e),
            }
        }
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if !(close || esc || outside) {
            self.settings_ui = Some(st);
        }
    }
}

fn address_line(ui: &mut egui::Ui, label: &str, url: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(100.0, 22.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, regular(12.0), TEXT3);
        ui.label(egui::RichText::new(url).font(mono(12.5)).color(ACCENT));
        if ui.add(egui::Button::new(egui::RichText::new("Copy").size(11.0)).fill(BG3).stroke(Stroke::new(1.0_f32, LINE2))).clicked() {
            ui.ctx().copy_text(url.to_string());
        }
    });
}

/// "19 Dec 2026, 14:05" in local-ish time (UTC; enough to tell sessions apart).
pub fn fmt_time(unix: u64) -> String {
    if unix == 0 {
        return String::new();
    }
    let days = (unix / 86400) as i64;
    let secs = unix % 86400;
    // civil from days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize];
    format!("{d} {mon} {y}, {:02}:{:02} UTC", secs / 3600, (secs % 3600) / 60)
}

/// Percent-encoding for a query value (the token in an address).
pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}
