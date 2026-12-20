//! "Calibrate room" wizard: speakers → prepare → crossover (measured, then chosen) → measure →
//! correct → balance → check → save.
//! The steps themselves live in `crate::wizard` (shared with the web page and the agent tools);
//! this file is only the window.

use super::theme::*;
use super::{App, Sel};
use crate::model::{DspState, OUTPUTS};
use crate::rew::{self, AutoEq};
use crate::wizard::{self, Kind, Role, LAYOUTS};
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use serde_json::{json, Value};

const STEPS: [&str; 8] = ["Speakers", "Prepare", "Crossover", "Measure", "Correct", "Balance", "Check", "Save"];
const W: f32 = 660.0;

#[derive(Default)]
pub struct CalUi {
    pub open: bool,
    pub step: usize,
    pub layout: usize,
    pub xo: f32,
    /// lower crossover (sub ↔ kick)
    pub xo2: f32,
    pub fresh: bool,
    /// step 1: the person sets the crossover now instead of finding it in step 3
    pub know_xo: bool,
    pub applied: bool,
    /// REW Pro: the app starts the sweeps itself
    pub pro: bool,
    pub rew_ok: Option<Result<String, String>>,
    pub noise: Option<usize>,
    pub max_boost: f32,
    pub sub_boost: f32,
    /// largest deviation from flat when first measured / at the check
    pub before: [Option<f64>; OUTPUTS],
    pub after: [Option<f64>; OUTPUTS],
    pub eq_res: [Option<String>; OUTPUTS],
    pub balance: Option<Result<Vec<String>, String>>,
    /// crossover suggestion from the open measurements
    pub xo_res: Option<Value>,
    pub pol: Vec<(Option<String>, Option<String>, Option<String>)>,
    pub slot: usize,
    pub name: String,
    pub saved: Option<Result<String, String>>,
    pub msg: Option<Result<String, String>>,
    /// running job: (name, state before it for undo)
    pending: Option<(String, Option<DspState>)>,
    seen_seq: u64,
    /// what the person is asked to do in REW right now
    waiting: Option<String>,
    sums: Option<(u64, u64, Vec<Option<Value>>)>,
}

impl CalUi {
    pub fn new() -> Self {
        CalUi { layout: 2, xo: 80.0, xo2: 80.0, fresh: true, max_boost: 3.0, sub_boost: 0.0, ..Default::default() }
    }
}

fn fmt_dev(v: Option<f64>) -> String {
    v.map(|d| format!("±{d:.1} dB")).unwrap_or_else(|| "–".into())
}

impl App {
    pub(super) fn open_calibration(&mut self, step: usize) {
        self.cal.open = true;
        self.cal.step = step.min(STEPS.len() - 1);
        if let Some(x) = self.engine.cal.setup() {
            if let Some(i) = LAYOUTS.iter().position(|l| l.id == x.id) {
                self.cal.layout = i;
                if x.xo > 0.0 {
                    self.cal.xo = x.xo;
                }
                if x.xo2 > 0.0 {
                    self.cal.xo2 = x.xo2;
                }
                self.cal.applied = true;
            }
        }
        self.cal.slot = wizard::free_slot(&self.engine);
        if self.cal.rew_ok.is_none() {
            self.cal_job("cal-check", None, rew::status);
        }
    }

    fn cal_job(&mut self, name: &str, before: Option<DspState>, f: impl FnOnce(&crate::engine::Engine) -> Result<Value, String> + Send + 'static) {
        match rew::spawn(&self.engine, name, f) {
            Ok(()) => {
                self.cal.pending = Some((name.to_string(), before));
                self.cal.msg = None;
            }
            Err(e) => self.cal.msg = Some(Err(e)),
        }
    }

    fn cal_busy(&self) -> Option<String> {
        self.engine.rew.job().busy
    }

