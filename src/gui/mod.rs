//! Desktop interface (egui). Layout and interaction rules: DESIGN.md.
//! Every edit is made on a copy of the state and handed to `Engine::update`, which sends only
//! what changed — device communication is the same for every front end.

mod calibrate;
mod channel;
mod console;
mod delay;
mod dialogs;
mod dynamics;
mod eq;
mod library;
mod live;
mod meters;
mod rew;
mod theme;

use crate::engine::Engine;
use crate::link::{LinkConfig, LinkState, LinkStatus};
use crate::model::{DspState, Output, INPUTS, OUTPUTS, PRESETS};
use crate::response;
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use meters::Meters;
use std::path::PathBuf;
use std::sync::Arc;
use theme::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sel {
    In(usize),
    Out(usize),
    System,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Freq,
    Dyn,
    Delay,
    Channel,
}

/// What the frequency editor is focused on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Focus {
    Band(usize),
    HighPass,
    LowPass,
    Level,
}

#[derive(Clone, Copy, PartialEq)]
enum Popup {
    Link,
    Presets,
    Session,
    Warnings,
    Web,
    Library,
}

#[derive(Clone)]
pub struct Warn {
    /// 2 danger, 1 warning, 0 note
    pub level: u8,
    /// 0..3 inputs, 4..7 outputs
    pub ch: Option<usize>,
    pub text: String,
}

#[derive(Default)]
struct History {
    undo: Vec<DspState>,
    redo: Vec<DspState>,
    last_key: String,
    last_t: f64,
}

impl History {
    fn record(&mut self, before: &DspState, key: &str, now: f64) {
        if key != self.last_key || now - self.last_t > 0.9 {
            self.undo.push(before.clone());
            if self.undo.len() > 300 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.last_key = key.to_string();
        self.last_t = now;
    }
    fn break_group(&mut self) {
        self.last_key.clear();
    }
}

pub struct App {
    engine: Arc<Engine>,
    web: Option<String>,
    shot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,

    pub sel: Sel,
    pub page: Page,
    pub focus: Focus,
    /// key of the control being edited this frame (groups undo steps)
    pub edit_key: String,
    history: History,
    ab_active: usize,
    ab_slots: [Option<DspState>; 2],
    pub solo: Option<(usize, [bool; OUTPUTS])>,
    pub meters: Meters,
    popup: Option<(Popup, Rect)>,
    /// text, time, success
    toasts: Vec<(String, f64, bool)>,
    confirm: Option<dialogs::Confirm>,
    /// channel being renamed, its new name, focus the field
    pub rename: Option<(usize, String, bool)>,
    settings_ui: Option<dialogs::SettingsUi>,
    /// delay page: output being dragged and the time range frozen while dragging
    pub delay_drag: Option<(usize, f32)>,
    pub delay_zoom: usize,
    /// delay page: distance of each speaker to the listening place (m), for "align from distances"
    pub spk_dist: [f32; 4],
    pub warnings: Vec<Warn>,
    warn_for: Option<DspState>,
    curve_cache: Vec<Option<(Output, Vec<(f64, f64, f64)>)>>,

    // popover inputs
    link_choice: String,
    store_slot: usize,
    store_name: String,
    snap_name: String,
    /// password typed to unlock / to lock the unit
    unlock_pw: String,
    new_pw: String,
    /// time a dangerous button (factory reset, set password) was armed, and which
    armed: Option<(&'static str, f64)>,
    /// answer of an unlock running on its own thread
    unlock_rx: Option<std::sync::mpsc::Receiver<Result<bool, String>>>,

    // editor state
    pub show_others: bool,
    pub show_sum: bool,
    pub drag: Option<eq::DragTarget>,
    pub drag_off: Vec2,
    pub wheel_acc: f32,
    pub fader_acc: Option<(usize, f32)>,
    /// the fader touched last: it takes the arrow keys
    pub key_fader: Option<usize>,
    /// the Live page (big faders) instead of editor + console
    pub live: bool,
    /// Live page: (channel, text) of the level being typed
    pub live_edit: Option<(usize, String)>,
    pub live_edit_new: bool,
    /// console height (the panel can be dragged taller for bigger faders)
    pub console_h: f32,
    /// library popover state
    pub lib: Option<library::LibUi>,
    /// "load parts of a session" dialog: session name and the ticked parts
    pub parts: Option<(String, [bool; crate::library::PARTS.len()])>,
    pub name_buf: Option<(usize, String)>,
    pub ctx_band: usize,
    pub comp_drag: u8,
    pub rew_open: bool,
    rew_text: String,
    pub rew: rew::RewUi,
    pub cal: calibrate::CalUi,
    pub now: f64,
}

/// The window and taskbar icon (assets/icon-256.png, drawn by assets/make_icons.py).
fn app_icon() -> Arc<egui::IconData> {
    let img = image::load_from_memory_with_format(include_bytes!("../../assets/icon-256.png"), image::ImageFormat::Png)
        .map(|i| i.to_rgba8())
        .unwrap_or_else(|_| image::RgbaImage::new(1, 1));
    let (width, height) = img.dimensions();
    Arc::new(egui::IconData { rgba: img.into_raw(), width, height })
}

pub fn run(engine: Arc<Engine>, web: Option<String>, shot: Option<PathBuf>, start_view: Option<String>) {
    let mut vp = egui::ViewportBuilder::default()
        .with_title("openTracksDSP 4x4")
        .with_icon(app_icon())
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([1180.0, 740.0]);
    if shot.is_some() {
        vp = vp.with_active(false);
        #[cfg(windows)]
        {
            vp = vp.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions { viewport: vp, ..Default::default() };
    let link_choice = config_choice(&engine.link.config());
    let mut app = App {
        engine,
        web,
        shot,
        frames: 0,
        shot_requested: false,
        sel: Sel::Out(0),
        page: Page::Freq,
        focus: Focus::Band(5),
        edit_key: String::new(),
        history: History::default(),
        ab_active: 0,
        ab_slots: [None, None],
        solo: None,
        meters: Meters::default(),
        popup: None,
        toasts: Vec::new(),
        confirm: None,
        rename: None,
        settings_ui: None,
        delay_drag: None,
        delay_zoom: 0,
        spk_dist: [0.0; 4],
        warnings: Vec::new(),
        warn_for: None,
        curve_cache: vec![None; OUTPUTS],
        link_choice,
        store_slot: 0,
        store_name: String::new(),
        snap_name: String::new(),
        unlock_pw: String::new(),
        new_pw: String::new(),
        armed: None,
        unlock_rx: None,
        show_others: true,
        show_sum: true,
        drag: None,
        drag_off: Vec2::ZERO,
        wheel_acc: 0.0,
        fader_acc: None,
        key_fader: None,
        live: false,
        live_edit: None,
        live_edit_new: false,
        console_h: console::HEIGHT,
        lib: None,
        parts: None,
        name_buf: None,
        ctx_band: 0,
        comp_drag: 0,
        rew_open: false,
        rew_text: String::new(),
        rew: rew::RewUi::new(),
        cal: calibrate::CalUi::new(),
        now: 0.0,
    };
    if let Some(v) = start_view {
        app.apply_start_view(&v);
    }
    let _ = eframe::run_native(
        "openTracksDSP 4x4",
        options,
        Box::new(|cc| {
            apply_style(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    );
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        self.now = ctx.input(|i| i.time);
        self.handle_screenshot(ctx);

        if let Some(rx) = &self.unlock_rx {
            if let Ok(r) = rx.try_recv() {
                self.unlock_rx = None;
                match r {
                    Ok(true) => {
                        self.unlock_pw.clear();
                        self.toast("Unit unlocked");
                    }
                    Ok(false) => self.toast("Wrong password — the unit stays locked"),
                    Err(e) => self.toast(e),
                }
            }
        }
        let status = self.engine.link.status();
        let levels = self.engine.link.levels();
        self.meters.update(&levels, status.state == LinkState::Online, self.now);

        let before = self.engine.snapshot();
        let mut s = before.clone();
        self.edit_key.clear();
        self.refresh_warnings(&s);
        self.shortcuts(ctx, &s);

        egui::TopBottomPanel::top("top")
            .exact_height(50.0)
            .frame(egui::Frame::new().fill(BG0).inner_margin(egui::Margin::symmetric(14, 0)))
            .show(ctx, |ui| self.top_bar(ui, &status, &s));

        if self.live {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(BG0).inner_margin(egui::Margin { left: 18, right: 18, top: 10, bottom: 14 }))
                .show(ctx, |ui| self.live_page(ui, &mut s));
        } else {
            // the console can be dragged taller (its top edge) for bigger faders; kept in the settings
            let screen_h = ctx.screen_rect().height();
            let saved = self.engine.settings().console_height;
            let max_h = (screen_h - 50.0 - 240.0).max(console::HEIGHT);
            let panel = egui::TopBottomPanel::bottom("console")
                .resizable(true)
                .show_separator_line(false)
                .default_height(if saved > 0.0 { saved.clamp(console::HEIGHT, max_h) } else { console::HEIGHT })
                .height_range(console::HEIGHT..=max_h)
                .frame(egui::Frame::new().fill(BG0).inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 12 }))
                .show(ctx, |ui| self.console(ui, &mut s));
            self.console_h = panel.response.rect.height();
            if (self.console_h - saved.max(console::HEIGHT)).abs() > 2.0 && !ctx.input(|i| i.pointer.any_down()) {
                let mut st = self.engine.settings();
                st.console_height = self.console_h.round();
                let _ = self.engine.set_settings(st);
            }

            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(BG1).inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 12 }))
                .show(ctx, |ui| self.editor(ui, &mut s));
        }

