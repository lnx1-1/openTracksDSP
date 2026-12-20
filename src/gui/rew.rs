//! REW window: "Automatic" (through REW's API: measure, let REW calculate, apply) and
//! "Manual" (paste REW's exported filter text). Plus the measured/predicted overlay on the EQ graph.

use super::eq::Map;
use super::theme::*;
use super::{text_w, App, Sel};
use crate::model::{DspState, OUTPUTS};
use crate::rew::{self, AutoEq, Curve};
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use serde_json::Value;

pub const MEASURED: Color32 = Color32::from_rgb(0x84, 0x8b, 0x95);
pub const PREDICTED: Color32 = Color32::from_rgb(0xf4, 0xf6, 0xf8);

#[derive(Default)]
pub struct RewUi {
    pub tab: usize,
    pub solo: bool,
    pub eq_off: bool,
    pub name: String,
    pub addr: String,
    /// (title, uuid), oldest first
    pub list: Vec<(String, String)>,
    pub pick: Option<String>,
    pub range_for: Option<usize>,
    pub lo: f32,
    pub hi: f32,
    pub max_boost: f32,
    pub max_q: f32,
    pub status: Option<Result<String, String>>,
    pub result: Option<Result<String, String>>,
    pub seen_seq: u64,
    pub pending: Option<(String, Option<DspState>)>,
    pub overlay: bool,
    pub checked_once: bool,
    cache: Option<(u64, usize, Option<Curve>)>,
}

impl RewUi {
    pub fn new() -> Self {
        RewUi { solo: true, eq_off: true, max_boost: 6.0, max_q: 10.0, overlay: true, ..Default::default() }
    }
}

fn summary_text(v: &Value) -> String {
    let d = |k: &str| v.pointer(&format!("/summary/{k}/max_db")).and_then(|x| x.as_f64());
    match (d("measured_deviation"), d("predicted_deviation")) {
        (Some(a), Some(b)) => format!("largest deviation {a:.1} dB → {b:.1} dB predicted"),
        (Some(a), None) => format!("largest deviation from flat {a:.1} dB"),
        _ => String::new(),
    }
}

impl App {
    fn rew_start(&mut self, name: &str, before: Option<DspState>, f: impl FnOnce(&crate::engine::Engine) -> Result<Value, String> + Send + 'static) {
        match rew::spawn(&self.engine, name, f) {
            Ok(()) => {
                self.rew.pending = Some((name.to_string(), before));
                self.rew.result = None;
            }
            Err(e) => self.rew.result = Some(Err(e)),
        }
    }

    fn rew_check(&mut self) {
        self.rew_start("check", None, rew::status);
    }

    /// Pick up finished REW jobs (called every frame).
    pub(super) fn rew_poll(&mut self) {
        let job = self.engine.rew.job();
        if job.busy.is_some() || job.seq == self.rew.seen_seq {
            return;
        }
        self.rew.seen_seq = job.seq;
        let Some((name, before)) = self.rew.pending.take() else { return };
        match (&job.error, &job.last) {
            (Some(e), _) => {
                if name == "check" {
                    self.rew.status = Some(Err(e.clone()));
                } else {
                    self.rew.result = Some(Err(e.clone()));
                    self.toast("REW: something went wrong (see the REW window)");
                }
            }
            (None, Some(v)) => match name.as_str() {
                "check" => {
                    let ms = v["measurements"].as_array().cloned().unwrap_or_default();
                    self.rew.list = ms.iter().map(|m| (m["title"].as_str().unwrap_or("").to_string(), m["uuid"].as_str().unwrap_or("").to_string())).collect();
                    if self.rew.pick.as_ref().is_some_and(|p| !self.rew.list.iter().any(|m| &m.1 == p)) {
                        self.rew.pick = None;
                    }
                    let audio = if v["audio"]["ready"].as_bool() == Some(false) { " · audio not ready" } else { "" };
                    self.rew.status = Some(Ok(format!("REW {} · {} measurement(s){audio}", v["version"].as_str().unwrap_or("?").split(" API").next().unwrap_or(""), ms.len())));
                }
                "measure" => {
                    let t = v.pointer("/measurement/title").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    self.rew.result = Some(Ok(format!("Measured “{t}”. {}. It is drawn on the EQ graph.", summary_text(v))));
                    self.rew.pick = None;
                    self.toast(format!("REW measurement “{t}” done"));
                    self.rew_check();
                }
                "show" => self.rew.result = Some(Ok(format!("On the graph. {}.", summary_text(v)))),
                _ => {
                    let n = v["filters"].as_array().map(|a| a.len()).or_else(|| v["filters_used"].as_u64().map(|n| n as usize)).unwrap_or(0);
                    let out = v["output"].as_u64().unwrap_or(0);
                    let extra = summary_text(v);
                    self.rew.result = Some(Ok(format!("{n} filter(s) applied to Out {out}{}. Undo or the session “{}” (under Save) brings the old EQ back.", if extra.is_empty() { String::new() } else { format!(" · {extra}") }, v["snapshot_before"].as_str().unwrap_or(""))));
                    if let Some(b) = before {
                        self.history.record(&b, &format!("rew{}", job.seq), self.now);
                        self.history.break_group();
                    }
                    self.toast(format!("REW EQ applied to Out {out}"));
                }
            },
            _ => {}
        }
    }