    fn cal_layout(&self) -> &'static wizard::Layout {
        &LAYOUTS[self.cal.layout.min(LAYOUTS.len() - 1)]
    }

    fn cal_roles(&self, s: &DspState) -> Vec<Role> {
        wizard::roles(self.cal_layout(), s)
    }

    /// Kept REW curve summaries per output (refreshed when curves or settings change).
    fn cal_summaries(&mut self) -> Vec<Option<Value>> {
        let key = (self.engine.rew.curves_rev(), self.engine.revision());
        if !matches!(&self.cal.sums, Some((a, b, _)) if (*a, *b) == key) {
            let v = (0..OUTPUTS).map(|o| rew::curve_summary(&self.engine, o)).collect();
            self.cal.sums = Some((key.0, key.1, v));
        }
        self.cal.sums.as_ref().map(|x| x.2.clone()).unwrap_or_default()
    }

    fn cal_poll(&mut self) {
        let job = self.engine.rew.job();
        if job.busy.is_some() || job.seq == self.cal.seen_seq {
            return;
        }
        self.cal.seen_seq = job.seq;
        let Some((name, before)) = self.cal.pending.take() else { return };
        self.cal.waiting = None;
        let (kind, arg) = name.split_once(':').unwrap_or((name.as_str(), ""));
        let n: usize = arg.parse().unwrap_or(0);
        if let Some(e) = &job.error {
            if kind == "cal-check" {
                self.cal.rew_ok = Some(Err(e.clone()));
            } else {
                self.cal.msg = Some(Err(e.clone()));
            }
            return;
        }
        let Some(v) = job.last.clone() else { return };
        let dev = |v: &Value, k: &str| v.pointer(&format!("/summary/{k}/max_db")).and_then(|x| x.as_f64());
        match kind {
            "cal-check" => {
                let ver = v["version"].as_str().unwrap_or("?").split(" API").next().unwrap_or("").to_string();
                let audio = if v["audio"]["ready"].as_bool() == Some(false) { " · audio not ready" } else { "" };
                self.cal.rew_ok = Some(Ok(format!("REW {ver} found{audio}")));
            }
            "cal-measure" => {
                self.cal.before[n] = dev(&v, "measured_deviation");
                self.cal.eq_res[n] = None;
                self.toast(format!("Out {} measured", n + 1));
            }
            "cal-measure-all" => {
                for o in 0..OUTPUTS {
                    if let Some(v) = rew::curve_summary(&self.engine, o) {
                        self.cal.before[o] = v.pointer("/measured_deviation/max_db").and_then(|x| x.as_f64());
                    }
                }
                self.toast("All outputs measured");
            }
            "cal-wide" => {
                self.cal.xo_res = None;
                self.toast(format!("Out {} measured with its crossover opened", n + 1));
            }
            "cal-xo" => {
                // start the sliders at the suggestion; the person can still move them
                if let Some(x) = v["crossover_hz"].as_f64().filter(|x| *x > 0.0) {
                    self.cal.xo = x as f32;
                }
                if let Some(x) = v["crossover_low_hz"].as_f64().filter(|x| *x > 0.0) {
                    self.cal.xo2 = x as f32;
                }
                self.cal.xo_res = Some(v);
            }
            "cal-verify" => {
                self.cal.after[n] = dev(&v, "measured_deviation");
                self.toast(format!("Out {} checked", n + 1));
            }
            "cal-eq" => {
                for r in v["results"].as_array().cloned().unwrap_or_default() {
                    let o = r["output"].as_u64().unwrap_or(1) as usize - 1;
                    if o >= OUTPUTS {
                        continue;
                    }
                    self.cal.eq_res[o] = Some(if r["flat"].as_bool() == Some(true) {
                        "already flat — no filters needed".to_string()
                    } else {
                        let k = r["filters"].as_array().map(|a| a.len()).unwrap_or(0);
                        format!("{k} filter{} · {} → {} predicted", if k == 1 { "" } else { "s" }, fmt_dev(dev(&r, "measured_deviation")), fmt_dev(dev(&r, "predicted_deviation")))
                    });
                }
                if let Some(b) = before {
                    self.history.record(&b, &format!("cal{}", job.seq), self.now);
                    self.history.break_group();
                }
                self.toast("EQ calculated by REW and applied");
            }
            "cal-pa" | "cal-pb" => {
                let u = v["uuid"].as_str().unwrap_or("").to_string();
                if self.cal.pol.len() <= n {
                    self.cal.pol.resize(n + 1, (None, None, None));
                }
                if kind == "cal-pa" {
                    self.cal.pol[n].0 = Some(u);
                } else {
                    self.cal.pol[n].1 = Some(u);
                }
                if let (Some(a), Some(b)) = (self.cal.pol[n].0.clone(), self.cal.pol[n].1.clone()) {
                    self.cal_job(&format!("cal-pc:{n}"), Some(self.engine.snapshot()), move |e| wizard::polarity(e, None, n, Some((a, b))));
                }
            }
            "cal-pc" | "cal-pol" => {
                for (i, c) in v["checks"].as_array().cloned().unwrap_or_default().iter().enumerate() {
                    let k = if kind == "cal-pc" { n } else { i };
                    if self.cal.pol.len() <= k {
                        self.cal.pol.resize(k + 1, (None, None, None));
                    }
                    let flipped = c["kept"].as_str() == Some("flipped");
                    let outs: Vec<String> = c["outputs_flipped"].as_array().cloned().unwrap_or_default().iter().map(|x| format!("Out {}", x)).collect();
                    self.cal.pol[k].2 = Some(format!(
                        "{} · {:.1} dB around the crossover · {}",
                        if flipped { format!("polarity of {} inverted", outs.join(", ")) } else { "polarity kept as it was".to_string() },
                        c["difference_db"].as_f64().unwrap_or(0.0),
                        if flipped { "they now add up instead of cancelling" } else { "flipping gave less" }
                    ));
                }
                self.toast("Polarity checked");
            }
            _ => {}
        }
    }

    pub(super) fn calibration_window(&mut self, ctx: &egui::Context, s: &DspState) {
        self.cal_poll();
        if !self.cal.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Calibrate room")
            .id(egui::Id::new("calwin"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(W)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(W);
                self.cal_stepper(ui);
                ui.add_space(10.0);
                self.cal_hold_banner(ui);
                match self.cal.step {
                    0 => self.cal_speakers(ui, s),
                    1 => self.cal_prepare(ui, s),
                    2 => self.cal_crossover(ui, s),
                    3 => self.cal_measure(ui, s),
                    4 => self.cal_correct(ui, s),
                    5 => self.cal_balance(ui, s),
                    6 => self.cal_check(ui, s),
                    _ => self.cal_save(ui, s),
                }
                ui.add_space(10.0);
                self.cal_status_line(ui);
                ui.add_space(8.0);
                hairline(ui);
                ui.add_space(8.0);
                self.cal_footer(ui);
            });
        if !open {
            self.cal_close();
        }
    }

    fn cal_close(&mut self) {
        self.cal.open = false;
        wizard::stop_waiting(&self.engine);
        if self.cal.noise.take().is_some() || wizard::holding(&self.engine).is_some() {
            wizard::release(&self.engine);
        }
    }

    fn cal_stepper(&mut self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(Vec2::new(W, 44.0), Sense::hover());
        let p = ui.painter();
        let w = r.width() / STEPS.len() as f32;
        let y = r.top() + 11.0;
        p.hline(r.left() + w / 2.0..=r.right() - w / 2.0, y, Stroke::new(1.0_f32, LINE2));
        for (i, name) in STEPS.iter().enumerate() {
            let c = Pos2::new(r.left() + w * (i as f32 + 0.5), y);
            let hit = Rect::from_center_size(Pos2::new(c.x, r.center().y), Vec2::new(w, r.height()));
            let reach = i == 0 || self.cal.applied;
            let resp = ui.interact(hit, ui.id().with(("calstep", i)), Sense::click());
            let (fill, fg) = if i == self.cal.step {
                (ACCENT, Color32::from_rgb(0x0e, 0x10, 0x13))
            } else if i < self.cal.step {
                (BG4, TEXT)
            } else {
                (BG2, TEXT3)
            };
            p.circle(c, 10.0, fill, Stroke::new(1.0_f32, if i == self.cal.step { ACCENT } else { LINE2 }));
            p.text(c, Align2::CENTER_CENTER, format!("{}", i + 1), semibold(11.0), fg);
            let col = if i == self.cal.step { TEXT } else if resp.hovered() && reach { TEXT2 } else { TEXT3 };
            p.text(Pos2::new(c.x, r.bottom() - 6.0), Align2::CENTER_CENTER, *name, regular(11.5), col);
            if resp.clicked() && reach && self.cal_busy().is_none() {
                self.cal.step = i;
            }
        }
    }

    fn cal_hold_banner(&mut self, ui: &mut Ui) {
        let Some((play, eq_off, opened)) = wizard::holding(&self.engine) else { return };
        let what = if let Some(o) = self.cal.noise {
            format!("Pink noise on Out {} — the other outputs are muted", o + 1)
        } else {
            format!(
                "Only {} play{}{} until the measurement is taken",
                play.iter().map(|o| format!("Out {}", o + 1)).collect::<Vec<_>>().join(" + "),
                if play.len() == 1 { "s" } else { "" },
                if opened {
                    " (crossover opened, EQ off)"
                } else if eq_off {
                    " (EQ off)"
                } else {
                    ""
                }
            )
        };
        egui::Frame::new().fill(BG3).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.set_width(W - 20.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, SOLO);
                ui.label(egui::RichText::new(what).color(TEXT).size(12.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(if self.cal.noise.is_some() { "Stop noise" } else { "Put back" }).clicked() {
                        wizard::stop_waiting(&self.engine);
                        wizard::release(&self.engine);
                        self.cal.noise = None;
                    }
                });
            });
        });
        ui.add_space(8.0);
    }

    fn cal_status_line(&mut self, ui: &mut Ui) {
        let job = self.engine.rew.job();
        if let Some(b) = &job.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                let secs = job.started_ms_ago.unwrap_or(0) / 1000;
                let text = match &self.cal.waiting {
                    Some(w) => format!("{w} · waiting {secs} s"),
                    None => match b.split(':').next().unwrap_or("") {
                        "cal-measure" | "cal-verify" | "cal-wide" => format!("REW is measuring… {secs} s"),
                        "cal-xo" => "reading the measurements…".into(),
                        "cal-eq" => format!("REW is calculating the EQ… {secs} s"),
                        "cal-pol" => format!("REW measures the pairs twice… {secs} s"),
                        "cal-check" => "asking REW…".into(),
                        _ => format!("working… {secs} s"),
                    },
                };
                ui.label(egui::RichText::new(text).color(TEXT).size(12.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.cal.waiting.is_some() {
                        if ui.button("Cancel").clicked() {
                            wizard::stop_waiting(&self.engine);
                        }
                    } else if b.starts_with("cal-measure") || b.starts_with("cal-verify") || b.starts_with("cal-pol") || b.starts_with("cal-wide") {
                        if ui.button("Stop sweep").clicked() {
                            let _ = rew::cancel(&self.engine);
                        }
                    }
                });
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        } else if let Some(m) = &self.cal.msg {
            let (t, c) = match m {
                Ok(t) => (t.clone(), OK),
                Err(t) => (t.clone(), DANGER),
            };
            ui.label(egui::RichText::new(t).color(c).size(12.0));
        }
    }

    fn cal_footer(&mut self, ui: &mut Ui) {
        let busy = self.cal_busy().is_some();
        ui.horizontal(|ui| {
            if self.cal.step > 0 && ui.add_enabled(!busy, egui::Button::new("Back")).clicked() {
                self.cal.step -= 1;
                self.cal.msg = None;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let last = self.cal.step == STEPS.len() - 1;
                let label = match self.cal.step {
                    0 => "Set up outputs and continue",
                    6 => "Continue to save",
                    7 => "Close",
                    _ => "Next",
                };
                if ui.add_enabled(!busy, egui::Button::new(egui::RichText::new(label).font(semibold(12.5)).color(Color32::from_rgb(0x0e, 0x10, 0x13))).fill(ACCENT).min_size(Vec2::new(0.0, 28.0))).clicked() {
                    if last {
                        self.cal_close();
                    } else if self.cal.step == 0 {
                        self.cal_apply_setup();
                    } else {
                        if self.cal.noise.take().is_some() {
                            wizard::release(&self.engine);
                        }
                        self.cal.step += 1;
                        self.cal.msg = None;
                    }
                }
                let hint = match self.cal.step {
                    2 => "Measure, apply the crossover, then continue",
                    3 => "Measure every output, then continue",
                    4 => "Calculate the EQ, then continue",
                    6 => "Optional: skip if you are happy",
                    _ => "",
                };
                ui.label(egui::RichText::new(hint).color(TEXT3).size(11.5));
            });
        });
    }

    fn cal_apply_setup(&mut self) {
        let before = self.engine.snapshot();
        let l = self.cal_layout();
        let (xo, xo2) = if self.cal.know_xo { (Some(self.cal.xo), Some(self.cal.xo2)) } else { (None, None) };
        match wizard::apply_setup(&self.engine, l.id, xo, xo2, self.cal.fresh) {
            Ok(_) => {
                self.history.record(&before, "calibrate-setup", self.now);
                self.history.break_group();
                self.cal.applied = true;
                self.cal.before = Default::default();
                self.cal.after = Default::default();
                self.cal.eq_res = Default::default();
                self.cal.balance = None;
                self.cal.xo_res = None;
                self.cal.pol.clear();
                self.cal.saved = None;
                self.cal.step = 1;
                self.cal.msg = None;
                if let Some(x) = self.engine.cal.setup() {
                    if x.xo > 0.0 {
                        self.cal.xo = x.xo;
                    }
                    if x.xo2 > 0.0 {
                        self.cal.xo2 = x.xo2;
                    }
                }
                self.toast(format!("Outputs set up for {} (session “before calibration” saved)", l.label));
            }
            Err(e) => self.cal.msg = Some(Err(e)),
        }
    }

    // ------------------------------------------------------------ step 1: speakers

    fn cal_speakers(&mut self, ui: &mut Ui, s: &DspState) {
        caption(ui, "What is connected to the outputs?");
        ui.add_space(4.0);
        let cols = 2;
        let cw = (W - 10.0) / cols as f32;
        for row in LAYOUTS.chunks(cols).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (j, l) in row.1.iter().enumerate() {
                    let i = row.0 * cols + j;
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 50.0), Sense::click());
                    let sel = i == self.cal.layout;
                    let p = ui.painter();
                    p.rect(r, CornerRadius::same(6), if sel { BG3 } else if resp.hovered() { BG2 } else { BG1 }, Stroke::new(1.0_f32, if sel { ACCENT } else { LINE2 }), StrokeKind::Inside);
                    p.text(Pos2::new(r.left() + 12.0, r.top() + 15.0), Align2::LEFT_CENTER, l.label, semibold(12.5), if sel { TEXT } else { TEXT2 });
                    let mut about = l.about.to_string();
                    while about.len() > 8 && super::text_w(ui, &about, regular(11.0)) > cw - 24.0 {
                        let cut = about.trim_end_matches('…').rfind(' ').unwrap_or(about.len() - 2);
                        about = format!("{}…", &about[..cut]);
                    }
                    p.text(Pos2::new(r.left() + 12.0, r.top() + 34.0), Align2::LEFT_CENTER, about, regular(11.0), TEXT3);
                    let resp = resp.on_hover_text(l.about);
                    if resp.clicked() && !sel {
                        self.cal.layout = i;
                        if l.xo_hz > 0.0 {
                            self.cal.xo = l.xo_hz;
                        }
                        if l.xo2_hz > 0.0 {
                            self.cal.xo2 = l.xo2_hz;
                        }
                    }
                }
            });
            ui.add_space(6.0);
        }
        let l = self.cal_layout();
        ui.add_space(4.0);
        if l.xo_hz > 0.0 {
            let start = if l.xo2_hz > 0.0 { format!("sub ↔ kick {} and kick ↔ mains {}", wizard::hz(l.xo2_hz), wizard::hz(l.xo_hz)) } else { wizard::hz(l.xo_hz) };
            ui.label(
                egui::RichText::new(format!(
                    "Crossover: you don't need to know it yet. Step 3 measures every speaker on its own and suggests it from what they really do in this room. Until then the outputs start at {start} (safe for most speakers)."
                ))
                .color(TEXT2)
                .size(12.0),
            );
            ui.checkbox(&mut self.cal.know_xo, "I already know my crossover frequency");
            if self.cal.know_xo {
                self.cal_xo_sliders(ui, l);
            }
            ui.add_space(2.0);
        }
        ui.checkbox(&mut self.cal.fresh, "Start fresh: flat EQ, 0 dB level, no delay, normal polarity on the used outputs");
        ui.add_space(6.0);
        caption(ui, "This will set");
        let (px, px2) = if self.cal.know_xo { (self.cal.xo, self.cal.xo2) } else { (l.xo_hz, l.xo2_hz) };
        for (o, line) in wizard::preview(l, s, px, px2).iter().enumerate() {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 16.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, OUT_COLORS[o]);
                ui.label(egui::RichText::new(line).color(if line.contains("not used") { TEXT3 } else { TEXT2 }).size(12.0));
            });
        }
        ui.label(egui::RichText::new("A session “before calibration” is saved first: load it under Save in the top bar to go back. Linked outputs are unlinked so each one gets its own correction.").color(TEXT3).size(11.0));
    }

    /// The crossover slider(s) of a layout, editing `self.cal.xo` / `self.cal.xo2`.
    fn cal_xo_sliders(&mut self, ui: &mut Ui, l: &wizard::Layout) {
        if l.xo2_hz > 0.0 {
            field_row(ui, "Sub ↔ kick", |ui| {
                self.cal.xo2 = self.cal.xo2.clamp(40.0, 140.0);
                ui.add(egui::Slider::new(&mut self.cal.xo2, 40.0..=140.0).logarithmic(true).suffix(" Hz").max_decimals(0).custom_parser(parse_num));
            });
        }
        if l.xo_hz > 0.0 {
            field_row(ui, if l.xo2_hz > 0.0 { "Kick ↔ mains" } else { "Crossover" }, |ui| {
                let (lo, hi) = if l.id == "2way" {
                    (800.0, 5000.0)
                } else if l.xo2_hz > 0.0 {
                    (80.0, 300.0)
                } else {
                    (50.0, 200.0)
                };
                self.cal.xo = self.cal.xo.clamp(lo, hi);
                ui.add(egui::Slider::new(&mut self.cal.xo, lo..=hi).logarithmic(true).suffix(" Hz").max_decimals(0).custom_parser(parse_num));
                ui.label(
                    egui::RichText::new(if l.id == "2way" {
                        "Never below the tweeter maker's lowest safe frequency."
                    } else if l.xo2_hz > 0.0 {
                        "At least half an octave above sub ↔ kick."
                    } else {
                        "80 Hz suits most speakers; small ones 100–120 Hz."
                    })
                    .color(TEXT3)
                    .size(11.0),
                );
            });
            if l.xo2_hz > 0.0 && self.cal.xo2 > self.cal.xo / 1.41 {
                self.cal.xo2 = (self.cal.xo / 1.41).max(40.0);
            }
        }
    }

    // ------------------------------------------------------------ step 2: prepare

    fn cal_prepare(&mut self, ui: &mut Ui, s: &DspState) {
        let busy = self.cal_busy().is_some();
        caption(ui, "REW");
        ui.horizontal(|ui| {
            let (col, text) = match &self.cal.rew_ok {
                None => (TEXT3, "checking REW…".to_string()),
                Some(Ok(t)) => (OK, t.clone()),
                Some(Err(_)) => (DANGER, "REW not reachable".to_string()),
            };
            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, col);
            ui.label(egui::RichText::new(text).color(TEXT2).size(12.5));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!busy, egui::Button::new("Check again")).clicked() {
                    self.cal_job("cal-check", None, rew::status);
                }
            });
        });
        if let Some(Err(e)) = &self.cal.rew_ok {
            ui.label(egui::RichText::new(format!("{e}\nStart REW and turn on its API: Preferences → API → Start server (address {}).", self.engine.rew.addr())).color(TEXT3).size(11.5));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Who starts the sweep").color(TEXT3).size(12.0));
            if let Some(i) = segmented(ui, &["I press Measure in REW", "The app (needs REW Pro)"], self.cal.pro as usize, 380.0, 26.0) {
                self.cal.pro = i == 1;
            }
        });
        ui.add_space(8.0);
        caption(ui, "Before measuring");
        let tips = [
            "Measurement mic on a stand at your main listening spot, ear height, pointing at the ceiling (or as its calibration file says).",
            "In REW: load the mic's calibration file, choose the soundcard input (mic) and output (to the DSP), and set the sweep to 20 Hz – 20 kHz.",
            "Turn the amplifier down before the first sound. Keep the room quiet and doors as you normally have them.",
            "What follows: step 3 measures each speaker alone with its crossover opened to choose the crossover; step 4 measures each output again with it set, for the EQ; step 7 measures once more to check. The mic stays where it is the whole time.",
        ];
        for (i, t) in tips.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("{}", i + 1)).font(mono(12.0)).color(ACCENT));
                ui.label(egui::RichText::new(*t).color(TEXT2).size(12.0));
            });
        }
        ui.add_space(8.0);
        caption(ui, "Set the level with pink noise");
        ui.label(egui::RichText::new("Play noise on one output and raise the amplifier until REW's SPL meter (or REW's “Check levels”) shows about 75 dB at the mic. Then stop it.").color(TEXT3).size(11.5));
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            for r in self.cal_roles(s) {
                let on = self.cal.noise == Some(r.out);
                let label = format!("{} Out {} {}", if on { "■" } else { "▶" }, r.out + 1, r.name);
                let b = egui::Button::new(egui::RichText::new(label).color(if on { Color32::from_rgb(0x10, 0x12, 0x15) } else { TEXT })).fill(if on { SOLO } else { BG3 });
                if ui.add(b).on_hover_text("The unit's own pink-noise generator; the other outputs are muted meanwhile").clicked() {
                    if on {
                        wizard::noise(&self.engine, None);
                        self.cal.noise = None;
                    } else {
                        wizard::noise(&self.engine, Some(r.out));
                        self.cal.noise = Some(r.out);
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------ step 3: crossover

    /// Measure output `o` alone with its crossover filters opened up (to find the crossover).
    fn cal_measure_wide(&mut self, o: usize, name: String) {
        if self.cal.pro {
            self.cal_job(&format!("cal-wide:{o}"), None, move |e| wizard::measure_wide(e, o, name));
            return;
        }
        if let Err(x) = wizard::listen_wide(&self.engine, o) {
            self.cal.msg = Some(Err(x));
            return;
        }
        self.cal_job(&format!("cal-wide:{o}"), None, move |e| match wizard::wait_new(e) {
            Ok((_, u)) => wizard::take(e, o, Some(&u)),
            Err(x) => {
                wizard::release(e);
                Err(x)
            }
        });
        self.cal.waiting = Some(format!("Now press Measure in REW (name it “{name}”) and Start"));
    }

    fn cal_crossover(&mut self, ui: &mut Ui, s: &DspState) {
        let l = self.cal_layout();
        if l.xo_hz <= 0.0 {
            caption(ui, "No crossover in this layout");
            ui.label(egui::RichText::new("Every output plays full range, so there is nothing to choose here. Continue to the measurements.").color(TEXT3).size(11.5));
            return;
        }
        let busy = self.cal_busy().is_some();
        caption(ui, "1 · Measure each speaker on its own");
        ui.label(
            egui::RichText::new(format!(
                "Its crossover filter is opened up and its EQ is off, so REW shows how far the speaker really reaches in this room. \
                 A protective high-pass stays on (kick bass 30 Hz, mains 45 Hz, tweeter never below 800 Hz) — still, keep the level moderate.{}",
                if self.cal.pro { "" } else { " Press Measure open here, then in REW press Measure and Start." }
            ))
            .color(TEXT3)
            .size(11.5),
        );
        ui.add_space(4.0);
        let wide = self.engine.cal.wide();
        let roles: Vec<Role> = self.cal_roles(s).into_iter().filter(|r| r.kind != Kind::Full).collect();
        let next = roles.iter().find(|r| wide[r.out].is_none()).map(|r| r.out);
        for r in &roles {
            let o = r.out;
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                let (rr, _) = ui.allocate_exact_size(Vec2::new(10.0, 16.0), Sense::hover());
                ui.painter().circle_filled(rr.center(), 4.0, OUT_COLORS[o]);
                ui.label(egui::RichText::new(format!("Out {} · {}", o + 1, r.name)).color(TEXT).size(12.5));
                ui.label(egui::RichText::new(r.kind.word()).color(TEXT3).size(11.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let done = wide[o].is_some();
                    let label = if done { "Again" } else { "Measure open" };
                    let btn = if next == Some(o) {
                        egui::Button::new(egui::RichText::new(label).font(semibold(12.0)).color(Color32::from_rgb(0x0e, 0x10, 0x13))).fill(ACCENT)
                    } else {
                        egui::Button::new(label)
                    };
                    if ui.add_enabled(!busy && self.cal.noise.is_none(), btn).clicked() {
                        self.cal_measure_wide(o, format!("{} open", r.name));
                    }
                    let (t, c) = match &wide[o] {
                        Some((title, _)) => (format!("“{title}” ✓"), OK),
                        None => ("not measured".to_string(), TEXT3),
                    };
                    ui.label(egui::RichText::new(t).color(c).size(12.0));
                });
            });
        }
        ui.add_space(4.0);
        let all = roles.iter().all(|r| wide[r.out].is_some());
        let b = egui::Button::new(egui::RichText::new("Show and suggest").font(semibold(12.5)).color(Color32::from_rgb(0x0e, 0x10, 0x13))).fill(ACCENT);
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy && all, b).on_disabled_hover_text("Measure every speaker open first").clicked() {
                self.cal_job("cal-xo", None, |e| wizard::find_crossovers(e, false));
            }
            ui.label(egui::RichText::new("Reads the measurements from REW, draws them and finds where neighbouring speakers overlap.").color(TEXT3).size(11.0));
        });
        if let Some(v) = self.cal.xo_res.clone() {
            ui.add_space(6.0);
            cal_curves(ui, &v, self.cal.xo, if l.xo2_hz > 0.0 { self.cal.xo2 } else { 0.0 });
            ui.add_space(4.0);
            for c in v["crossovers"].as_array().cloned().unwrap_or_default() {
                let side = |k: &str, key: &str| -> Vec<String> {
                    c[k].as_array().cloned().unwrap_or_default().iter().map(|r| format!("{} {} {}", r["name"].as_str().unwrap_or(""), if key.starts_with("fades_out") { "fades out above" } else { "fades in from" }, wizard::hz(r[key].as_f64().unwrap_or(0.0) as f32))).collect()
                };
                let mut facts = side("lower", "fades_out_above_hz");
                facts.extend(side("upper", "fades_in_from_hz"));
                let gap = c["overlap_octaves"].as_f64().unwrap_or(0.0) < 0.0;
                ui.label(egui::RichText::new(format!("{} → suggested {}", c["between"].as_str().unwrap_or(""), wizard::hz(c["suggested_hz"].as_f64().unwrap_or(0.0) as f32))).color(TEXT).size(12.5).strong());
                ui.label(egui::RichText::new(facts.join(" · ")).color(TEXT2).size(11.5));
                ui.label(egui::RichText::new(c["advice"].as_str().unwrap_or("")).color(if gap { WARN } else { TEXT3 }).size(11.5));
                ui.add_space(2.0);
            }
        }
        ui.add_space(6.0);
        caption(ui, if self.cal.xo_res.is_some() { "2 · Adjust if you like, then apply" } else { "2 · Or set it by hand" });
        self.cal_xo_sliders(ui, l);
        let now = self.engine.cal.setup();
        let (cur, cur2) = now.as_ref().map(|x| (x.xo, x.xo2)).unwrap_or((0.0, 0.0));
        let same = (wizard::hz(cur) == wizard::hz(self.cal.xo)) && (l.xo2_hz <= 0.0 || wizard::hz(cur2) == wizard::hz(self.cal.xo2));
        ui.horizontal(|ui| {
            let label = if l.xo2_hz > 0.0 { format!("Apply {} and {}", wizard::hz(self.cal.xo2), wizard::hz(self.cal.xo)) } else { format!("Apply {}", wizard::hz(self.cal.xo)) };
            if ui.add_enabled(!busy && !same, egui::Button::new(egui::RichText::new(label).strong())).clicked() {
                let (x, x2) = (self.cal.xo, if l.xo2_hz > 0.0 { Some(self.cal.xo2) } else { None });
                let before = self.engine.snapshot();
                match wizard::set_crossovers(&self.engine, Some(x), x2) {
                    Ok(_) => {
                        self.history.record(&before, "calibrate-crossover", self.now);
                        self.history.break_group();
                        if let Some(x) = self.engine.cal.setup() {
                            self.cal.xo = x.xo;
                            if x.xo2 > 0.0 {
                                self.cal.xo2 = x.xo2;
                            }
                        }
                        self.cal.before = Default::default();
                        self.cal.after = Default::default();
                        self.cal.eq_res = Default::default();
                        self.cal.pol.clear();
                        self.cal.balance = None;
                        self.toast("Crossover applied — next, measure each output for the EQ");
                    }
                    Err(e) => self.cal.msg = Some(Err(e)),
                }
            }
            let t = if l.xo2_hz > 0.0 { format!("set now: {} and {}", wizard::hz(cur2), wizard::hz(cur)) } else { format!("set now: {}", wizard::hz(cur)) };
            ui.label(egui::RichText::new(if same { format!("{t} ✓") } else { t }).color(if same { OK } else { TEXT3 }).size(11.5));
        });
    }

    // ------------------------------------------------------------ step 4: measure

    /// Start measuring output `o` (EQ off for the first measurement, on for the check).
    fn cal_measure_one(&mut self, o: usize, name: String, eq_off: bool) {
        let tag = if eq_off { "cal-measure" } else { "cal-verify" };
        if self.cal.pro {
            self.cal_job(&format!("{tag}:{o}"), None, move |e| rew::measure(e, Some(o), Some(name), true, eq_off));
        } else {
            wizard::listen(&self.engine, &[o], eq_off, &[]);
            self.cal_job(&format!("{tag}:{o}"), None, move |e| match wizard::wait_new(e) {
                Ok((_, u)) => wizard::take(e, o, Some(&u)),
                Err(x) => {
                    wizard::release(e);
                    Err(x)
                }
            });
            self.cal.waiting = Some(format!("Now press Measure in REW (name it “{name}”) and Start"));
        }
    }

    fn cal_rows(&mut self, ui: &mut Ui, s: &DspState, verify: bool) {
        let busy = self.cal_busy().is_some();
        let sums = self.cal_summaries();
        let roles = self.cal_roles(s);
        let next = roles.iter().find(|r| if verify { self.cal.after[r.out].is_none() } else { sums[r.out].is_none() }).map(|r| r.out);
        for r in &roles {
            let o = r.out;
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                let (rr, _) = ui.allocate_exact_size(Vec2::new(10.0, 16.0), Sense::hover());
                ui.painter().circle_filled(rr.center(), 4.0, OUT_COLORS[o]);
                ui.label(egui::RichText::new(format!("Out {} · {}", o + 1, r.name)).color(TEXT).size(12.5));
                ui.label(egui::RichText::new(r.kind.word()).color(TEXT3).size(11.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let done = if verify { self.cal.after[o].is_some() } else { sums[o].is_some() };
                    let primary = next == Some(o);
                    let label = if done { "Again" } else if verify { "Measure with EQ" } else { "Measure" };
                    let btn = if primary {
                        egui::Button::new(egui::RichText::new(label).font(semibold(12.0)).color(Color32::from_rgb(0x0e, 0x10, 0x13))).fill(ACCENT)
                    } else {
                        egui::Button::new(label)
                    };
                    if ui.add_enabled(!busy && self.cal.noise.is_none(), btn).clicked() {
                        let name = if verify { format!("{} check", r.name) } else { r.name.clone() };
                        self.cal_measure_one(o, name, !verify);
                    }
                    let text = if verify {
                        match (self.cal.before[o].or_else(|| sums[o].as_ref().and_then(|v| v.pointer("/measured_deviation/max_db")).and_then(|x| x.as_f64())), self.cal.after[o]) {
                            (b, Some(a)) => format!("{} → {} from flat", fmt_dev(b), fmt_dev(Some(a))),
                            _ => "not checked yet".into(),
                        }
                    } else {
                        match &sums[o] {
                            Some(v) => format!("“{}” · {} from flat", v["title"].as_str().unwrap_or(""), fmt_dev(v.pointer("/measured_deviation/max_db").and_then(|x| x.as_f64()))),
                            None => "not measured".into(),
                        }
                    };
                    ui.label(egui::RichText::new(text).color(if done { OK } else { TEXT3 }).size(12.0));
                });
            });
        }
    }

    fn cal_measure(&mut self, ui: &mut Ui, s: &DspState) {
        caption(ui, "Measure each output on its own, EQ off");
        ui.label(
            egui::RichText::new(if self.cal.pro {
                "Each sweep mutes the other outputs and turns this output's EQ off, then puts them back. The curve appears on the output's EQ graph."
            } else {
                "Press Measure here: the other outputs are muted and this output's EQ is turned off. Then press Measure in REW and Start. The app notices the new measurement, takes it and puts everything back."
            })
            .color(TEXT3)
            .size(11.5),
        );
        ui.add_space(6.0);
        self.cal_rows(ui, s, false);
        if self.cal.pro {
            ui.add_space(4.0);
            let outs: Vec<(usize, String)> = self.cal_roles(s).iter().map(|r| (r.out, r.name.clone())).collect();
            if ui.add_enabled(self.cal_busy().is_none(), egui::Button::new("Measure all one after another")).clicked() {
                self.cal_job("cal-measure-all", None, move |e| {
                    let mut v = Vec::new();
                    for (o, n) in outs {
                        v.push(rew::measure(e, Some(o), Some(n), true, true)?);
                    }
                    Ok(json!({"results": v}))
                });
            }
        }
    }

    // ------------------------------------------------------------ step 5: correct

    fn cal_correct(&mut self, ui: &mut Ui, s: &DspState) {
        let busy = self.cal_busy().is_some();
        let sums = self.cal_summaries();
        caption(ui, "Let REW calculate the EQ for every output");
        ui.label(egui::RichText::new("Flat target at each output's own level, inside its crossover range, with this DSP's 7 bands. Peaks are cut; dips are filled only a little, because room dips rarely fill up.").color(TEXT3).size(11.5));
        ui.add_space(4.0);
        field_row(ui, "Max boost", |ui| {
            ui.add(egui::Slider::new(&mut self.cal.max_boost, 0.0..=6.0).suffix(" dB").max_decimals(0).step_by(1.0));
        });
        ui.add_space(4.0);
        let roles = self.cal_roles(s);
        for r in &roles {
            let o = r.out;
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                let (rr, _) = ui.allocate_exact_size(Vec2::new(10.0, 16.0), Sense::hover());
                ui.painter().circle_filled(rr.center(), 4.0, OUT_COLORS[o]);
                ui.label(egui::RichText::new(format!("Out {} · {}", o + 1, r.name)).color(TEXT).size(12.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Paste filters…").on_hover_text("No REW API? Paste REW's exported filter text for this output").clicked() {
                        self.sel = Sel::Out(o);
                        self.rew.tab = 1;
                        self.rew_open = true;
                    }
                    let (t, c) = match (&self.cal.eq_res[o], &sums[o]) {
                        (Some(t), _) => (t.clone(), OK),
                        (None, Some(_)) => ("measured · EQ not calculated yet".to_string(), TEXT3),
                        (None, None) => ("not measured — go back one step".to_string(), WARN),
                    };
                    ui.label(egui::RichText::new(t).color(c).size(12.0));
                });
            });
        }
        ui.add_space(6.0);
        let todo: Vec<usize> = roles.iter().map(|r| r.out).filter(|o| sums[*o].is_some()).collect();
        let b = egui::Button::new(egui::RichText::new("Calculate in REW and apply to all").font(semibold(12.5)).color(Color32::from_rgb(0x0e, 0x10, 0x13))).fill(ACCENT);
        if ui.add_enabled(!busy && !todo.is_empty(), b).clicked() {
            let opt = AutoEq { max_boost_db: self.cal.max_boost, ..AutoEq::default() };
            self.cal_job("cal-eq", Some(s.clone()), move |e| {
                let mut v = Vec::new();
                for o in todo {
                    let c = e.rew.curve(o).ok_or("an output has no measurement")?;
                    match rew::auto_eq(e, o, Some(&c.uuid), opt.clone()) {
                        Ok(r) => v.push(r),
                        Err(x) if x.contains("nothing to correct") => v.push(json!({"output": o + 1, "flat": true})),
                        Err(x) => return Err(format!("Out {}: {x}", o + 1)),
                    }
                }
                Ok(json!({"results": v}))
            });
        }
        ui.label(egui::RichText::new("The white curve on each EQ graph shows the predicted result. Undo brings the previous EQ back.").color(TEXT3).size(11.0));
    }

    // ------------------------------------------------------------ step 6: balance

    fn cal_balance(&mut self, ui: &mut Ui, s: &DspState) {
        let busy = self.cal_busy().is_some();
        let roles = self.cal_roles(s);
        let has_sub = roles.iter().any(|r| r.kind == Kind::Sub);
        caption(ui, "Match the levels");
        ui.label(egui::RichText::new("From the measurements: louder outputs are turned down to the quietest one, never up.").color(TEXT3).size(11.5));
        if has_sub {
            field_row(ui, "Sub level", |ui| {
                ui.add(egui::Slider::new(&mut self.cal.sub_boost, 0.0..=6.0).suffix(" dB above the mains").max_decimals(1).step_by(0.5));
            });
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(egui::RichText::new("Match levels").strong())).clicked() {
                let before = self.engine.snapshot();
                self.cal.balance = Some(match wizard::balance(&self.engine, Some(self.cal_layout().id), self.cal.sub_boost) {
                    Ok(v) => {
                        self.history.record(&before, "calibrate-levels", self.now);
                        self.history.break_group();
                        Ok(v["outputs"].as_array().cloned().unwrap_or_default().iter().map(|x| format!("Out {} {}: {:+.1} dB", x["output"], x["name"].as_str().unwrap_or(""), x["gain_db"].as_f64().unwrap_or(0.0))).collect())
                    }
                    Err(e) => Err(e),
                });
            }
            match &self.cal.balance {
                Some(Ok(v)) => {
                    ui.label(egui::RichText::new(v.join("   ")).color(OK).size(12.0));
                }
                Some(Err(e)) => {
                    ui.label(egui::RichText::new(e).color(DANGER).size(12.0));
                }
                None => {}
            }
        });
        let (_, pxo, pxo2) = wizard::pick(&self.engine, Some(self.cal_layout().id)).unwrap_or((self.cal_layout(), self.cal.xo, self.cal.xo2));
        let pairs = wizard::polarity_pairs(self.cal_layout(), s, pxo, pxo2);
        if pairs.is_empty() {
            return;
        }
        ui.add_space(10.0);
        hairline(ui);
        ui.add_space(6.0);
        caption(ui, "Polarity at the crossover");
        ui.label(
            egui::RichText::new(if self.cal.pro {
                "REW measures each pair playing together twice, as set and with the second part's polarity flipped, and the louder result around the crossover is kept."
            } else {
                "Measure each pair playing together twice: press a button below, then Measure in REW. The louder result around the crossover is kept."
            })
            .color(TEXT3)
            .size(11.5),
        );
        if self.cal.pol.len() < pairs.len() {
            self.cal.pol.resize(pairs.len(), (None, None, None));
        }
        if self.cal.pro {
            if ui.add_enabled(!busy, egui::Button::new("Check polarity (two sweeps per pair)")).clicked() {
                self.cal_job("cal-pol", Some(s.clone()), |e| wizard::polarity(e, None, 0, None));
            }
        }
        for (i, p) in pairs.iter().enumerate() {
            let (keep, flip, label) = (&p.keep, &p.flip, &p.label);
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.label(egui::RichText::new(label).color(TEXT).size(12.5));
                ui.label(egui::RichText::new(format!("at {}", wizard::hz(p.xo))).color(TEXT3).size(11.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.cal.pro {
                        let play: Vec<usize> = keep.iter().chain(flip.iter()).copied().collect();
                        let has_b = self.cal.pol[i].1.is_some();
                        if ui.add_enabled(!busy && self.cal.pol[i].0.is_some(), egui::Button::new(if has_b { "2 · Flipped ✓" } else { "2 · Flipped" })).clicked() {
                            wizard::listen(&self.engine, &play, false, &flip);
                            self.cal_job(&format!("cal-pb:{i}"), None, |e| {
                                let r = wizard::wait_new(e);
                                wizard::release(e);
                                r.map(|(t, u)| json!({"title": t, "uuid": u}))
                            });
                            self.cal.waiting = Some(format!("Now press Measure in REW (name it “{label} flipped”) and Start"));
                        }
                        let has_a = self.cal.pol[i].0.is_some();
                        if ui.add_enabled(!busy, egui::Button::new(if has_a { "1 · As set ✓" } else { "1 · As set" })).clicked() {
                            self.cal.pol[i] = (None, None, None);
                            wizard::listen(&self.engine, &play, false, &[]);
                            self.cal_job(&format!("cal-pa:{i}"), None, |e| {
                                let r = wizard::wait_new(e);
                                wizard::release(e);
                                r.map(|(t, u)| json!({"title": t, "uuid": u}))
                            });
                            self.cal.waiting = Some(format!("Now press Measure in REW (name it “{label}”) and Start"));
                        }
                    }
                    if let Some(t) = &self.cal.pol[i].2 {
                        ui.label(egui::RichText::new(t).color(OK).size(12.0));
                    }
                });
            });
        }
        let subs: Vec<String> = roles.iter().filter(|r| r.kind == Kind::Sub).map(|r| format!("Out {}", r.out + 1)).collect();
        if !subs.is_empty() {
            ui.label(egui::RichText::new(format!("Fine-tuning by ear: a few ms of delay on {} can tighten the bass further (Channel page → Delay).", subs.join(" / "))).color(TEXT3).size(11.0));
        }
    }

    // ------------------------------------------------------------ step 7: check

    fn cal_check(&mut self, ui: &mut Ui, s: &DspState) {
        caption(ui, "Measure again with the new EQ");
        ui.label(egui::RichText::new("Shows how far each output is from flat now. Small dips that stay are normal: the EQ does not boost them much on purpose.").color(TEXT3).size(11.5));
        ui.add_space(6.0);
        self.cal_rows(ui, s, true);
    }

    // ------------------------------------------------------------ step 8: save

    fn cal_save(&mut self, ui: &mut Ui, s: &DspState) {
        let names = self.engine.shared.lock().unwrap().preset_names.clone();
        let online = self.engine.link.is_online();
        caption(ui, "Save as a preset");
        if self.cal.name.is_empty() {
            self.cal.name = format!("Room {}", self.cal_layout().id);
        }
        field_row(ui, "Name", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.cal.name).char_limit(14).desired_width(FIELD_W + 60.0));
        });
        field_row(ui, "Slot", |ui| {
            let label = |i: usize| {
                let n = names.get(i).map(|n| n.trim()).unwrap_or("");
                format!("P{:02}  {}", i + 1, if n.is_empty() { "(empty)" } else { n })
            };
            egui::ComboBox::from_id_salt("calslot").width(FIELD_W + 60.0).selected_text(label(self.cal.slot)).show_ui(ui, |ui| {
                for i in 0..crate::model::PRESETS {
                    ui.selectable_value(&mut self.cal.slot, i, label(i));
                }
            });
            if names.get(self.cal.slot).is_some_and(|n| !n.trim().is_empty()) {
                ui.label(egui::RichText::new("will be replaced").color(WARN).size(11.5));
            }
        });
        if !online {
            ui.label(egui::RichText::new("The unit is not connected: the result is kept as a session on this computer; store it in a preset later.").color(WARN).size(11.5));
        }
        ui.add_space(4.0);
        let b = egui::Button::new(egui::RichText::new(if online { "Save preset" } else { "Save session" }).font(semibold(12.5)).color(Color32::from_rgb(0x0e, 0x10, 0x13))).fill(ACCENT);
        if ui.add_enabled(self.cal_busy().is_none(), b).clicked() {
            self.cal.saved = Some(wizard::save(&self.engine, self.cal.slot, &self.cal.name).map(|v| v["note"].as_str().unwrap_or("").to_string()));
            if let Some(Ok(t)) = &self.cal.saved {
                let t = t.clone();
                self.toast(format!("Calibration saved — {t}"));
            }
        }
        match &self.cal.saved {
            Some(Ok(t)) => {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!("Done: “{}” {t}. A session with the same name is on this computer too.", self.cal.name)).color(OK).size(12.5));
            }
            Some(Err(e)) => {
                ui.label(egui::RichText::new(e).color(DANGER).size(12.0));
            }
            None => {}
        }
        ui.add_space(8.0);
        caption(ui, "Summary");
        for r in self.cal_roles(s) {
            let o = r.out;
            let x = &s.outputs[o];
            ui.label(
                egui::RichText::new(format!(
                    "Out {} {} · level {:+.1} dB{} · {} EQ band{} in use{}",
                    o + 1,
                    r.name,
                    x.gain_db,
                    if x.phase_invert { " · polarity inverted" } else { "" },
                    x.peq.iter().filter(|b| b.gain_db.abs() > 0.05).count(),
                    if x.peq.iter().filter(|b| b.gain_db.abs() > 0.05).count() == 1 { "" } else { "s" },
                    match (self.cal.before[o], self.cal.after[o]) {
                        (Some(b), Some(a)) => format!(" · {} → {}", fmt_dev(Some(b)), fmt_dev(Some(a))),
                        _ => String::new(),
                    }
                ))
                .color(TEXT2)
                .size(12.0),
            );
        }
    }
}