        self.popovers(ctx, &status, &mut s);
        self.rew_window(ctx, &mut s);
        self.calibration_window(ctx, &s);
        self.dialogs(ctx, &mut s);
        self.draw_toasts(ctx);

        if s != before {
            let key = if self.edit_key.is_empty() { "edit".to_string() } else { self.edit_key.clone() };
            self.history.record(&before, &key, self.now);
            // apply only what this frame changed: the unit may have been read meanwhile
            // (after a link, a recall, a reconnect), and those values must not be overwritten
            self.engine.update(move |d| {
                if *d == before {
                    *d = s;
                } else {
                    crate::model::merge_changes(&before, &s, d);
                }
            });
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

impl App {
    fn apply_start_view(&mut self, v: &str) {
        let v = v.to_ascii_lowercase();
        let (ch, page) = v.split_once('/').unwrap_or((v.as_str(), ""));
        if ch == "live" {
            self.live = true;
            return;
        }
        if ch == "calibrate" && page == "xo-sample" {
            // screenshots only: step 3 with made-up measurements of a sub and two mains
            self.open_calibration(2);
            self.cal.xo_res = Some(calibrate::sample_xo());
            self.cal.xo = 90.0;
            return;
        }
        if ch == "calibrate" {
            self.open_calibration(page.parse::<usize>().unwrap_or(1).max(1) - 1);
            return;
        }
        self.sel = match ch {
            "system" => Sel::System,
            c if c.starts_with("in") => Sel::In(c[2..].parse::<usize>().unwrap_or(1).clamp(1, INPUTS) - 1),
            c => Sel::Out(c.trim_start_matches("out").parse::<usize>().unwrap_or(1).clamp(1, OUTPUTS) - 1),
        };
        self.page = match page {
            "dyn" | "gate" | "dynlib" | "gatelib" => Page::Dyn,
            "delay" => Page::Delay,
            "channel" | "ch" => Page::Channel,
            _ => {
                if matches!(self.sel, Sel::In(_)) {
                    Page::Dyn
                } else {
                    Page::Freq
                }
            }
        };
        match page {
            "rew" => self.rew_open = true,
            "links" => self.popup = Some((Popup::Link, Rect::from_min_size(Pos2::new(200.0, 10.0), Vec2::new(180.0, 30.0)))),
            "presets" => self.toggle_popup(Popup::Presets, Rect::from_min_size(Pos2::new(360.0, 10.0), Vec2::new(200.0, 30.0))),
            "session" => self.popup = Some((Popup::Session, Rect::from_min_size(Pos2::new(420.0, 10.0), Vec2::new(80.0, 30.0)))),
            "web" => self.popup = Some((Popup::Web, Rect::from_min_size(Pos2::new(1100.0, 10.0), Vec2::new(100.0, 30.0)))),
            "settings" => self.open_settings(),
            "library" | "dynlib" | "gatelib" => {
                if page == "dynlib" {
                    self.page = Page::Dyn;
                }
                self.open_library(Rect::from_min_size(Pos2::new(1300.0, 62.0), Vec2::new(100.0, 26.0)));
            }
            "overwrite" => self.ask("Overwrite preset 01?", "Slot 01 holds “Demo 2-way”. It will be replaced by the current settings as “Test”.", "Overwrite", false, dialogs::Action::StorePreset(0, "Test".into())),
            "rename" => self.rename = Some((4, "Left".into(), true)),
            _ => {}
        }
    }

    pub fn touch(&mut self, key: impl Into<String>) {
        self.edit_key = key.into();
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push((text.into(), self.now, false));
    }

    /// A toast that confirms something worked (green tick).
    pub fn toast_ok(&mut self, text: impl Into<String>) {
        self.toasts.push((text.into(), self.now, true));
    }

    /// Cached predicted response of an output (with gain).
    pub fn curve(&mut self, o: usize, out: &Output) -> Vec<(f64, f64, f64)> {
        if let Some((k, c)) = &self.curve_cache[o] {
            if k == out {
                return c.clone();
            }
        }
        let c = response::output_response(out, 240, true);
        self.curve_cache[o] = Some((out.clone(), c.clone()));
        c
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        ctx.request_repaint();
        if self.frames >= 120 && !self.shot_requested {
            self.shot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let mut done = false;
        ctx.input(|i| {
            for ev in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    let [w, h] = image.size;
                    let mut buf = Vec::with_capacity(w * h * 4);
                    for p in &image.pixels {
                        buf.extend_from_slice(&p.to_srgba_unmultiplied());
                    }
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    match image::save_buffer(&path, &buf, w as u32, h as u32, image::ColorType::Rgba8) {
                        Ok(()) => eprintln!("screenshot saved to {}", path.display()),
                        Err(e) => eprintln!("screenshot failed: {e}"),
                    }
                    done = true;
                }
            }
        });
        if done || self.frames > 600 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    // ------------------------------------------------------------ undo / A-B / solo

    fn undo(&mut self) {
        if let Some(prev) = self.history.undo.pop() {
            self.history.redo.push(self.engine.snapshot());
            self.history.break_group();
            self.engine.replace(prev);
            self.toast("Undone");
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.history.redo.pop() {
            self.history.undo.push(self.engine.snapshot());
            self.history.break_group();
            self.engine.replace(next);
            self.toast("Redone");
        }
    }

    fn switch_ab(&mut self, to: usize) {
        if to == self.ab_active {
            return;
        }
        let cur = self.engine.snapshot();
        self.ab_slots[self.ab_active] = Some(cur.clone());
        match self.ab_slots[to].clone() {
            Some(other) => {
                self.history.undo.push(cur);
                self.history.break_group();
                let n = self.engine.replace(other);
                self.toast(format!("Now on {} — {n} value(s) changed", ["A", "B"][to]));
            }
            None => {
                self.ab_slots[to] = Some(cur);
                self.toast(format!("{} starts as a copy of {} — edits now go to {}", ["A", "B"][to], ["A", "B"][self.ab_active], ["A", "B"][to]));
            }
        }
        self.ab_active = to;
    }

    fn ab_differences(&self, s: &DspState) -> Option<usize> {
        let other = self.ab_slots[1 - self.ab_active].as_ref()?;
        Some(s.diff_frames(Some(other), 1).len())
    }

    pub fn toggle_solo(&mut self, s: &mut DspState, o: usize) {
        self.touch("solo");
        match self.solo {
            Some((k, saved)) if k == o => {
                for (i, m) in saved.iter().enumerate() {
                    s.outputs[i].mute = *m;
                }
                self.solo = None;
            }
            Some((_, saved)) => {
                let group = crate::links::members(&self.engine.links(), 4 + o);
                for i in 0..OUTPUTS {
                    s.outputs[i].mute = !group.contains(&(4 + i));
                }
                self.solo = Some((o, saved));
            }
            None => {
                let saved = [0, 1, 2, 3].map(|i| s.outputs[i].mute);
                // a linked pair is soloed together
                let group = crate::links::members(&self.engine.links(), 4 + o);
                for i in 0..OUTPUTS {
                    s.outputs[i].mute = !group.contains(&(4 + i));
                }
                self.solo = Some((o, saved));
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, s: &DspState) {
        if ctx.wants_keyboard_input() || self.modal_open() {
            return;
        }
        let (undo, redo, del, esc) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            (
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                cmd && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if esc {
            if self.popup.is_none() {
                self.key_fader = None;
            }
            self.popup = None;
        }
        if del {
            if let (Sel::Out(o), Page::Freq, Focus::Band(b)) = (self.sel, self.page, self.focus) {
                let mut n = s.clone();
                n.outputs[o].peq[b].gain_db = 0.0;
                n.outputs[o].peq[b].bypass = false;
                let before = s.clone();
                self.history.record(&before, "flatten", self.now);
                self.history.break_group();
                self.engine.update(move |d| *d = n);
            }
        }
    }

    // ------------------------------------------------------------ warnings

    fn refresh_warnings(&mut self, s: &DspState) {
        if self.warn_for.as_ref() != Some(s) {
            self.warnings = compute_warnings(s);
            self.warn_for = Some(s.clone());
        }
    }

    /// Static warnings plus clip lights that are on.
    pub fn all_warnings(&self) -> Vec<Warn> {
        let mut v = self.warnings.clone();
        for k in 0..8 {
            if self.meters.ch[k].clip {
                v.insert(0, Warn { level: 2, ch: Some(k), text: format!("{} clipped — lower the level before it (click its clip light to clear)", ch_name(k)) });
            }
        }
        v
    }

    pub fn channel_warning(&self, ch: usize) -> Option<u8> {
        let a = self.warnings.iter().filter(|w| w.ch == Some(ch) && w.level >= 1).map(|w| w.level).max();
        if self.meters.ch[ch].clip {
            Some(2)
        } else {
            a
        }
    }

    // ------------------------------------------------------------ top bar

    fn top_bar(&mut self, ui: &mut egui::Ui, st: &LinkStatus, s: &DspState) {
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.hline(full.x_range(), full.bottom() - 0.5, Stroke::new(1.0_f32, LINE));
        let cy = full.center().y;

        // brand mark: four bars like a meter bridge
        let mut x = full.left();
        for (i, h) in [10.0, 16.0, 12.0, 18.0].iter().enumerate() {
            let r = Rect::from_min_max(Pos2::new(x + i as f32 * 5.0, cy + 9.0 - h), Pos2::new(x + i as f32 * 5.0 + 3.0, cy + 9.0));
            p.rect_filled(r, CornerRadius::same(1), if i == 3 { ACCENT } else { TEXT3 });
        }
        x += 28.0;
        let r = p.text(Pos2::new(x, cy), Align2::LEFT_CENTER, "openTracksDSP", semibold(15.0), TEXT);
        let r = p.text(Pos2::new(r.right() + 5.0, cy + 0.5), Align2::LEFT_CENTER, "4×4", regular(14.0), TEXT3);
        x = r.right() + 22.0;

        // Setup | Live
        {
            let rr = Rect::from_min_size(Pos2::new(x, cy - 15.0), Vec2::new(124.0, 30.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rr));
            if let Some(i) = segmented(&mut child, &["Setup", "Live"], self.live as usize, 124.0, 30.0) {
                self.live = i == 1;
                self.live_edit = None;
                self.popup = None;
            }
            ui.interact(rr, ui.id().with("livetip"), Sense::hover())
                .on_hover_text("Setup: every setting with the editor and the console.\nLive: only levels, mute and solo, with big faders.");
            x = rr.right() + 18.0;
        }

        // connection pill
        let (dot, state_text) = match st.state {
            LinkState::Online if st.locked => (WARN, "Locked"),
            LinkState::Online => (OK, "Connected"),
            LinkState::Syncing => (ACCENT, "Reading unit…"),
            LinkState::Searching => (WARN, "Searching…"),
            LinkState::Offline => (TEXT3, "Offline"),
        };
        let detail = if st.state == LinkState::Online || st.state == LinkState::Syncing {
            format!("{}  ·  {}", unit_name(st), st.transport)
        } else {
            st.transport.clone()
        };
        let w1 = text_w(ui, state_text, semibold(12.5)) + text_w(ui, &detail, regular(12.0)) + 44.0;
        let pill = Rect::from_center_size(Pos2::new(x + w1 / 2.0, cy), Vec2::new(w1, 30.0));
        let resp = ui.interact(pill, ui.id().with("linkpill"), Sense::click());
        pill_bg(&p, pill, resp.hovered() || self.popup.map(|x| x.0) == Some(Popup::Link));
        let pulse = if st.state == LinkState::Syncing || st.state == LinkState::Searching { 0.55 + 0.45 * (self.now * 4.0).sin().abs() as f32 } else { 1.0 };
        p.circle_filled(Pos2::new(pill.left() + 14.0, cy), 4.0, dot.gamma_multiply(pulse));
        let t = p.text(Pos2::new(pill.left() + 26.0, cy), Align2::LEFT_CENTER, state_text, semibold(12.5), TEXT);
        p.text(Pos2::new(t.right() + 8.0, cy), Align2::LEFT_CENTER, &detail, regular(12.0), TEXT3);
        if resp.clicked() {
            self.toggle_popup(Popup::Link, pill);
        }
        let resp = resp.on_hover_text("Connection, reading and sending");
        let _ = resp;
        x = pill.right() + 10.0;

        // preset pill
        let g = self.engine.shared.lock().unwrap();
        let cur = g.current_preset;
        drop(g);
        let label = match cur {
            Some(n) => format!("P{:02}", n + 1),
            None => "—".into(),
        };
        let name = if s.preset_name.is_empty() { "Untitled".to_string() } else { s.preset_name.clone() };
        let w2 = text_w(ui, &label, mono(12.0)) + text_w(ui, &name, semibold(12.5)) + 52.0;
        let pill = Rect::from_center_size(Pos2::new(x + w2 / 2.0, cy), Vec2::new(w2, 30.0));
        let resp = ui.interact(pill, ui.id().with("presetpill"), Sense::click());
        pill_bg(&p, pill, resp.hovered() || self.popup.map(|x| x.0) == Some(Popup::Presets));
        let t = p.text(Pos2::new(pill.left() + 12.0, cy), Align2::LEFT_CENTER, &label, mono(12.0), TEXT3);
        p.text(Pos2::new(t.right() + 8.0, cy), Align2::LEFT_CENTER, &name, semibold(12.5), TEXT);
        chevron_down(&p, Pos2::new(pill.right() - 14.0, cy), TEXT3);
        if resp.clicked() {
            self.store_name = s.preset_name.clone();
            self.store_slot = cur.unwrap_or(0) as usize;
            self.toggle_popup(Popup::Presets, pill);
        }
        resp.on_hover_text("Presets in the unit: load, or save the current settings to a slot");
        x = pill.right() + 10.0;

        // save session (settings + measurements on this computer)
        {
            let label = "Save";
            let w3 = text_w(ui, label, semibold(12.5)) + 42.0;
            let pill = Rect::from_center_size(Pos2::new(x + w3 / 2.0, cy), Vec2::new(w3, 30.0));
            let resp = ui.interact(pill, ui.id().with("savepill"), Sense::click());
            pill_bg(&p, pill, resp.hovered() || self.popup.map(|x| x.0) == Some(Popup::Session));
            disk_icon(&p, Pos2::new(pill.left() + 16.0, cy), TEXT2);
            p.text(Pos2::new(pill.left() + 28.0, cy), Align2::LEFT_CENTER, label, semibold(12.5), TEXT);
            if resp.clicked() {
                if self.snap_name.is_empty() {
                    self.snap_name = if s.preset_name.is_empty() { "My setup".into() } else { s.preset_name.clone() };
                }
                self.toggle_popup(Popup::Session, pill);
            }
            resp.on_hover_text("Save or load a session on this computer: every setting plus the REW measurements");
            x = pill.right() + 10.0;
        }

        // calibration wizard
        {
            let label = "Calibrate room";
            let w3 = text_w(ui, label, semibold(12.5)) + 40.0;
            let pill = Rect::from_center_size(Pos2::new(x + w3 / 2.0, cy), Vec2::new(w3, 30.0));
            let resp = ui.interact(pill, ui.id().with("calpill"), Sense::click());
            pill_bg(&p, pill, resp.hovered() || self.cal.open);
            target_icon(&p, Pos2::new(pill.left() + 15.0, cy), ACCENT);
            p.text(Pos2::new(pill.left() + 27.0, cy), Align2::LEFT_CENTER, label, semibold(12.5), TEXT);
            if resp.clicked() {
                if self.cal.open {
                    self.cal.open = false;
                } else {
                    self.open_calibration(0);
                }
            }
            resp.on_hover_text("Guided room calibration with REW: speakers, measuring, EQ, levels, saved as a preset");
            x = pill.right() + 10.0;
        }

        let dirty = self.engine.shared.lock().unwrap().dirty;
        if dirty && st.state == LinkState::Online {
            p.text(Pos2::new(x, cy), Align2::LEFT_CENTER, "sending…", regular(11.5), TEXT3);
        }

        // right side, from the right edge inwards
        let mut rx = full.right();
        {
            let r = Rect::from_min_max(Pos2::new(rx - 30.0, cy - 15.0), Pos2::new(rx, cy + 15.0));
            let resp = ui.interact(r, ui.id().with("gear"), Sense::click());
            if resp.hovered() || self.settings_ui.is_some() {
                p.rect_filled(r, CornerRadius::same(6), BG3);
            }
            gear_icon(&p, r.center(), if resp.hovered() { TEXT } else { TEXT2 });
            if resp.clicked() {
                self.open_settings();
            }
            resp.on_hover_text("Settings: port, network access, firewall, device ID, REW");
            rx = r.left() - 8.0;
        }
        if let Some(w) = self.web.clone() {
            let label = "Web & API";
            let ww = text_w(ui, label, regular(12.0)) + 30.0;
            let r = Rect::from_min_max(Pos2::new(rx - ww, cy - 15.0), Pos2::new(rx, cy + 15.0));
            let resp = ui.interact(r, ui.id().with("webpill"), Sense::click());
            pill_bg(&p, r, resp.hovered());
            p.circle_filled(Pos2::new(r.left() + 12.0, cy), 3.0, ACCENT);
            p.text(Pos2::new(r.left() + 21.0, cy), Align2::LEFT_CENTER, label, regular(12.0), TEXT2);
            if resp.clicked() {
                self.toggle_popup(Popup::Web, r);
            }
            resp.on_hover_text(format!("{}://{}/", crate::web::scheme(), display_addr(&w)));
            rx = r.left() - 10.0;
        }

        let warns = self.all_warnings();
        let worst = warns.iter().map(|w| w.level).max().unwrap_or(0);
        let nwarn = warns.iter().filter(|w| w.level >= 1).count();
        {
            let label = if nwarn == 0 { "All clear".to_string() } else { format!("{nwarn}") };
            let ww = text_w(ui, &label, semibold(12.0)) + 36.0;
            let r = Rect::from_min_max(Pos2::new(rx - ww, cy - 15.0), Pos2::new(rx, cy + 15.0));
            let resp = ui.interact(r, ui.id().with("warnpill"), Sense::click());
            pill_bg(&p, r, resp.hovered() || self.popup.map(|x| x.0) == Some(Popup::Warnings));
            let c = match (nwarn, worst) {
                (0, _) => OK,
                (_, 2) => DANGER,
                _ => WARN,
            };
            if nwarn == 0 {
                check_icon(&p, Pos2::new(r.left() + 15.0, cy), c);
            } else {
                warn_icon(&p, Pos2::new(r.left() + 15.0, cy), c);
            }
            p.text(Pos2::new(r.left() + 26.0, cy), Align2::LEFT_CENTER, &label, semibold(12.0), if nwarn == 0 { TEXT3 } else { c });
            if resp.clicked() {
                self.toggle_popup(Popup::Warnings, r);
            }
            resp.on_hover_text("Settings that could harm speakers or cause clipping");
            rx = r.left() - 18.0;
        }

        // A | B
        {
            let diffs = self.ab_differences(s);
            let r = Rect::from_min_max(Pos2::new(rx - 84.0, cy - 15.0), Pos2::new(rx, cy + 15.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
            if let Some(i) = segmented(&mut child, &["A", "B"], self.ab_active, 84.0, 30.0) {
                self.switch_ab(i);
            }
            let note = match diffs {
                Some(0) => "A = B".to_string(),
                Some(n) => format!("{n} difference{}", if n == 1 { "" } else { "s" }),
                None => "compare".into(),
            };
            let t = p.text(Pos2::new(r.left() - 10.0, cy), Align2::RIGHT_CENTER, note, regular(11.5), TEXT3);
            ui.interact(r.union(t), ui.id().with("abtip"), Sense::hover()).on_hover_text(
                "Two complete settings to compare. Switching sends only the values that differ.\nThe first switch makes the other slot a copy.",
            );
            rx = t.left() - 18.0;
        }

        // undo / redo
        for (i, (redo, tip)) in [(true, "Redo  (Ctrl+Shift+Z)"), (false, "Undo  (Ctrl+Z)")].iter().enumerate() {
            let r = Rect::from_min_max(Pos2::new(rx - 30.0, cy - 15.0), Pos2::new(rx, cy + 15.0));
            let enabled = if *redo { !self.history.redo.is_empty() } else { !self.history.undo.is_empty() };
            let resp = ui.interact(r, ui.id().with(("undo", i)), Sense::click());
            if resp.hovered() && enabled {
                p.rect_filled(r, CornerRadius::same(6), BG3);
            }
            undo_icon(&p, r.center(), if enabled { TEXT2 } else { TEXT4 }, *redo);
            if resp.clicked() && enabled {
                if *redo {
                    self.redo();
                } else {
                    self.undo();
                }
            }
            resp.on_hover_text(*tip);
            rx = r.left() - 2.0;
        }
    }

    fn toggle_popup(&mut self, k: Popup, anchor: Rect) {
        if self.popup.map(|x| x.0) == Some(k) {
            self.popup = None;
        } else {
            if k == Popup::Presets {
                // start on the active preset, so "Save" just updates it
                let g = self.engine.shared.lock().unwrap();
                if let Some(c) = g.current_preset {
                    self.store_slot = c as usize;
                    self.store_name = g.preset_names.get(c as usize).cloned().unwrap_or_default();
                }
            }
            self.popup = Some((k, anchor));
        }
    }

    // ------------------------------------------------------------ popovers

    fn popovers(&mut self, ctx: &egui::Context, st: &LinkStatus, s: &mut DspState) {
        let Some((kind, anchor)) = self.popup else { return };
        let width = match kind {
            Popup::Link => 360.0,
            Popup::Presets => 400.0,
            Popup::Session => 380.0,
            Popup::Warnings => 420.0,
            Popup::Web => 380.0,
            Popup::Library => 420.0,
        };
        let screen = ctx.screen_rect();
        let x = (anchor.left()).min(screen.right() - width - 12.0).max(8.0);
        let pos = Pos2::new(x, anchor.bottom() + 8.0);
        let area = egui::Area::new(egui::Id::new("popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(BG2)
                    .stroke(Stroke::new(1.0_f32, LINE2))
                    .corner_radius(CornerRadius::same(10))
                    .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) })
                    .inner_margin(16.0)
                    .show(ui, |ui| {
                        ui.set_width(width - 32.0);
                        match kind {
                            Popup::Link => self.link_popover(ui, st),
                            Popup::Presets => self.preset_popover(ui, s),
                            Popup::Session => self.session_popover(ui, s),
                            Popup::Warnings => self.warnings_popover(ui),
                            Popup::Web => self.web_popover(ui),
                            Popup::Library => self.library_popover(ui, s),
                        }
                    });
            });
        let rect = area.response.rect;
        let clicked_outside = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !anchor.contains(p))
        });
        if clicked_outside && self.frames > 2 && !self.modal_open() {
            self.popup = None;
        }
    }

    fn link_popover(&mut self, ui: &mut egui::Ui, st: &LinkStatus) {
        let online = st.state == LinkState::Online;
        // ---- the unit
        if online || st.state == LinkState::Syncing {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 20.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, if st.locked { WARN } else { OK });
                ui.label(egui::RichText::new(unit_name(st)).font(semibold(16.0)));
                let fw = st.version.split_whitespace().nth(1).unwrap_or("");
                if !fw.is_empty() {
                    ui.label(egui::RichText::new(format!("firmware {fw}")).color(TEXT3).size(11.5));
                }
            });
            ui.label(egui::RichText::new(format!("Connected over {}  ·  device ID {}", st.transport, st.device_id)).color(TEXT3).size(11.5));
        } else {
            ui.label(egui::RichText::new(match st.state {
                LinkState::Searching => "Looking for the unit…",
                _ => "Not connected",
            }).font(semibold(16.0)));
            if !st.detail.is_empty() {
                ui.label(egui::RichText::new(&st.detail).color(TEXT3).size(11.5));
            }
        }
        ui.add_space(10.0);
        caption(ui, "Connect over");
        ui.add_space(2.0);
        let choices = [("usb", "USB"), ("demo", "Demo"), ("off", "Offline")];
        let cur = choices.iter().position(|c| c.0 == self.link_choice).unwrap_or(3);
        let mut items: Vec<&str> = choices.iter().map(|c| c.1).collect();
        items.push("Serial / IP");
        if let Some(i) = segmented(ui, &items, cur, ui.available_width(), 28.0) {
            self.link_choice = if i < 3 { choices[i].0.into() } else { "tcp:192.168.1.50:5000".into() };
        }
        if cur == 3 || self.link_choice.starts_with("serial:") || self.link_choice.starts_with("tcp:") {
            ui.add_space(4.0);
            field_row(ui, "Address", |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.link_choice).desired_width(200.0).hint_text("serial:COM3 or tcp:host:port"));
            });
        }
        let active = config_choice(&self.engine.link.config());
        let same = active == self.link_choice;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (label, primary, enabled) = if same && online {
                ("Connected", false, false)
            } else if same && self.link_choice == "off" {
                ("Working offline", false, false)
            } else if same {
                ("Try again", true, true)
            } else {
                ("Switch connection", true, true)
            };
            let resp = ui.add_enabled(enabled, egui::Button::new(egui::RichText::new(label).font(semibold(12.5)).color(if primary { Color32::from_rgb(0x0e, 0x10, 0x13) } else { TEXT3 }))
                .fill(if primary { ACCENT } else { BG3 })
                .stroke(Stroke::new(1.0_f32, if primary { ACCENT } else { LINE2 }))
                .corner_radius(CornerRadius::same(5))
                .min_size(Vec2::new(0.0, 26.0)));
            if resp.clicked() {
                self.engine.link.reconfigure(LinkConfig::parse(&self.link_choice), self.engine.link.device_id());
                self.engine.log(format!("connection set to {}", self.link_choice));
            }
            if same && online {
                ui.label(egui::RichText::new("✓").color(OK));
            }
        });

        // ---- keeping this program and the unit in step
        ui.add_space(10.0);
        hairline(ui);
        ui.add_space(8.0);
        caption(ui, "Sync with the unit");
        ui.label(egui::RichText::new("Every change is sent to the unit right away; these are only needed after working offline or when something looks out of step.").color(TEXT3).size(11.5));
        ui.add_space(4.0);
        let dirty = self.engine.shared.lock().unwrap().dirty;
        let sync_row = |ui: &mut egui::Ui, label: &str, primary: bool, tip: &str| -> bool {
            let mut c = false;
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(150.0, 28.0), Sense::hover());
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
                child.add_enabled_ui(online, |ui| c = flat_button(ui, label, primary).clicked());
                ui.add(egui::Label::new(egui::RichText::new(tip).color(TEXT3).size(11.5)).wrap());
            });
            c
        };
        if sync_row(ui, "Unit → here", false, "Replace what is shown here with the unit's current settings.") {
            self.engine.link.resync();
            self.toast("Reading the unit…");
            self.popup = None;
        }
        if sync_row(ui, "Here → unit", dirty, "Send every setting shown here to the unit (after offline editing).") {
            let n = self.engine.push_all();
            self.toast_ok(format!("Sending {n} values to the unit"));
        }
        if dirty && online {
            ui.label(egui::RichText::new("Some changes have not been confirmed by the unit yet.").color(WARN).size(11.5));
        }

        if st.locked {
            ui.add_space(8.0);
            ui.label(egui::RichText::new("The unit is locked with a password.").color(WARN).size(12.0));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.unlock_pw).password(true).char_limit(4).desired_width(90.0).hint_text("Password"));
                let busy = self.unlock_rx.is_some();
                if flat_button(ui, if busy { "Checking…" } else { "Unlock" }, true).clicked() && !busy {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let e = self.engine.clone();
                    let pw = self.unlock_pw.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(e.unlock(&pw));
                    });
                    self.unlock_rx = Some(rx);
                }
            });
        }

        ui.add_space(8.0);
        egui::CollapsingHeader::new(egui::RichText::new("Unit tools and link health").color(TEXT2).size(12.0)).id_salt("unit-adv").show(ui, |ui| {
            let armed = |me: &Self, k: &str| me.armed.is_some_and(|(a, t)| a == k && me.now - t < 5.0);
            ui.horizontal(|ui| {
                let reset_armed = armed(self, "reset");
                let label = if reset_armed { "Click again: delete all 30 presets" } else { "Factory reset…" };
                if flat_button(ui, label, false).on_hover_text("Deletes every preset in the unit and sets all values to factory defaults").clicked() {
                    if reset_armed {
                        self.armed = None;
                        match self.engine.factory_reset() {
                            Ok(()) => self.toast("Factory reset — reading the unit again"),
                            Err(e) => self.toast(e),
                        }
                    } else {
                        self.armed = Some(("reset", self.now));
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_pw).char_limit(4).desired_width(90.0).hint_text("4 characters"));
                let pw_armed = armed(self, "pw");
                let label = if pw_armed { "Click again to lock" } else { "Lock with password" };
                if flat_button(ui, label, false)
                    .on_hover_text("From the next connection on the unit must be unlocked with this password (also in the original editor). Write it down: removing a password is not known yet.")
                    .clicked()
                {
                    if pw_armed {
                        self.armed = None;
                        match self.engine.set_password(&self.new_pw) {
                            Ok(()) => {
                                self.toast("Password set — needed from the next connection on");
                                self.new_pw.clear();
                            }
                            Err(e) => self.toast(e),
                        }
                    } else if let Err(e) = crate::engine::check_password(&self.new_pw) {
                        self.toast(e);
                    } else {
                        self.armed = Some(("pw", self.now));
                    }
                }
            });
            ui.add_space(6.0);
            let line = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(k).color(TEXT3).size(12.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(egui::RichText::new(v).font(mono(12.0)).color(TEXT2)));
                });
            };
            line(ui, "Commands sent", st.sent.to_string());
            line(ui, "Retries / timeouts", format!("{} / {}", st.retries, st.timeouts));
            line(ui, "Meter requests missed", st.meter_misses.to_string());
            line(ui, "Meter rate", format!("every {} ms", st.meter_interval_ms));
            line(ui, "Reconnects", st.reconnects.to_string());
            line(ui, "Last answer", st.last_reply_ms_ago.map(|m| format!("{m} ms ago")).unwrap_or("—".into()));
            ui.add_space(4.0);
            caption(ui, "Recent");
            let g = self.engine.shared.lock().unwrap();
            let lines: Vec<String> = g.log.iter().rev().take(5).map(|l| l.text.clone()).collect();
            drop(g);
            for l in lines {
                ui.label(egui::RichText::new(l).color(TEXT3).size(11.5));
            }
        });
        ui.add_space(4.0);
        if ui.add(egui::Label::new(egui::RichText::new("Device ID, meters and more in Settings →").color(ACCENT).size(11.5)).sense(Sense::click())).clicked() {
            self.open_settings();
        }
    }

    fn preset_popover(&mut self, ui: &mut egui::Ui, s: &DspState) {
        let (names, cur) = {
            let g = self.engine.shared.lock().unwrap();
            (g.preset_names.clone(), g.current_preset)
        };
        let online = self.engine.link.is_online();
        caption(ui, "Presets in the unit");
        ui.label(egui::RichText::new("Click a slot to pick it · Load or double-click to recall").color(TEXT4).size(11.0));
        ui.add_space(4.0);
        let mut recall = None;
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            for (i, n) in names.iter().enumerate().take(PRESETS) {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                let p = ui.painter();
                let is_cur = cur == Some(i as u8);
                let picked = self.store_slot == i;
                if picked {
                    p.rect(r, CornerRadius::same(5), ACCENT.gamma_multiply(0.16), Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.7)), StrokeKind::Inside);
                } else if resp.hovered() {
                    p.rect_filled(r, CornerRadius::same(5), BG3);
                }
                p.text(Pos2::new(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, format!("{:02}", i + 1), mono(11.5), if picked { ACCENT } else { TEXT3 });
                let (t, c) = if n.is_empty() { ("empty", TEXT4) } else { (n.as_str(), if is_cur || picked { TEXT } else { TEXT2 }) };
                let tr = p.text(Pos2::new(r.left() + 40.0, r.center().y), Align2::LEFT_CENTER, t, regular(12.5), c);
                if is_cur {
                    let lr = Rect::from_min_size(Pos2::new(tr.right() + 8.0, r.center().y - 8.0), Vec2::new(44.0, 16.0));
                    p.rect_filled(lr, CornerRadius::same(8), OK.gamma_multiply(0.16));
                    p.text(lr.center(), Align2::CENTER_CENTER, "active", regular(10.5), OK);
                }
                // load button on the right of used slots
                let mut load_clicked = false;
                if !n.is_empty() && (resp.hovered() || picked || ui.rect_contains_pointer(r)) {
                    let br = Rect::from_min_max(Pos2::new(r.right() - 56.0, r.top() + 4.0), Pos2::new(r.right() - 6.0, r.bottom() - 4.0));
                    let bresp = ui.interact(br, ui.id().with(("load", i)), Sense::click());
                    let p = ui.painter();
                    p.rect(br, CornerRadius::same(4), if bresp.hovered() { ACCENT } else { BG4 }, Stroke::NONE, StrokeKind::Inside);
                    p.text(br.center(), Align2::CENTER_CENTER, "Load", semibold(11.0), if bresp.hovered() { Color32::from_rgb(0x0e, 0x10, 0x13) } else { TEXT });
                    load_clicked = bresp.on_hover_text("Recall this preset in the unit").clicked();
                }
                if load_clicked || (resp.double_clicked() && !n.is_empty()) {
                    recall = Some((i, n.clone()));
                } else if resp.clicked() {
                    self.store_slot = i;
                    if !n.is_empty() {
                        self.store_name = n.clone();
                    }
                }
            }
        });
        if let Some((i, n)) = recall {
            if !online {
                self.toast("Connect to the unit to recall presets");
            } else {
                self.history.undo.push(s.clone());
                self.history.break_group();
                match self.engine.recall_preset(i as u8) {
                    Ok(()) => self.toast_ok(format!("Loaded preset {:02} “{n}”", i + 1)),
                    Err(e) => self.toast(e),
                }
                self.popup = None;
            }
        }
        ui.add_space(8.0);
        hairline(ui);
        ui.add_space(8.0);
        let slot = self.store_slot;
        let used = names.get(slot).filter(|n| !n.is_empty()).cloned();
        caption(ui, &format!("Save current settings to slot {:02}", slot + 1));
        ui.add_space(2.0);
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.store_name).desired_width(ui.available_width() - 78.0).char_limit(14).hint_text("Preset name"));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            ui.add_enabled_ui(online, |ui| {
                if flat_button(ui, "Save", true).on_hover_text("Enter").clicked() {
                    go = true;
                }
            });
        });
        match (&used, online) {
            (_, false) => {
                ui.label(egui::RichText::new("Connect to the unit to save presets.").color(TEXT3).size(11.5));
            }
            (Some(n), true) => {
                ui.label(egui::RichText::new(format!("Slot {:02} holds “{n}” — you will be asked before it is replaced.", slot + 1)).color(WARN).size(11.5));
            }
            (None, true) => {
                ui.label(egui::RichText::new(format!("Slot {:02} is empty.", slot + 1)).color(TEXT3).size(11.5));
            }
        }
        if go && online {
            let name = self.store_name.clone();
            self.request_store_preset(slot, &name);
        }
        ui.add_space(6.0);
        if ui.add(egui::Label::new(egui::RichText::new("Sessions with measurements are under Save in the top bar →").color(ACCENT).size(11.5)).sense(Sense::click())).clicked() {
            self.popup = None;
            if self.snap_name.is_empty() {
                self.snap_name = s.preset_name.clone();
            }
        }
    }

    fn warnings_popover(&mut self, ui: &mut egui::Ui) {
        let w = self.all_warnings();
        if w.is_empty() {
            ui.label(egui::RichText::new("Nothing looks risky.").color(TEXT2));
            ui.label(egui::RichText::new("Checks: high-pass on high-frequency ways, EQ boost, gain without limiter, clipping, unrouted outputs.").color(TEXT3).size(11.5));
            return;
        }
        let mut goto = None;
        for wr in &w {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 0.0), Sense::hover());
            let _ = r;
            let _ = resp;
            let c = match wr.level {
                2 => DANGER,
                1 => WARN,
                _ => TEXT3,
            };
            let resp = ui
                .horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, c);
                    ui.add(egui::Label::new(egui::RichText::new(&wr.text).color(if wr.level == 0 { TEXT2 } else { TEXT }).size(12.5)).wrap());
                })
                .response;
            let resp = ui.interact(resp.rect, ui.id().with(&wr.text), Sense::click());
            if resp.hovered() {
                ui.painter().rect_stroke(resp.rect.expand(2.0), CornerRadius::same(4), Stroke::new(1.0_f32, LINE2), StrokeKind::Outside);
            }
            if resp.clicked() {
                goto = wr.ch;
            }
            ui.add_space(4.0);
        }
        if let Some(ch) = goto {
            if ch < 4 {
                self.sel = Sel::In(ch);
                self.page = Page::Channel;
            } else {
                self.sel = Sel::Out(ch - 4);
                self.page = Page::Freq;
            }
            self.popup = None;
        }
    }

    fn web_popover(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.web.clone() else {
            caption(ui, "Web interface & API");
            ui.label(egui::RichText::new("The web server is not running (started with --no-web).").color(TEXT3).size(11.5));
            return;
        };
        let port = w.rsplit(':').next().unwrap_or("").to_string();
        let network = w.starts_with("0.0.0.0");
        caption(ui, "Web interface & API");
        ui.add_space(2.0);
        let line = |ui: &mut egui::Ui, label: &str, url: String| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(96.0, 22.0), Sense::hover());
                ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, regular(12.0), TEXT3);
                ui.label(egui::RichText::new(&url).font(mono(12.5)).color(ACCENT));
                if ui.add(egui::Button::new(egui::RichText::new("Copy").size(11.0)).fill(BG3).stroke(Stroke::new(1.0_f32, LINE2))).clicked() {
                    ui.ctx().copy_text(url.clone());
                }
            });
        };
        let sch = crate::web::scheme();
        let tq = self.engine.settings().token().map(|t| format!("?token={}", dialogs::url_encode(&t))).unwrap_or_default();
        line(ui, "This computer", format!("{sch}://127.0.0.1:{port}/{tq}"));
        if network {
            match crate::settings::local_ip() {
                Some(ip) => line(ui, "Network", format!("{sch}://{ip}:{port}/{tq}")),
                None => {
                    ui.label(egui::RichText::new("No network address found (not connected to a network?)").color(TEXT3).size(11.5));
                }
            }
            #[cfg(windows)]
            ui.label(egui::RichText::new("Other devices blocked? Settings → Windows firewall → Allow.").color(TEXT3).size(11.5));
        } else {
            ui.label(egui::RichText::new("Only this computer can connect now. To open it from a phone or tablet, switch Access to “Whole network” in Settings.").color(TEXT3).size(11.5));
        }
        if !self.engine.settings().token.trim().is_empty() {
            ui.label(egui::RichText::new("A token is required: these addresses carry it, or the page asks for it once.").color(TEXT3).size(11.5));
        }
        ui.add_space(6.0);
        caption(ui, "For AI agents (MCP)");
        ui.label(egui::RichText::new(format!("POST {sch}://{}/mcp", display_addr(&w))).font(mono(12.0)).color(TEXT2));
        ui.label(egui::RichText::new("or run the program with --mcp-stdio.").color(TEXT3).size(11.5));
        ui.add_space(8.0);
        if flat_button(ui, "Settings…", false).clicked() {
            self.open_settings();
        }
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
        let now = self.now;
        self.toasts.retain(|t| now - t.1 < if t.2 { 3.2 } else { 2.8 });
        if self.toasts.is_empty() {
            return;
        }
        let screen = ctx.screen_rect();
        let mut y = screen.bottom() - if self.live { 0.0 } else { self.console_h } - 16.0;
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("toasts")));
        for (t, at, ok) in self.toasts.iter().rev().take(3) {
            let age = (now - at) as f32;
            let life = if *ok { 3.2 } else { 2.8 };
            let a = if age > life - 0.4 { ((life - age) / 0.4).clamp(0.0, 1.0) } else { (age / 0.12).clamp(0.0, 1.0) };
            let galley = p.layout_no_wrap(t.clone(), regular(12.5), TEXT.gamma_multiply(a));
            let icon = if *ok { 22.0 } else { 0.0 };
            let w = galley.size().x + 32.0 + icon;
            let rise = (1.0 - (age / 0.18).clamp(0.0, 1.0)) * 8.0;
            let r = Rect::from_min_size(Pos2::new(screen.center().x - w / 2.0, y - 36.0 + rise), Vec2::new(w, 36.0));
            let edge = if *ok { OK.gamma_multiply(0.55 * a) } else { LINE2.gamma_multiply(a) };
            p.rect(r, CornerRadius::same(9), BG3.gamma_multiply(a), Stroke::new(1.0_f32, edge), StrokeKind::Inside);
            if *ok {
                check_icon(&p, Pos2::new(r.left() + 22.0, r.center().y), OK.gamma_multiply(a));
            }
            p.galley(Pos2::new(r.left() + 16.0 + icon, r.center().y - galley.size().y / 2.0), galley, TEXT);
            y -= 44.0;
        }
    }

    // ------------------------------------------------------------ editor (central area)

    fn editor(&mut self, ui: &mut egui::Ui, s: &mut DspState) {
        // header: channel title + page tabs
        let full = ui.max_rect();
        let head = Rect::from_min_size(full.min, Vec2::new(full.width(), 34.0));
        let p = ui.painter().clone();
        let (title, sub, color) = match self.sel {
            Sel::In(i) => (format!("Input {}", (b'A' + i as u8) as char), s.inputs[i].name.clone(), IN_COLOR),
            Sel::Out(o) => (format!("Output {}", o + 1), s.outputs[o].name.clone(), OUT_COLORS[o]),
            Sel::System => ("System".into(), "all outputs and how they add up".into(), ACCENT),
        };
        p.circle_filled(Pos2::new(head.left() + 5.0, head.center().y), 4.5, color);
        let t = p.text(Pos2::new(head.left() + 18.0, head.center().y), Align2::LEFT_CENTER, &title, semibold(18.0), TEXT);
        let mut x = t.right();
        if !sub.is_empty() {
            x = p.text(Pos2::new(t.right() + 10.0, head.center().y + 1.0), Align2::LEFT_CENTER, &sub, regular(14.0), TEXT3).right();
        }
        let ch = match self.sel {
            Sel::In(i) => Some(i),
            Sel::Out(o) => Some(4 + o),
            Sel::System => None,
        };
        if let Some(ch) = ch {
            let others: Vec<String> = crate::links::members(&self.engine.links(), ch).into_iter().filter(|&c| c != ch).map(crate::links::label).collect();
            if !others.is_empty() {
                channel::link_icon(&p, Pos2::new(x + 20.0, head.center().y + 1.0), color);
                p.text(Pos2::new(x + 32.0, head.center().y + 1.0), Align2::LEFT_CENTER, format!("linked with {}", others.join(", ")), regular(12.5), TEXT2);
            }
        }
        let tabs: &[(&str, Page)] = match self.sel {
            Sel::Out(_) => &[("Frequency", Page::Freq), ("Dynamics", Page::Dyn), ("Delay", Page::Delay), ("Channel", Page::Channel)],
            Sel::In(_) => &[("Gate", Page::Dyn), ("Channel", Page::Channel)],
            Sel::System => &[],
        };
        if !tabs.is_empty() {
            let names: Vec<&str> = tabs.iter().map(|t| t.0).collect();
            let cur = tabs.iter().position(|t| t.1 == self.page).unwrap_or(0);
            let w = 108.0 * tabs.len() as f32;
            let r = Rect::from_center_size(Pos2::new(full.center().x, head.center().y), Vec2::new(w, 30.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
            if let Some(i) = segmented(&mut child, &names, cur, w, 30.0) {
                self.page = tabs[i].1;
            }
            if !tabs.iter().any(|t| t.1 == self.page) {
                self.page = tabs[0].1;
            }
        }
        // page-specific header controls on the right; the library first
        let mut hx = head.right();
        if !self.library_kinds().is_empty() {
            let label = "Library";
            let w = text_w(ui, label, regular(12.0)) + 36.0;
            let r = Rect::from_min_max(Pos2::new(hx - w, head.center().y - 13.0), Pos2::new(hx, head.center().y + 13.0));
            let resp = ui.interact(r, ui.id().with("libbtn"), Sense::click());
            let open = self.popup.map(|x| x.0) == Some(Popup::Library);
            p.rect(r, CornerRadius::same(13), if resp.hovered() || open { BG3 } else { BG2 }, Stroke::new(1.0_f32, LINE2), StrokeKind::Inside);
            book_icon(&p, Pos2::new(r.left() + 14.0, r.center().y), if open { ACCENT } else { TEXT2 });
            p.text(Pos2::new(r.left() + 25.0, r.center().y), Align2::LEFT_CENTER, label, regular(12.0), TEXT2);
            if resp.clicked() {
                if open {
                    self.popup = None;
                } else {
                    self.open_library(r);
                }
            }
            resp.on_hover_text("Part presets for this page: save this section, or apply a saved one (built-in limiters, gates, crossovers, flat EQ …)");
            hx = r.left() - 8.0;
        }
        if let (Sel::Out(_), Page::Freq) = (self.sel, self.page) {
            let mut x = hx;
            for (label, on, tip) in [
                ("Sum", self.show_sum, "Acoustic sum of the ways fed by the same input (with polarity and delay)"),
                ("Other ways", self.show_others, "Show the other outputs fed by the same input"),
            ] {
                let w = text_w(ui, label, regular(12.0)) + 34.0;
                let r = Rect::from_min_max(Pos2::new(x - w, head.center().y - 13.0), Pos2::new(x, head.center().y + 13.0));
                let resp = ui.interact(r, ui.id().with(("hdr", label)), Sense::click());
                p.rect(r, CornerRadius::same(13), if resp.hovered() { BG3 } else { BG2 }, Stroke::new(1.0_f32, LINE2), StrokeKind::Inside);
                let c = Pos2::new(r.left() + 13.0, r.center().y);
                if on {
                    p.circle_filled(c, 4.0, ACCENT);
                } else {
                    p.circle_stroke(c, 4.0, Stroke::new(1.2_f32, TEXT3));
                }
                p.text(Pos2::new(r.left() + 23.0, r.center().y), Align2::LEFT_CENTER, label, regular(12.0), if on { TEXT } else { TEXT3 });
                if resp.clicked() {
                    if label == "Sum" {
                        self.show_sum = !self.show_sum;
                    } else {
                        self.show_others = !self.show_others;
                    }
                }
                resp.on_hover_text(tip);
                x = r.left() - 8.0;
            }
        }

        let body = Rect::from_min_max(Pos2::new(full.left(), head.bottom() + 12.0), full.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        match (self.sel, self.page) {
            (Sel::Out(o), Page::Freq) => self.eq_page(&mut child, s, o),
            (Sel::Out(o), Page::Dyn) => self.comp_page(&mut child, s, o),
            (Sel::In(i), Page::Dyn) => self.gate_page(&mut child, s, i),
            (Sel::In(i), _) => self.input_channel_page(&mut child, s, i),
            (Sel::Out(o), Page::Channel) => self.output_channel_page(&mut child, s, o),
            (Sel::Out(o), Page::Delay) => self.delay_page(&mut child, s, o),
            (Sel::System, _) => self.system_page(&mut child, s),
        }
    }
}

// ------------------------------------------------------------------ warnings

pub fn ch_name(k: usize) -> String {
    if k < 4 {
        format!("In {}", (b'A' + k as u8) as char)
    } else {
        format!("Out {}", k - 3)
    }
}

/// Outputs that share an input with `o` (the other ways of the same speaker).
pub fn group_of(s: &DspState, o: usize) -> Vec<usize> {
    (0..OUTPUTS).filter(|&k| k != o && s.outputs[k].matrix & s.outputs[o].matrix != 0).collect()
}

fn compute_warnings(s: &DspState) -> Vec<Warn> {
    let mut v = Vec::new();
    for (o, out) in s.outputs.iter().enumerate() {
        let ch = Some(4 + o);
        let name = format!("Out {}{}", o + 1, if out.name.is_empty() { String::new() } else { format!(" ({})", out.name) });
        if out.matrix == 0 {
            v.push(Warn { level: 0, ch, text: format!("{name} has no input routed to it.") });
            continue;
        }
        let hp_on = out.lowcut.slope > 0;
        let lp_on = out.highcut.slope > 0;
        let lname = out.name.to_ascii_lowercase();
        let named_high = ["hi", "tw", "top", "hf", "high"].iter().any(|k| lname.contains(k));
        let sibling_low = group_of(s, o).iter().any(|&k| s.outputs[k].highcut.slope > 0 && s.outputs[k].highcut.freq_hz >= 700.0);
        if !lp_on && (!hp_on || out.lowcut.freq_hz < 400.0) && (named_high || sibling_low) && !out.mute {
            v.push(Warn {
                level: 2,
                ch,
                text: format!("{name} looks like a high-frequency way but has no high-pass near the crossover. A tweeter can be damaged by low frequencies."),
            });
        }
        if lp_on && out.highcut.freq_hz < 400.0 && !hp_on {
            v.push(Warn { level: 0, ch, text: format!("{name} is a low way without a low-cut. A 25–35 Hz high-pass protects the woofer from rumble.") });
        }
        // largest boost from EQ (not channel gain)
        let resp = response::output_response(out, 120, false);
        if let Some(&(f, db, _)) = resp.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
            if db > 6.0 {
                v.push(Warn { level: 1, ch, text: format!("{name} boosts up to +{db:.1} dB around {} — less headroom, it may clip.", fmt_hz(f as f32)) });
            }
        }
        if out.gain_db > 0.05 && out.comp.ratio == 0 {
            v.push(Warn { level: 1, ch, text: format!("{name} has +{:.1} dB gain while its limiter is off.", out.gain_db) });
        }
        if out.delay_ms > 20.0 {
            v.push(Warn { level: 0, ch, text: format!("{name} is delayed {:.1} ms — check this is intended.", out.delay_ms) });
        }
    }
    for (i, inp) in s.inputs.iter().enumerate() {
        let ch = Some(i);
        let name = ch_name(i);
        if inp.gain_db > 6.0 {
            v.push(Warn { level: 1, ch, text: format!("{name} has +{:.1} dB input gain — easy to clip.", inp.gain_db) });
        }
        if inp.gate.threshold_db > -45.0 {
            v.push(Warn { level: 0, ch, text: format!("{name}: the gate closes below {} — quiet passages will be cut.", fmt_db(inp.gate.threshold_db)) });
        }
    }
    if s.inputs.iter().all(|i| i.mute) {
        v.push(Warn { level: 1, ch: None, text: "All inputs are muted.".into() });
    }
    v.sort_by(|a, b| b.level.cmp(&a.level));
    v
}

// ------------------------------------------------------------------ small painted pieces

pub fn text_w(ui: &egui::Ui, t: &str, f: egui::FontId) -> f32 {
    ui.fonts(|fo| fo.layout_no_wrap(t.to_string(), f, TEXT).size().x)
}

fn pill_bg(p: &egui::Painter, r: Rect, hover: bool) {
    p.rect(r, CornerRadius::same(15), if hover { BG3 } else { BG2 }, Stroke::new(1.0_f32, if hover { LINE2 } else { LINE }), StrokeKind::Inside);
}

fn chevron_down(p: &egui::Painter, c: Pos2, col: Color32) {
    p.line(vec![c + Vec2::new(-4.0, -2.0), c + Vec2::new(0.0, 2.0), c + Vec2::new(4.0, -2.0)], Stroke::new(1.4_f32, col));
}

fn undo_icon(p: &egui::Painter, c: Pos2, col: Color32, mirrored: bool) {
    let s = if mirrored { -1.0 } else { 1.0 };
    let mut pts = Vec::new();
    for i in 0..=12 {
        let a = std::f32::consts::PI * (1.15 - i as f32 / 12.0 * 1.3);
        pts.push(c + Vec2::new(s * 6.0 * a.cos(), -6.0 * a.sin() + 2.0));
    }
    let start = pts[0];
    p.line(pts, Stroke::new(1.6_f32, col));
    p.line(vec![start + Vec2::new(s * 0.5, -5.0), start, start + Vec2::new(s * 5.0, 0.5)], Stroke::new(1.6_f32, col));
}

fn warn_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let pts = vec![c + Vec2::new(0.0, -6.5), c + Vec2::new(7.0, 5.5), c + Vec2::new(-7.0, 5.5)];
    p.add(egui::Shape::convex_polygon(pts, col.gamma_multiply(0.25), Stroke::new(1.4_f32, col)));
    p.line_segment([c + Vec2::new(0.0, -2.0), c + Vec2::new(0.0, 1.5)], Stroke::new(1.6_f32, col));
    p.circle_filled(c + Vec2::new(0.0, 3.6), 0.9, col);
}