    pub(super) fn rew_window(&mut self, ctx: &egui::Context, s: &mut DspState) {
        self.rew_poll();
        if !self.rew_open {
            return;
        }
        let Sel::Out(o) = self.sel else {
            self.rew_open = false;
            return;
        };
        if self.rew.range_for != Some(o) {
            let (lo, hi) = rew::passband(s, o);
            self.rew.range_for = Some(o);
            self.rew.lo = lo.max(20.0);
            self.rew.hi = hi.min(20000.0);
            self.rew.name.clear();
        }
        if !self.rew.checked_once {
            self.rew.checked_once = true;
            self.rew.addr = self.engine.rew.addr();
            self.rew_check();
        }
        let mut open = true;
        egui::Window::new(format!("REW — measure and correct Out {}", o + 1))
            .id(egui::Id::new("rewwin"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(560.0);
                if let Some(t) = segmented(ui, &["Automatic (REW API)", "Manual (paste filters)"], self.rew.tab, 560.0, 28.0) {
                    self.rew.tab = t;
                }
                ui.add_space(10.0);
                if self.rew.tab == 0 {
                    self.rew_auto_tab(ui, s, o);
                } else {
                    self.rew_manual_tab(ui, s, o);
                }
            });
        if !open {
            self.rew_open = false;
        }
    }