/// The open-filter measurements returned by `find_crossovers`, on a log frequency axis, with
/// the crossover(s) chosen right now as dashed lines.
fn cal_curves(ui: &mut Ui, v: &Value, xo: f32, xo2: f32) {
    let curves = v["curves"].as_array().cloned().unwrap_or_default();
    if curves.is_empty() {
        return;
    }
    let (r, _) = ui.allocate_exact_size(Vec2::new(W, 170.0), Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, CornerRadius::same(6), BG1);
    let plot = Rect::from_min_max(r.min + Vec2::new(34.0, 8.0), r.max - Vec2::new(10.0, 18.0));
    let nums = |c: &Value, k: &str| -> Vec<f32> { c[k].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default() };
    let top = curves.iter().flat_map(|c| nums(c, "db")).fold(f32::MIN, f32::max);
    let (hi, lo) = ((top / 5.0).ceil() * 5.0 + 3.0, (top / 5.0).ceil() * 5.0 - 37.0);
    let fx = |f: f32| plot.left() + plot.width() * ((f.max(20.0).ln() - 20f32.ln()) / (20000f32.ln() - 20f32.ln()));
    let fy = |d: f32| plot.top() + plot.height() * ((hi - d) / (hi - lo)).clamp(0.0, 1.0);
    for f in [20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0] {
        let x = fx(f);
        p.vline(x, plot.y_range(), Stroke::new(1.0_f32, LINE));
        p.text(Pos2::new(x, r.bottom() - 9.0), Align2::CENTER_CENTER, wizard::hz(f).replace(" Hz", "").replace(" kHz", "k"), regular(10.0), TEXT3);
    }
    let mut d = hi - 3.0;
    while d >= lo {
        let y = fy(d);
        p.hline(plot.x_range(), y, Stroke::new(1.0_f32, LINE));
        p.text(Pos2::new(plot.left() - 4.0, y), Align2::RIGHT_CENTER, format!("{d:.0}"), regular(10.0), TEXT3);
        d -= 10.0;
    }
    for x in [xo, xo2].into_iter().filter(|x| *x > 0.0) {
        let px = fx(x);
        let mut y = plot.top();
        while y < plot.bottom() {
            p.vline(px, y..=(y + 4.0).min(plot.bottom()), Stroke::new(1.0_f32, ACCENT));
            y += 8.0;
        }
        p.text(Pos2::new(px + 4.0, plot.top() + 6.0), Align2::LEFT_CENTER, wizard::hz(x), semibold(10.5), ACCENT);
    }
    for (i, c) in curves.iter().enumerate() {
        let o = c["output"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
        let (fs, ds) = (nums(c, "freqs"), nums(c, "db"));
        let pts: Vec<Pos2> = fs.iter().zip(&ds).map(|(f, d)| Pos2::new(fx(*f), fy(*d))).collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.6_f32, OUT_COLORS[o.min(OUTPUTS - 1)])));
        p.text(Pos2::new(plot.right() - 4.0, plot.top() + 8.0 + 13.0 * i as f32), Align2::RIGHT_CENTER, c["name"].as_str().unwrap_or(""), regular(10.5), OUT_COLORS[o.min(OUTPUTS - 1)]);
    }
}