fn target_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_stroke(c, 6.0, Stroke::new(1.4_f32, col));
    p.circle_filled(c, 2.2, col);
}

fn check_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_stroke(c, 6.5, Stroke::new(1.3_f32, col));
    p.line(vec![c + Vec2::new(-3.0, 0.0), c + Vec2::new(-0.8, 2.4), c + Vec2::new(3.2, -2.4)], Stroke::new(1.5_f32, col));
}

/// The connection choice string ("usb", "demo", "serial:COM3" …) of a link configuration.
pub fn config_choice(c: &LinkConfig) -> String {
    match c {
        LinkConfig::Usb => "usb".to_string(),
        LinkConfig::Demo => "demo".into(),
        LinkConfig::Off => "off".into(),
        LinkConfig::Serial { port } => format!("serial:{port}"),
        LinkConfig::Tcp { addr } => format!("tcp:{addr}"),
    }
}

/// The unit's name from its version text, e.g. "4x4MINI V010" → "4x4 Mini".
pub fn unit_name(st: &LinkStatus) -> String {
    let model = st.version.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
    match model.as_str() {
        "4X4MINI" => "4x4 Mini".into(),
        "4X4MINIPRO" => "4x4 Mini Pro".into(),
        "" => if st.transport.to_ascii_lowercase().contains("demo") { "Demo unit".into() } else { "DSP 4x4".into() },
        _ => st.version.clone(),
    }
}