    fn rew_auto_tab(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let job = self.engine.rew.job();
        let busy = job.busy.is_some();
        // connection
        ui.horizontal(|ui| {
            let (col, text) = match &self.rew.status {
                None => (TEXT3, "checking REW…".to_string()),
                Some(Ok(t)) => (OK, t.clone()),
                Some(Err(_)) => (DANGER, "REW not reachable".to_string()),
            };
            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, col);
            ui.label(egui::RichText::new(text).color(TEXT2).size(12.5));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!busy, egui::Button::new("Check")).clicked() {
                    self.engine.rew.set_addr(&self.rew.addr);
                    self.rew.addr = self.engine.rew.addr();
                    self.rew_check();
                }
                ui.add(egui::TextEdit::singleline(&mut self.rew.addr).font(mono(12.0)).desired_width(130.0)).on_hover_text("REW's API address (REW: Preferences → API)");
            });
        });
        if let Some(Err(e)) = &self.rew.status {
            ui.label(egui::RichText::new(e).color(TEXT3).size(11.5));
            ui.label(egui::RichText::new("Or use the Manual tab: it works without the API.").color(TEXT3).size(11.5));
        }
        ui.add_space(8.0);
        hairline(ui);

        // 1 — measure
        ui.add_space(6.0);
        caption(ui, "1 · Measure this output with REW");
        let default_name = if s.outputs[o].name.is_empty() { format!("Out {}", o + 1) } else { format!("Out {} {}", o + 1, s.outputs[o].name) };
        field_row(ui, "Name", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.rew.name).hint_text(default_name.clone()).desired_width(FIELD_W + 60.0));
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.rew.solo, "Only this output plays").on_hover_text("Mutes the other outputs during the sweep, then restores them");
            ui.add_space(10.0);
            ui.checkbox(&mut self.rew.eq_off, "EQ off while measuring").on_hover_text("Bypasses this output's 7 EQ bands during the sweep (needed before letting REW calculate a new EQ)");
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(egui::RichText::new(format!("Measure Out {}", o + 1)).strong())).clicked() {
                let name = if self.rew.name.trim().is_empty() { default_name.clone() } else { self.rew.name.trim().to_string() };
                let (solo, eq_off) = (self.rew.solo, self.rew.eq_off);
                self.rew_start("measure", None, move |e| rew::measure(e, Some(o), Some(name), solo, eq_off));
            }
        });
        ui.label(egui::RichText::new("Uses REW's sweep, soundcard, mic calibration and level settings. Start with the amplifier turned down.").color(TEXT3).size(11.0));
        ui.add_space(8.0);
        hairline(ui);

        // 2 — calculate
        ui.add_space(6.0);
        caption(ui, "2 · Let REW calculate the EQ (flat target, 7 bands, ±12 dB)");
        field_row(ui, "Measurement", |ui| {
            let label = match &self.rew.pick {
                None => "Newest".to_string(),
                Some(u) => self.rew.list.iter().find(|m| &m.1 == u).map(|m| m.0.clone()).unwrap_or_else(|| "Newest".into()),
            };
            egui::ComboBox::from_id_salt("rewpick").width(FIELD_W + 60.0).selected_text(label).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.rew.pick, None, "Newest");
                for (t, u) in self.rew.list.iter().rev() {
                    ui.selectable_value(&mut self.rew.pick, Some(u.clone()), if t.is_empty() { u.as_str() } else { t.as_str() });
                }
            });
        });
        field_row(ui, "Range", |ui| {
            ui.add(dv(&mut self.rew.lo).range(20.0..=19000.0).speed(1.0).suffix(" Hz").max_decimals(0));
            ui.label("–");
            ui.add(dv(&mut self.rew.hi).range(30.0..=20000.0).speed(10.0).suffix(" Hz").max_decimals(0));
        });
        field_row(ui, "Limits", |ui| {
            ui.add(dv(&mut self.rew.max_boost).range(0.0..=12.0).speed(0.1).prefix("boost ≤ ").suffix(" dB").max_decimals(0));
            ui.add(dv(&mut self.rew.max_q).range(1.0..=30.0).speed(0.1).prefix("Q ≤ ").max_decimals(1));
        });
        ui.label(egui::RichText::new("The range starts as the crossover passband. Keep boosts small: room dips rarely fill up.").color(TEXT3).size(11.0));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let pick = self.rew.pick.clone();
            if ui.add_enabled(!busy, egui::Button::new(egui::RichText::new("Calculate in REW and apply").strong())).clicked() {
                let opt = AutoEq { start_hz: Some(self.rew.lo), end_hz: Some(self.rew.hi.max(self.rew.lo + 10.0)), max_boost_db: self.rew.max_boost, max_q: self.rew.max_q, ..AutoEq::default() };
                let p = pick.clone();
                self.rew_start("auto-eq", Some(s.clone()), move |e| rew::auto_eq(e, o, p.as_deref(), opt));
            }
            if ui.add_enabled(!busy, egui::Button::new("Use REW's own filters")).on_hover_text("Take the filters you set or matched yourself in REW's EQ window for this measurement").clicked() {
                let p = pick.clone();
                self.rew_start("apply-filters", Some(s.clone()), move |e| rew::apply_filters(e, o, p.as_deref()));
            }
            if ui.add_enabled(!busy, egui::Button::new("Show on graph")).on_hover_text("Draw this measurement on the EQ graph (assumes it was measured with the EQ off)").clicked() {
                let p = pick.clone();
                self.rew_start("show", None, move |e| rew::show_on_graph(e, o, p.as_deref(), false));
            }
        });
        ui.add_space(8.0);
        hairline(ui);
        ui.add_space(6.0);

        // 3 — result
        if let Some(b) = &job.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                let secs = job.started_ms_ago.unwrap_or(0) / 1000;
                let what = match b.as_str() {
                    "measure" => "REW is measuring",
                    "check" => "asking REW",
                    "show" => "reading the measurement",
                    _ => "REW is calculating",
                };
                ui.label(egui::RichText::new(format!("{what}… {secs} s")).color(TEXT2));
                if b == "measure" {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Stop sweep").clicked() {
                            let _ = rew::cancel(&self.engine);
                        }
                    });
                }
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        } else {
            match &self.rew.result {
                Some(Ok(t)) => {
                    ui.label(egui::RichText::new(t).color(OK).size(12.0));
                }
                Some(Err(t)) => {
                    ui.label(egui::RichText::new(t).color(DANGER).size(12.0));
                }
                None => {
                    ui.label(egui::RichText::new("3 · Measure again with “EQ off” unticked to check the result.").color(TEXT3).size(11.5));
                }
            }
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.rew.overlay, "Show measurement on the EQ graph");
            if self.engine.rew.curve(o).is_some() && ui.small_button("Remove").clicked() {
                self.engine.rew.clear_curve(o);
            }
        });
    }

    fn rew_manual_tab(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let steps = [
            "In REW, measure this output alone (mute the others, set its EQ flat or bypassed).",
            "Open REW's EQ window: Equaliser “Generic”, Configurable PEQ with 7 filters, gain −12…+12 dB.",
            "Target: shape “None” (flat), “Calculate target level”, set the match range, “Match target”.",
            "Use “Export filter settings as text” (or copy the text) and paste it below.",
        ];
        for (i, t) in steps.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("{}", i + 1)).font(mono(12.0)).color(ACCENT));
                ui.label(egui::RichText::new(*t).color(TEXT2).size(12.0));
            });
        }
        ui.label(egui::RichText::new("Step-by-step guide with mic setup and safety tips: MEASURING.md next to the program.").color(TEXT3).size(11.0));
        ui.add_space(6.0);
        ui.add(egui::TextEdit::multiline(&mut self.rew_text).font(mono(12.0)).desired_rows(8).desired_width(f32::INFINITY).hint_text("Filter  1: ON  PK  Fc  63.5 Hz  Gain -4.2 dB  Q 4.30"));
        let bands = crate::engine::parse_rew_filters(&self.rew_text);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("{} filter(s) recognised", bands.len())).color(if bands.is_empty() { TEXT3 } else { OK }).size(12.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!bands.is_empty(), egui::Button::new(format!("Apply to Out {}", o + 1))).clicked() {
                    let mut v = crate::model::default_bands();
                    let n = bands.len();
                    for (i, b) in bands.into_iter().take(crate::model::BANDS).enumerate() {
                        v[i] = b;
                    }
                    s.outputs[o].peq = v;
                    self.touch("rew");
                    self.toast(format!("Loaded {} REW filter(s) into Out {}{}", n.min(7), o + 1, if n > 7 { " (extra filters left out)" } else { "" }));
                    self.rew_open = false;
                }
            });
        });
    }

    /// Measured (grey) and predicted-with-this-EQ (amber) curves on the EQ graph.
    pub(super) fn rew_overlay(&mut self, ui: &Ui, clip: &egui::Painter, m: &Map, s: &DspState, o: usize) {
        if !self.rew.overlay || o >= OUTPUTS {
            return;
        }
        let rev = self.engine.rew.curves_rev();
        if !matches!(&self.rew.cache, Some((r, k, _)) if *r == rev && *k == o) {
            self.rew.cache = Some((rev, o, self.engine.rew.curve(o)));
        }
        let Some((_, _, Some(c))) = &self.rew.cache else { return };
        let plot = m.r;
        let to_pts = |v: &[f32]| -> Vec<Pos2> {
            c.freqs.iter().zip(v).filter(|(f, _)| **f >= 20.0 && **f <= 20000.0).map(|(f, d)| Pos2::new(m.x(*f), m.y(*d).clamp(plot.top(), plot.bottom()))).collect()
        };
        let out = &s.outputs[o];
        let measured = to_pts(&c.relative());
        let predicted = to_pts(&c.predicted(&out.peq, out.gain_db));
        clip.add(egui::Shape::line(measured, Stroke::new(1.3_f32, MEASURED)));
        clip.add(egui::Shape::line(predicted, Stroke::new(1.6_f32, PREDICTED)));

        // legend chip (click × to hide)
        let p = ui.painter();
        let t1 = format!("REW: {}", c.title);
        let w = text_w(ui, &t1, regular(11.0)) + 150.0;
        let r = Rect::from_min_size(Pos2::new(plot.left() + 8.0, plot.top() + 6.0), Vec2::new(w, 22.0));
        p.rect(r, CornerRadius::same(5), BG2.gamma_multiply(0.92), Stroke::new(1.0_f32, LINE2), StrokeKind::Inside);
        let mut x = r.left() + 8.0;
        p.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, &t1, regular(11.0), TEXT2);
        x += text_w(ui, &t1, regular(11.0)) + 10.0;
        p.hline(x..=x + 12.0, r.center().y, Stroke::new(1.5_f32, MEASURED));
        p.text(Pos2::new(x + 15.0, r.center().y), Align2::LEFT_CENTER, "meas.", regular(10.5), TEXT3);
        x += 52.0;
        p.hline(x..=x + 12.0, r.center().y, Stroke::new(2.0_f32, PREDICTED));
        p.text(Pos2::new(x + 15.0, r.center().y), Align2::LEFT_CENTER, "pred.", regular(10.5), TEXT3);
        let xr = Rect::from_center_size(Pos2::new(r.right() - 11.0, r.center().y), Vec2::splat(16.0));
        let resp = ui.interact(xr, ui.id().with(("rewx", o)), Sense::click()).on_hover_text("Hide the REW curves");
        p.text(xr.center(), Align2::CENTER_CENTER, "×", regular(13.0), if resp.hovered() { TEXT } else { TEXT3 });
        if resp.clicked() {
            self.rew.overlay = false;
            self.toast("REW curves hidden (turn them on again in the REW window)");
        }
    }
}