/// Made-up crossover result (a sub and two mains) for the screenshot view.
pub fn sample_xo() -> Value {
    let curve = |o: usize, name: &str, f: &dyn Fn(f32) -> f32| {
        let fs: Vec<f32> = (0..120).map(|i| 15.0 * 2f32.powf(i as f32 / 12.0)).filter(|f| *f <= 22000.0).collect();
        let ds: Vec<f32> = fs.iter().map(|x| (f(*x) * 10.0).round() / 10.0).collect();
        json!({"output": o, "name": name, "freqs": fs, "db": ds})
    };
    let ripple = |x: f32, k: f32| 2.5 * (x.ln() * k).sin();
    let sub = move |x: f32| 88.0 - 24.0 * (x / 110.0).log2().max(0.0) - 12.0 * (25.0 / x).log2().max(0.0) + ripple(x, 3.1);
    let main = move |x: f32| 84.0 - 24.0 * (65.0 / x).log2().max(0.0) - 3.0 * (x / 12000.0).log2().max(0.0) + ripple(x, 2.3);
    let main2 = move |x: f32| main(x * 1.08) - 0.8;
    json!({"crossover_hz": 90.0, "crossover_low_hz": 0.0,
        "curves": [curve(1, "Left", &main), curve(2, "Right", &main2), curve(3, "Sub", &sub)],
        "crossovers": [{"between": "sub and main", "lower": [{"name": "Sub", "fades_out_above_hz": 142.0}], "upper": [{"name": "Left", "fades_in_from_hz": 62.0}, {"name": "Right", "fades_in_from_hz": 58.0}],
            "overlap_octaves": 1.2, "suggested_hz": 90.0, "advice": "they overlap by 1.2 octaves: 90 Hz sits safely inside both."}]})
}