/// A bind address as people can open it ("0.0.0.0:8080" → "127.0.0.1:8080").
pub fn display_addr(a: &str) -> String {
    a.replace("0.0.0.0", "127.0.0.1")
}

fn disk_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let r = Rect::from_center_size(c, Vec2::new(12.0, 12.0));
    p.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.3_f32, col), StrokeKind::Inside);
    p.rect_filled(Rect::from_min_max(Pos2::new(r.left() + 3.0, r.top() + 1.0), Pos2::new(r.right() - 3.0, r.top() + 4.5)), CornerRadius::ZERO, col);
    p.rect_stroke(Rect::from_min_max(Pos2::new(r.left() + 3.0, r.bottom() - 5.0), Pos2::new(r.right() - 3.0, r.bottom() - 1.0)), CornerRadius::ZERO, Stroke::new(1.0_f32, col), StrokeKind::Inside);
}

fn gear_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let n = 8;
    let mut pts = Vec::new();
    for i in 0..n * 4 {
        let a = std::f32::consts::TAU * i as f32 / (n * 4) as f32;
        let r = if (i / 2) % 2 == 0 { 7.0 } else { 5.2 };
        pts.push(c + Vec2::new(r * a.cos(), r * a.sin()));
    }
    pts.push(pts[0]);
    p.line(pts, Stroke::new(1.3_f32, col));
    p.circle_stroke(c, 2.3, Stroke::new(1.3_f32, col));
}

/// A small open book (library button).
fn book_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let st = Stroke::new(1.3_f32, col);
    let l = [Pos2::new(c.x, c.y - 4.0), Pos2::new(c.x - 6.0, c.y - 5.5), Pos2::new(c.x - 6.0, c.y + 4.5), Pos2::new(c.x, c.y + 6.0)];
    let r = [Pos2::new(c.x, c.y - 4.0), Pos2::new(c.x + 6.0, c.y - 5.5), Pos2::new(c.x + 6.0, c.y + 4.5), Pos2::new(c.x, c.y + 6.0)];
    p.add(egui::Shape::line(l.to_vec(), st));
    p.add(egui::Shape::line(r.to_vec(), st));
    p.line_segment([Pos2::new(c.x, c.y - 4.0), Pos2::new(c.x, c.y + 6.0)], st);
}
