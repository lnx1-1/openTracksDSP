//! Dynamics editors: output compressor/limiter and input gate. A transfer curve you drag
//! (knee = threshold, upper end = ratio) next to a 10-second level history whose threshold
//! line can also be dragged.

use super::meters::fmt_level;
use super::theme::*;
use super::App;
use crate::model::DspState;
use crate::protocol::RATIOS;
use egui::{Align2, Color32, CornerRadius, CursorIcon, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

const LO: f32 = -60.0;
const HI: f32 = 20.0;
const H_TOP: f32 = 15.0;

pub fn ratio_label(i: u8) -> String {
    let r = RATIOS[i as usize];
    if i == 0 {
        "1:1 (off)".into()
    } else if r.is_infinite() {
        "∞:1 (limiter)".into()
    } else {
        format!("{}:1", (r * 10.0).round() / 10.0)
    }
}

fn comp_out(x: f32, t: f32, ratio_idx: u8, knee: f32) -> f32 {
    let r = RATIOS[ratio_idx as usize].min(1e6);
    if ratio_idx == 0 {
        return x;
    }
    if knee <= 0.0 || x < t - knee / 2.0 {
        if x <= t {
            x
        } else {
            t + (x - t) / r
        }
    } else if x > t + knee / 2.0 {
        t + (x - t) / r
    } else {
        x + (1.0 / r - 1.0) * (x - t + knee / 2.0).powi(2) / (2.0 * knee)
    }
}

fn gate_out(x: f32, t: f32) -> f32 {
    if t <= -89.5 || x >= t {
        x
    } else {
        t + (x - t) * 6.0
    }
}

struct Sq {
    r: Rect,
}
impl Sq {
    fn x(&self, db: f32) -> f32 {
        self.r.left() + (db - LO) / (HI - LO) * self.r.width()
    }
    fn y(&self, db: f32) -> f32 {
        self.r.bottom() - (db - LO) / (HI - LO) * self.r.height()
    }
    fn dbx(&self, x: f32) -> f32 {
        LO + (x - self.r.left()) / self.r.width() * (HI - LO)
    }
    fn dby(&self, y: f32) -> f32 {
        LO + (self.r.bottom() - y) / self.r.height() * (HI - LO)
    }
}

fn transfer_frame(p: &Painter, frame: Rect) -> Sq {
    p.rect(frame, CornerRadius::same(8), BG0, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
    let side = (frame.width() - 52.0).min(frame.height() - 44.0);
    let r = Rect::from_min_size(Pos2::new(frame.left() + 38.0, frame.top() + 14.0), Vec2::splat(side));
    let sq = Sq { r };
    let mut d = LO;
    while d <= HI + 0.1 {
        let strong = d.abs() < 0.1;
        let c = if strong { Color32::from_rgb(0x3c, 0x42, 0x4c) } else { Color32::from_rgb(0x1c, 0x1f, 0x25) };
        p.vline(sq.x(d).round() + 0.5, r.y_range(), Stroke::new(1.0_f32, c));
        p.hline(r.x_range(), sq.y(d).round() + 0.5, Stroke::new(1.0_f32, c));
        p.text(Pos2::new(r.left() - 6.0, sq.y(d)), Align2::RIGHT_CENTER, fmt_signed(d, 0), mono(10.0), TEXT4);
        p.text(Pos2::new(sq.x(d), r.bottom() + 11.0), Align2::CENTER_CENTER, fmt_signed(d, 0), mono(10.0), TEXT4);
        d += 10.0;
    }
    p.text(Pos2::new(r.right(), r.bottom() + 24.0), Align2::RIGHT_CENTER, "in →", regular(10.5), TEXT4);
    p.text(Pos2::new(r.left() + 6.0, r.top() + 10.0), Align2::LEFT_CENTER, "out", regular(10.5), TEXT4);
    // unity diagonal
    p.extend(egui::Shape::dashed_line(&[Pos2::new(sq.x(LO), sq.y(LO)), Pos2::new(sq.x(HI), sq.y(HI))], Stroke::new(1.0_f32, TEXT4), 3.0, 4.0));
    sq
}

impl App {
    pub(super) fn comp_page(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let full = ui.max_rect();
        let insp_w = 304.0;
        let left = Rect::from_min_max(full.min, Pos2::new(full.right() - insp_w - 14.0, full.bottom()));
        let insp = Rect::from_min_max(Pos2::new(left.right() + 14.0, full.top()), full.max);
        let side = (left.height()).min(left.width() * 0.46);
        let tf = Rect::from_min_size(left.min, Vec2::new(side, left.height()));
        let hf = Rect::from_min_max(Pos2::new(tf.right() + 14.0, left.top()), left.max);
        let color = OUT_COLORS[o];
        let ch = 4 + o;

        // ---- transfer curve
        let pnt = ui.painter().clone();
        let sq = transfer_frame(&pnt, tf);
        let c = s.outputs[o].comp.clone();
        let on = c.ratio > 0;
        let pts: Vec<Pos2> = (0..=160).map(|i| LO + (HI - LO) * i as f32 / 160.0).map(|x| Pos2::new(sq.x(x), sq.y(comp_out(x, c.threshold_db, c.ratio, c.knee_db as f32)))).collect();
        pnt.add(egui::Shape::line(pts, Stroke::new(2.2_f32, if on { color } else { TEXT3 })));
        let knee = Pos2::new(sq.x(c.threshold_db.max(LO)), sq.y(comp_out(c.threshold_db.max(LO), c.threshold_db, c.ratio, c.knee_db as f32)));
        let end = Pos2::new(sq.x(HI), sq.y(comp_out(HI, c.threshold_db, c.ratio, c.knee_db as f32)));
        // live level
        let lvl = self.meters.ch[ch].disp;
        if self.meters.live && lvl > LO {
            let x = sq.x(lvl.min(HI));
            pnt.vline(x, sq.r.y_range(), Stroke::new(1.0_f32, color.gamma_multiply(0.35)));
            pnt.circle_filled(Pos2::new(x, sq.y(comp_out(lvl.min(HI), c.threshold_db, c.ratio, c.knee_db as f32))), 4.0, TEXT);
        }
        let resp = ui.interact(sq.r.expand(10.0), ui.id().with(("comp", o)), Sense::click_and_drag());
        let hov = resp.hover_pos();
        let near_knee = hov.is_some_and(|p| p.distance(knee) < 12.0);
        let near_end = hov.is_some_and(|p| p.distance(end) < 12.0);
        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
            self.drag_off = Vec2::ZERO;
            self.comp_drag = if origin.distance(end) < 12.0 { 2 } else if origin.distance(knee) < 14.0 { 1 } else { 0 };
        }
        if resp.dragged() {
            if let Some(pp) = resp.interact_pointer_pos() {
                let cm = &mut s.outputs[o].comp;
                match self.comp_drag {
                    1 => {
                        cm.threshold_db = ((sq.dbx(pp.x) + sq.dby(pp.y)) / 2.0).clamp(-90.0, 20.0);
                        if cm.ratio == 0 {
                            cm.ratio = 9;
                        }
                        self.touch(format!("thr{o}"));
                    }
                    2 => {
                        let y = sq.dby(pp.y);
                        let span = HI - cm.threshold_db;
                        let r = if y <= cm.threshold_db + 0.05 { f32::INFINITY } else { (span / (y - cm.threshold_db)).max(1.0) };
                        cm.ratio = nearest_ratio(r).max(1);
                        self.touch(format!("ratio{o}"));
                    }
                    _ => {}
                }
            }
        }
        if resp.drag_stopped() {
            self.comp_drag = 0;
        }
        if resp.double_clicked() {
            let cm = &mut s.outputs[o].comp;
            cm.ratio = if cm.ratio == 0 { 9 } else { 0 };
            self.touch("comp-toggle");
        }
        if near_knee || near_end || self.comp_drag != 0 {
            ui.ctx().set_cursor_icon(if self.comp_drag != 0 { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
        let c = s.outputs[o].comp.clone();
        let knee = Pos2::new(sq.x(c.threshold_db.max(LO)), sq.y(comp_out(c.threshold_db.max(LO), c.threshold_db, c.ratio, c.knee_db as f32)));
        let end = Pos2::new(sq.x(HI), sq.y(comp_out(HI, c.threshold_db, c.ratio, c.knee_db as f32)));
        pnt.circle(knee, if near_knee { 8.0 } else { 7.0 }, if c.ratio > 0 { color } else { BG2 }, Stroke::new(1.5_f32, if c.ratio > 0 { TEXT } else { TEXT3 }), );
        pnt.circle(end, if near_end { 7.0 } else { 6.0 }, BG2, Stroke::new(1.5_f32, if c.ratio > 0 { color } else { TEXT4 }));
        if near_knee || self.comp_drag == 1 {
            super::eq::tag(&pnt, knee + Vec2::new(0.0, -22.0), &format!("threshold {}", fmt_db(c.threshold_db)));
        }
        if near_end || self.comp_drag == 2 {
            super::eq::tag(&pnt, end + Vec2::new(-50.0, -20.0), &format!("ratio {}", ratio_label(c.ratio)));
        }
        if c.ratio == 0 {
            pnt.text(Pos2::new(sq.r.center().x, sq.r.top() + 22.0), Align2::CENTER_CENTER, "Off — drag the knee or double-click to switch on", regular(11.5), TEXT3);
        }

        // ---- history
        let thr = s.outputs[o].comp.threshold_db;
        if let Some(t) = self.history_graph(ui, hf, ch, color, Some(thr), "threshold", self.meters.limit & (1 << o) != 0, s.outputs[o].comp.ratio > 0) {
            s.outputs[o].comp.threshold_db = t.clamp(-90.0, 20.0);
            if s.outputs[o].comp.ratio == 0 {
                s.outputs[o].comp.ratio = 9;
            }
            self.touch(format!("thr{o}"));
        }

        // ---- inspector
        pnt.rect(insp, CornerRadius::same(8), BG2, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(insp.shrink(14.0)));
        let ui = &mut ui;
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Compressor / limiter").font(semibold(15.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if flat_button(ui, "Reset", false).on_hover_text("Back to the unit's defaults: off, attack 50 ms, release 500 ms, knee 0").clicked() {
                    s.outputs[o].comp = crate::model::Compressor::default();
                    changed = true;
                }
            });
        });
        ui.add_space(4.0);
        let cm = &mut s.outputs[o].comp;
        let d = crate::model::Compressor::default();
        field_row(ui, "State", |ui| {
            if let Some(i) = segmented(ui, &["Off", "On"], (cm.ratio > 0) as usize, 120.0, 26.0) {
                cm.ratio = if i == 1 { 9 } else { 0 };
                changed = true;
            }
            let lim = self.meters.limit & (1 << o) != 0;
            let (r, _) = ui.allocate_exact_size(Vec2::new(60.0, 26.0), Sense::hover());
            ui.painter().circle_filled(Pos2::new(r.left() + 8.0, r.center().y), 4.0, if lim { WARN } else { BG4 });
            ui.painter().text(Pos2::new(r.left() + 17.0, r.center().y), Align2::LEFT_CENTER, "active", regular(11.5), if lim { WARN } else { TEXT4 });
        });
        ui.add_space(4.0);
        changed |= param_slider(ui, ("thr", o), "Threshold", &mut cm.threshold_db, -90.0, 20.0, 0.5, Scale::Linear, d.threshold_db, color, &|v| fmt_db(v));
        let mut r = cm.ratio as f32;
        if param_slider_ex(ui, ("ratio", o), "Ratio", &mut r, 0.0, (RATIOS.len() - 1) as f32, 1.0, Scale::Linear, 9.0, color, &|v| ratio_label(v.round() as u8), &ratio_input) {
            cm.ratio = r.round() as u8;
            changed = true;
        }
        let mut k = cm.knee_db as f32;
        if param_slider(ui, ("knee", o), "Knee", &mut k, 0.0, 12.0, 1.0, Scale::Linear, d.knee_db as f32, color, &|v| if v < 0.5 { "hard".into() } else { format!("{v:.0} dB") }) {
            cm.knee_db = k.round() as u8;
            changed = true;
        }
        changed |= param_slider(ui, ("att", o), "Attack", &mut cm.attack_ms, 1.0, 999.0, 1.0, Scale::Log, d.attack_ms, color, &|v| format!("{v:.0} ms"));
        changed |= param_slider(ui, ("rel", o), "Release", &mut cm.release_ms, 10.0, 3000.0, 1.0, Scale::Log, d.release_ms, color, &|v| if v >= 1000.0 { format!("{:.2} s", v / 1000.0) } else { format!("{v:.0} ms") });
        if changed {
            self.touch(format!("compinsp{o}"));
        }
        ui.add_space(8.0);
        hairline(ui);
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "The light shows when the unit reports this limiter working. Ratio steps are estimated from the original editor; the threshold is drawn on the meter scale until it is measured on the unit.",
            )
            .color(TEXT3)
            .size(11.5),
        );
    }

    pub(super) fn gate_page(&mut self, ui: &mut Ui, s: &mut DspState, i: usize) {
        let full = ui.max_rect();
        let insp_w = 304.0;
        let left = Rect::from_min_max(full.min, Pos2::new(full.right() - insp_w - 14.0, full.bottom()));
        let insp = Rect::from_min_max(Pos2::new(left.right() + 14.0, full.top()), full.max);
        let side = (left.height()).min(left.width() * 0.46);
        let tf = Rect::from_min_size(left.min, Vec2::new(side, left.height()));
        let hf = Rect::from_min_max(Pos2::new(tf.right() + 14.0, left.top()), left.max);
        let color = Color32::from_rgb(0x8f, 0xb4, 0xe8);

        let pnt = ui.painter().clone();
        let sq = transfer_frame(&pnt, tf);
        let g = s.inputs[i].gate.clone();
        let on = g.threshold_db > -89.5;
        let pts: Vec<Pos2> = (0..=200)
            .map(|k| LO + (HI - LO) * k as f32 / 200.0)
            .map(|x| Pos2::new(sq.x(x), sq.y(gate_out(x, g.threshold_db)).min(sq.r.bottom())))
            .collect();
        pnt.with_clip_rect(sq.r).add(egui::Shape::line(pts, Stroke::new(2.2_f32, if on { color } else { TEXT3 })));
        let lvl = self.meters.ch[i].disp;
        if self.meters.live && lvl > LO {
            let x = sq.x(lvl.min(HI));
            pnt.vline(x, sq.r.y_range(), Stroke::new(1.0_f32, color.gamma_multiply(0.35)));
        }
        let knee = Pos2::new(sq.x(g.threshold_db.max(LO)), sq.y(g.threshold_db.max(LO)));
        let resp = ui.interact(sq.r.expand(10.0), ui.id().with(("gate", i)), Sense::click_and_drag());
        let knee_hit = if g.threshold_db > -89.5 { knee } else { knee + Vec2::new(8.0, -8.0) };
        let near = resp.hover_pos().is_some_and(|p| p.distance(knee_hit) < 12.0);
        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
            self.comp_drag = if origin.distance(knee_hit) < 14.0 { 1 } else { 0 };
        }
        if resp.dragged() && self.comp_drag == 1 {
            if let Some(pp) = resp.interact_pointer_pos() {
                s.inputs[i].gate.threshold_db = ((sq.dbx(pp.x) + sq.dby(pp.y)) / 2.0).clamp(-90.0, 20.0);
                self.touch(format!("gate{i}"));
            }
        }
        if resp.drag_stopped() {
            self.comp_drag = 0;
        }
        if resp.double_clicked() {
            let gt = &mut s.inputs[i].gate;
            gt.threshold_db = if gt.threshold_db > -89.5 { -90.0 } else { -60.0 };
            self.touch("gate-toggle");
        }
        if near || self.comp_drag == 1 {
            ui.ctx().set_cursor_icon(if self.comp_drag == 1 { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
        let g = s.inputs[i].gate.clone();
        let knee = Pos2::new(sq.x(g.threshold_db.max(LO)), sq.y(g.threshold_db.max(LO)));
        if g.threshold_db > -89.5 {
            pnt.circle(knee, if near { 8.0 } else { 7.0 }, color, Stroke::new(1.5_f32, TEXT));
        } else {
            let k = knee + Vec2::new(8.0, -8.0);
            pnt.circle(k, if near { 6.5 } else { 5.5 }, BG2, Stroke::new(1.3_f32, TEXT3));
        }
        if near || self.comp_drag == 1 {
            super::eq::tag(&pnt, knee + Vec2::new(0.0, -22.0), &format!("threshold {}", fmt_db(g.threshold_db)));
        }
        if g.threshold_db <= -89.5 {
            pnt.text(Pos2::new(sq.r.center().x, sq.r.top() + 22.0), Align2::CENTER_CENTER, "Off — drag the point or double-click to switch on", regular(11.5), TEXT3);
        }

        let thr = s.inputs[i].gate.threshold_db;
        if let Some(t) = self.history_graph(ui, hf, i, color, Some(thr), "gate", false, thr > -89.5) {
            s.inputs[i].gate.threshold_db = t.clamp(-90.0, 20.0);
            self.touch(format!("gate{i}"));
        }

        pnt.rect(insp, CornerRadius::same(8), BG2, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(insp.shrink(14.0)));
        let ui = &mut ui;
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Noise gate").font(semibold(15.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if flat_button(ui, "Reset", false).on_hover_text("Back to the defaults: off, attack 50 ms, hold 100 ms, release 500 ms").clicked() {
                    s.inputs[i].gate = crate::model::Gate::default();
                    changed = true;
                }
            });
        });
        ui.add_space(4.0);
        let gt = &mut s.inputs[i].gate;
        let d = crate::model::Gate::default();
        field_row(ui, "State", |ui| {
            if let Some(k) = segmented(ui, &["Off", "On"], (gt.threshold_db > -89.5) as usize, 120.0, 26.0) {
                gt.threshold_db = if k == 1 { -60.0 } else { -90.0 };
                changed = true;
            }
        });
        ui.add_space(4.0);
        changed |= param_slider(ui, ("gthr", i), "Threshold", &mut gt.threshold_db, -90.0, 20.0, 0.5, Scale::Linear, d.threshold_db, color, &|v| if v <= -89.5 { "off".into() } else { fmt_db(v) });
        changed |= param_slider(ui, ("gatt", i), "Attack", &mut gt.attack_ms, 1.0, 999.0, 1.0, Scale::Log, d.attack_ms, color, &|v| format!("{v:.0} ms"));
        changed |= param_slider(ui, ("ghold", i), "Hold", &mut gt.hold_ms, 10.0, 999.0, 1.0, Scale::Log, d.hold_ms, color, &|v| format!("{v:.0} ms"));
        changed |= param_slider(ui, ("grel", i), "Release", &mut gt.release_ms, 10.0, 3000.0, 1.0, Scale::Log, d.release_ms, color, &|v| if v >= 1000.0 { format!("{:.2} s", v / 1000.0) } else { format!("{v:.0} ms") });
        if changed {
            self.touch(format!("gateinsp{i}"));
        }
        ui.add_space(8.0);
        hairline(ui);
        ui.add_space(6.0);
        ui.label(egui::RichText::new("The gate closes the input when the signal stays below the threshold — handy against hum and hiss between songs. Off at −90 dB.").color(TEXT3).size(11.5));
    }

    /// Scrolling 10-second level history with an optional draggable threshold line.
    /// Returns a new threshold when the line was dragged.
    fn history_graph(&mut self, ui: &mut Ui, frame: Rect, ch: usize, color: Color32, thr: Option<f32>, thr_label: &str, active: bool, on: bool) -> Option<f32> {
        let pnt = ui.painter().clone();
        pnt.rect(frame, CornerRadius::same(8), BG0, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let r = Rect::from_min_max(Pos2::new(frame.left() + 38.0, frame.top() + 30.0), Pos2::new(frame.right() - 14.0, frame.bottom() - 24.0));
        let y = |db: f32| r.bottom() - (db.clamp(LO, H_TOP) - LO) / (H_TOP - LO) * r.height();
        let dby = |py: f32| LO + (r.bottom() - py) / r.height() * (H_TOP - LO);
        paint_caption(&pnt, Pos2::new(frame.left() + 14.0, frame.top() + 15.0), Align2::LEFT_CENTER, "Level — last 10 seconds", TEXT3);
        let m = &self.meters.ch[ch];
        let now_txt = if self.meters.live { fmt_level(m.disp) } else { "—".into() };
        pnt.text(Pos2::new(frame.right() - 14.0, frame.top() + 15.0), Align2::RIGHT_CENTER, format!("now {now_txt}   peak {}", if self.meters.live { fmt_level(m.max) } else { "—".into() }), mono(11.0), TEXT2);
        let mut d = LO;
        while d <= H_TOP {
            let yy = y(d).round() + 0.5;
            pnt.hline(r.x_range(), yy, Stroke::new(1.0_f32, if d.abs() < 0.1 { Color32::from_rgb(0x3c, 0x42, 0x4c) } else { Color32::from_rgb(0x1c, 0x1f, 0x25) }));
            pnt.text(Pos2::new(r.left() - 6.0, yy), Align2::RIGHT_CENTER, fmt_signed(d, 0), mono(10.0), TEXT4);
            d += 10.0;
        }
        for sec in 0..=10 {
            let x = r.right() - r.width() * sec as f32 / 10.0;
            pnt.text(Pos2::new(x, r.bottom() + 11.0), Align2::CENTER_CENTER, if sec == 0 { "now".to_string() } else { format!("−{sec}s") }, mono(10.0), TEXT4);
        }
        let clip_y = y(crate::protocol::METER_CLIP_DB);
        pnt.extend(egui::Shape::dashed_line(&[Pos2::new(r.left(), clip_y), Pos2::new(r.right(), clip_y)], Stroke::new(1.0_f32, DANGER.gamma_multiply(0.5)), 4.0, 4.0));
        pnt.text(Pos2::new(r.right() - 4.0, clip_y - 8.0), Align2::RIGHT_CENTER, "clip", regular(10.0), DANGER.gamma_multiply(0.7));

        let h = &m.hist;
        let n = 200usize;
        if h.len() > 2 && self.meters.live {
            let start = h.len().saturating_sub(n);
            let pts: Vec<Pos2> = h
                .iter()
                .skip(start)
                .enumerate()
                .map(|(k, v)| Pos2::new(r.right() - (h.len() - start - 1 - k) as f32 * r.width() / (n - 1) as f32, y(*v)))
                .collect();
            super::console::fill_under(&pnt, &pts, r.bottom(), color.gamma_multiply(0.14));
            pnt.add(egui::Shape::line(pts, Stroke::new(1.4_f32, color)));
        } else {
            pnt.text(r.center(), Align2::CENTER_CENTER, "no level data", regular(12.0), TEXT4);
        }

        let mut out = None;
        if let Some(t) = thr {
            let ty = y(t);
            let line = Rect::from_min_max(Pos2::new(r.left(), ty - 6.0), Pos2::new(r.right(), ty + 6.0));
            let resp = ui.interact(line, ui.id().with(("thrline", ch)), Sense::drag());
            let hot = resp.hovered() || resp.dragged();
            if t > LO {
                pnt.hline(r.x_range(), ty, Stroke::new(if hot { 2.0_f32 } else { 1.3 }, if active { WARN } else if on { TEXT2 } else { TEXT4 }));
                let lbl = format!("{thr_label} {}", fmt_db(t));
                let g = pnt.layout_no_wrap(lbl, mono(10.5), if on { TEXT } else { TEXT3 });
                // label above the line, or below it when the line is near the top
                let above = ty - g.size().y - 8.0 > r.top() + 4.0;
                let by = if above { ty - g.size().y - 8.0 } else { ty + 6.0 };
                let br = Rect::from_min_size(Pos2::new(r.left() + 8.0, by), g.size() + Vec2::new(10.0, 4.0));
                pnt.rect_filled(br, CornerRadius::same(3), BG3);
                pnt.galley(br.min + Vec2::new(5.0, 2.0), g, TEXT);
            }
            if hot {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if resp.dragged() {
                if let Some(pp) = resp.interact_pointer_pos() {
                    out = Some(dby(pp.y));
                }
            }
        }
        out
    }
}

fn nearest_ratio(r: f32) -> u8 {
    let mut best = (f32::MAX, 0u8);
    for (k, &v) in RATIOS.iter().enumerate().skip(1) {
        let d = if v.is_infinite() { if r.is_infinite() || r > 40.0 { 0.0 } else { (40f32.ln() - r.ln()).abs() } } else if r.is_infinite() { f32::MAX / 2.0 } else { (v.ln() - r.ln()).abs() };
        if d < best.0 {
            best = (d, k as u8);
        }
    }
    best.1
}

/// A typed ratio ("4", "4:1", "inf", "off") → the nearest of the unit's ratio steps.
fn ratio_input(t: &str) -> Option<f32> {
    let l = t.trim().to_lowercase();
    if l == "off" || l.starts_with("1:1") {
        return Some(0.0);
    }
    if l.starts_with("inf") || l.starts_with('∞') || l.contains("limit") {
        return Some((RATIOS.len() - 1) as f32);
    }
    let x = parse_num(l.split(':').next().unwrap_or(""))? as f32;
    let (mut best, mut bd) = (0usize, f32::MAX);
    for (i, r) in RATIOS.iter().enumerate() {
        let d = (r.min(1000.0).ln() - x.max(1.0).ln()).abs();
        if d < bd {
            bd = d;
            best = i;
        }
    }
    Some(best as f32)
}
