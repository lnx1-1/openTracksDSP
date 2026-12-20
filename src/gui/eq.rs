//! Frequency editor: EQ bands, crossover filters and level, all dragged on the graph;
//! the inspector on the right is for fine-tuning.

use super::console::fill_under;
use super::theme::*;
use super::{group_of, App, Focus};
use crate::model::{DspState, Output, BANDS};
use crate::protocol::{self as p, EQ_TYPES, SLOPES};
use crate::response;
use egui::{Align2, Color32, CornerRadius, CursorIcon, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

pub const F_MIN: f32 = 20.0;
pub const F_MAX: f32 = 20_000.0;
const DB_TOP: f32 = 18.0;
const DB_BOT: f32 = -30.0;
const TYPE_SHORT: [&str; 7] = ["PK", "LS", "HS", "LC", "HC", "AP1", "AP2"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DragTarget {
    Band(usize),
    HighPass,
    LowPass,
    Level,
}

#[derive(Clone, Copy)]
pub struct Map {
    pub r: Rect,
    pub top: f32,
    pub bot: f32,
}

impl Map {
    pub fn x(&self, f: f32) -> f32 {
        self.r.left() + self.r.width() * (f.max(1.0) / F_MIN).ln() / (F_MAX / F_MIN).ln()
    }
    pub fn f(&self, x: f32) -> f32 {
        F_MIN * (F_MAX / F_MIN).powf(((x - self.r.left()) / self.r.width()).clamp(0.0, 1.0))
    }
    pub fn y(&self, db: f32) -> f32 {
        self.r.top() + self.r.height() * (self.top - db) / (self.top - self.bot)
    }
    pub fn db(&self, y: f32) -> f32 {
        self.top - (y - self.r.top()) / self.r.height() * (self.top - self.bot)
    }
}

pub fn curve_at(c: &[(f64, f64, f64)], f: f32) -> f32 {
    if c.is_empty() {
        return 0.0;
    }
    let n = c.len() as f32 - 1.0;
    let t = ((f / F_MIN).ln() / (F_MAX / F_MIN).ln() * n).clamp(0.0, n);
    let i = t.floor() as usize;
    let j = (i + 1).min(c.len() - 1);
    let k = t - i as f32;
    c[i].1 as f32 * (1.0 - k) + c[j].1 as f32 * k
}

pub fn parse_hz(t: &str) -> Option<f32> {
    let t = t.trim().to_ascii_lowercase().replace(',', ".");
    let t = t.trim_end_matches("hz").trim();
    let (num, mul) = if let Some(n) = t.strip_suffix('k') { (n.trim(), 1000.0) } else { (t, 1.0) };
    num.parse::<f32>().ok().map(|v| v * mul)
}

/// Acoustic sum (complex, with polarity and delay) of several outputs' predicted responses.
pub fn acoustic_sum(parts: &[(&Vec<(f64, f64, f64)>, f32)]) -> Vec<(f64, f64)> {
    let Some(first) = parts.first() else { return vec![] };
    (0..first.0.len())
        .map(|i| {
            let f = first.0[i].0;
            let (mut re, mut im) = (0.0, 0.0);
            for (c, delay_ms) in parts {
                let (_, db, deg) = c[i];
                let a = 10f64.powf(db / 20.0);
                let ph = deg.to_radians() - 2.0 * std::f64::consts::PI * f * (*delay_ms as f64) / 1000.0;
                re += a * ph.cos();
                im += a * ph.sin();
            }
            (f, 20.0 * (re * re + im * im).sqrt().max(1e-9).log10())
        })
        .collect()
}

/// Frequency grid with labels. Returns the plot mapping.
pub fn draw_freq_grid(pnt: &Painter, frame: Rect, top: f32, bot: f32, step: f32) -> Map {
    pnt.rect(frame, CornerRadius::same(8), BG0, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
    let plot = Rect::from_min_max(Pos2::new(frame.left() + 38.0, frame.top() + 10.0), Pos2::new(frame.right() - 48.0, frame.bottom() - 24.0));
    let m = Map { r: plot, top, bot };
    let mut f = 20.0f32;
    let mut decade = 10.0f32;
    while f <= 20_000.0 + 1.0 {
        let major = (f / decade - 1.0).abs() < 1e-3 && f >= 100.0;
        let x = m.x(f).round() + 0.5;
        pnt.vline(x, plot.y_range(), Stroke::new(1.0_f32, if major { LINE2 } else { Color32::from_rgb(0x1a, 0x1d, 0x22) }));
        if [20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0].iter().any(|v| (v - f).abs() < 0.5) {
            pnt.text(Pos2::new(x, plot.bottom() + 12.0), Align2::CENTER_CENTER, fmt_hz_short(f), mono(10.5), TEXT3);
        }
        if f + 1.0 >= decade * 10.0 {
            decade *= 10.0;
        }
        f += decade;
    }
    let mut db = bot;
    while db <= top + 0.01 {
        let y = m.y(db).round() + 0.5;
        let zero = db.abs() < 0.01;
        pnt.hline(plot.x_range(), y, Stroke::new(1.0_f32, if zero { Color32::from_rgb(0x3c, 0x42, 0x4c) } else { Color32::from_rgb(0x1c, 0x1f, 0x25) }));
        pnt.text(Pos2::new(plot.left() - 8.0, y), Align2::RIGHT_CENTER, fmt_signed(db, 0), mono(10.0), if zero { TEXT2 } else { TEXT4 });
        db += step;
    }
    m
}

impl App {
    pub(super) fn eq_page(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let full = ui.max_rect();
        let insp_w = 304.0;
        let graph_r = Rect::from_min_max(full.min, Pos2::new(full.right() - insp_w - 14.0, full.bottom()));
        let insp_r = Rect::from_min_max(Pos2::new(graph_r.right() + 14.0, full.top()), full.max);
        self.eq_graph(ui, s, o, graph_r);
        let pnt = ui.painter();
        if s.outputs[o].eq_bypass {
            let at = Pos2::new(graph_r.center().x, graph_r.top() + 22.0);
            let g = pnt.layout_no_wrap("EQ bypassed — the 7 bands are not active".into(), semibold(12.5), WARN);
            let r = Rect::from_center_size(at, g.size() + Vec2::new(20.0, 10.0));
            pnt.rect(r, CornerRadius::same(6), BG2, Stroke::new(1.0_f32, WARN.gamma_multiply(0.6)), StrokeKind::Inside);
            pnt.galley(r.min + Vec2::new(10.0, 5.0), g, WARN);
        }
        pnt.rect(insp_r, CornerRadius::same(8), BG2, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(insp_r.shrink(14.0)));
        self.eq_inspector(&mut child, s, o);
    }

    fn handle_pos(&self, m: &Map, out: &Output, curve: &[(f64, f64, f64)], t: DragTarget) -> Pos2 {
        match t {
            DragTarget::Band(b) => {
                let band = &out.peq[b];
                let x = m.x(band.freq_hz);
                let y = if band.kind <= 2 { m.y(band.gain_db + out.gain_db) } else { m.y(curve_at(curve, band.freq_hz)) };
                Pos2::new(x, y.clamp(m.r.top(), m.r.bottom()))
            }
            DragTarget::HighPass | DragTarget::LowPass => {
                let x = if t == DragTarget::HighPass { &out.lowcut } else { &out.highcut };
                let px = m.x(x.freq_hz);
                if x.slope == 0 {
                    Pos2::new(px, m.r.bottom() - 12.0)
                } else {
                    Pos2::new(px, m.y(curve_at(curve, x.freq_hz)).clamp(m.r.top() + 10.0, m.r.bottom() - 12.0))
                }
            }
            DragTarget::Level => Pos2::new(m.r.right() + 24.0, m.y(out.gain_db).clamp(m.r.top(), m.r.bottom())),
        }
    }

    fn hit(&self, m: &Map, out: &Output, curve: &[(f64, f64, f64)], pos: Pos2) -> Option<DragTarget> {
        let lv = self.handle_pos(m, out, curve, DragTarget::Level);
        if Rect::from_center_size(lv, Vec2::new(44.0, 22.0)).contains(pos) {
            return Some(DragTarget::Level);
        }
        let mut best: Option<(f32, DragTarget)> = None;
        let mut consider = |t: DragTarget, d: f32| {
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, t));
            }
        };
        for b in 0..BANDS {
            let d = self.handle_pos(m, out, curve, DragTarget::Band(b)).distance(pos);
            if d < 12.0 {
                consider(DragTarget::Band(b), d - if self.focus == Focus::Band(b) { 3.0 } else { 0.0 });
            }
        }
        for t in [DragTarget::HighPass, DragTarget::LowPass] {
            let c = self.handle_pos(m, out, curve, t);
            if Rect::from_center_size(c, Vec2::new(32.0, 20.0)).contains(pos) {
                consider(t, c.distance(pos) + 2.0);
            }
        }
        best.map(|b| b.1)
    }

    fn eq_graph(&mut self, ui: &mut Ui, s: &mut DspState, o: usize, frame: Rect) {
        let pnt = ui.painter().with_clip_rect(frame);
        let m = draw_freq_grid(&pnt, frame, DB_TOP, DB_BOT, 6.0);
        let out = s.outputs[o].clone();
        let color = OUT_COLORS[o];
        let curve = self.curve(o, &out);
        let plot = m.r;
        let clip = pnt.with_clip_rect(plot.expand(1.0));

        // other ways of the same speaker, and their acoustic sum
        let group = group_of(s, o);
        if self.show_others {
            for &k in &group {
                if s.outputs[k].mute {
                    continue;
                }
                let ck = self.curve(k, &s.outputs[k].clone());
                let pts: Vec<Pos2> = ck.iter().map(|c| Pos2::new(m.x(c.0 as f32), m.y(c.1 as f32))).collect();
                clip.add(egui::Shape::line(pts, Stroke::new(1.3_f32, OUT_COLORS[k].gamma_multiply(0.42))));
            }
        }
        if self.show_sum && !group.is_empty() {
            let mut members: Vec<usize> = vec![o];
            members.extend(group.iter().copied());
            members.retain(|&k| !s.outputs[k].mute);
            if members.len() > 1 {
                let curves: Vec<(Vec<(f64, f64, f64)>, f32)> = members.iter().map(|&k| (self.curve(k, &s.outputs[k].clone()), s.outputs[k].delay_ms)).collect();
                let parts: Vec<(&Vec<(f64, f64, f64)>, f32)> = curves.iter().map(|(c, d)| (c, *d)).collect();
                let sum = acoustic_sum(&parts);
                let pts: Vec<Pos2> = sum.iter().map(|c| Pos2::new(m.x(c.0 as f32), m.y(c.1 as f32).max(plot.top()))).collect();
                if let Some(last) = pts.last() {
                    clip.text(*last + Vec2::new(-4.0, -10.0), Align2::RIGHT_CENTER, "sum", regular(11.0), TEXT3);
                }
                clip.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.2_f32, Color32::from_rgb(0x9c, 0xa3, 0xad)), 5.0, 4.0));
            }
        }

        // REW measurement and the response predicted with the current EQ
        self.rew_overlay(ui, &clip, &m, s, o);

        // level baseline
        let base_y = m.y(out.gain_db);
        if out.gain_db.abs() > 0.05 {
            clip.extend(egui::Shape::dashed_line(&[Pos2::new(plot.left(), base_y), Pos2::new(plot.right(), base_y)], Stroke::new(1.0_f32, TEXT4), 3.0, 4.0));
        }

        // focused band's own contribution
        if let Focus::Band(b) = self.focus {
            let band = &out.peq[b];
            if !band.bypass && band.kind <= 2 && band.gain_db.abs() > 0.05 {
                let qs = response::band_biquads(band);
                let pts: Vec<Pos2> = curve
                    .iter()
                    .map(|c| {
                        let db: f64 = qs.iter().map(|q| 20.0 * q.at(c.0).0.max(1e-9).log10()).sum();
                        Pos2::new(m.x(c.0 as f32), m.y(db as f32 + out.gain_db))
                    })
                    .collect();
                fill_under(&clip, &pts, base_y, color.gamma_multiply(0.16));
                clip.add(egui::Shape::line(pts, Stroke::new(1.0_f32, color.gamma_multiply(0.55))));
            }
        }

        // the curve
        let pts: Vec<Pos2> = curve.iter().map(|c| Pos2::new(m.x(c.0 as f32), m.y(c.1 as f32).min(plot.bottom() + 2.0))).collect();
        let main_col = if out.mute { TEXT3 } else { color };
        clip.add(egui::Shape::line(pts, Stroke::new(2.2_f32, main_col)));
        if out.mute {
            clip.text(Pos2::new(plot.left() + 12.0, plot.top() + 14.0), Align2::LEFT_CENTER, "MUTED", semibold(11.0), MUTE);
        }

        // ---- interaction
        let resp = ui.interact(frame, ui.id().with(("eqgraph", o)), Sense::click_and_drag());
        let hover = resp.hover_pos();
        let hovered_t = hover.and_then(|p| self.hit(&m, &out, &curve, p));
        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
            self.drag = self.hit(&m, &out, &curve, origin);
            if let Some(t) = self.drag {
                self.drag_off = self.handle_pos(&m, &out, &curve, t) - origin;
                self.focus = focus_of(t);
            }
        }
        if resp.dragged() {
            if let (Some(t), Some(pp)) = (self.drag, resp.interact_pointer_pos()) {
                let q = pp + self.drag_off;
                let os = &mut s.outputs[o];
                match t {
                    DragTarget::Band(b) => {
                        let band = &mut os.peq[b];
                        band.freq_hz = m.f(q.x).clamp(F_MIN, F_MAX);
                        if band.kind <= 2 {
                            band.gain_db = (m.db(q.y) - os.gain_db).clamp(-12.0, 12.0);
                        }
                    }
                    DragTarget::HighPass => {
                        os.lowcut.freq_hz = m.f(q.x).clamp(F_MIN, F_MAX);
                        if os.lowcut.slope == 0 {
                            os.lowcut.slope = 10;
                        }
                    }
                    DragTarget::LowPass => {
                        os.highcut.freq_hz = m.f(q.x).clamp(F_MIN, F_MAX);
                        if os.highcut.slope == 0 {
                            os.highcut.slope = 10;
                        }
                    }
                    DragTarget::Level => os.gain_db = m.db(q.y).clamp(-60.0, 12.0),
                }
                self.touch(format!("eqdrag{o}{t:?}"));
            }
        }
        if resp.drag_stopped() {
            self.drag = None;
        }
        if resp.clicked() {
            if let Some(t) = hovered_t {
                self.focus = focus_of(t);
            }
        }
        if resp.double_clicked() {
            let os = &mut s.outputs[o];
            match hovered_t {
                Some(DragTarget::Band(b)) => {
                    os.peq[b].gain_db = 0.0;
                    os.peq[b].bypass = false;
                    self.touch("flatten");
                }
                Some(DragTarget::HighPass) => {
                    os.lowcut.slope = if os.lowcut.slope == 0 { 10 } else { 0 };
                    self.touch("hp-toggle");
                }
                Some(DragTarget::LowPass) => {
                    os.highcut.slope = if os.highcut.slope == 0 { 10 } else { 0 };
                    self.touch("lp-toggle");
                }
                Some(DragTarget::Level) => {
                    os.gain_db = 0.0;
                    self.touch("level-reset");
                }
                None => {
                    if let Some(pp) = hover {
                        self.add_band_at(s, o, m.f(pp.x), m.db(pp.y));
                    }
                }
            }
        }
        if resp.secondary_clicked() {
            self.ctx_band = match hovered_t {
                Some(DragTarget::Band(b)) => b,
                _ => 99,
            };
            if let Some(DragTarget::Band(b)) = hovered_t {
                self.focus = Focus::Band(b);
            }
        }
        if resp.hovered() {
            let dy = ui.input(|i| i.raw_scroll_delta.y);
            if dy != 0.0 {
                self.wheel_acc += dy;
                let steps = (self.wheel_acc / 24.0).trunc() as i32;
                self.wheel_acc -= steps as f32 * 24.0;
                let target = hovered_t.or(match self.focus {
                    Focus::Band(b) => Some(DragTarget::Band(b)),
                    _ => None,
                });
                if steps != 0 {
                    let os = &mut s.outputs[o];
                    match target {
                        Some(DragTarget::Band(b)) => {
                            let i = p::q_to_idx(os.peq[b].q) as i32 + steps;
                            os.peq[b].q = p::q_from_idx(i.clamp(0, p::q_max_idx(os.peq[b].kind) as i32) as u8);
                            self.focus = Focus::Band(b);
                        }
                        Some(DragTarget::HighPass) => os.lowcut.slope = (os.lowcut.slope as i32 + steps).clamp(1, 10) as u8,
                        Some(DragTarget::LowPass) => os.highcut.slope = (os.highcut.slope as i32 + steps).clamp(1, 10) as u8,
                        Some(DragTarget::Level) => os.gain_db = (os.gain_db + steps as f32 * 0.1).clamp(-60.0, 12.0),
                        None => {}
                    }
                    self.touch(format!("wheel{o}{target:?}"));
                }
            }
        }
        if self.drag.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if hovered_t.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        resp.context_menu(|ui| self.eq_context_menu(ui, s, o));

        // ---- handles (drawn after edits so they follow the pointer this frame)
        let out = s.outputs[o].clone();
        let curve = self.curve(o, &out);
        let fp = ui.painter().with_clip_rect(frame);
        for t in [DragTarget::HighPass, DragTarget::LowPass] {
            let x = if t == DragTarget::HighPass { &out.lowcut } else { &out.highcut };
            let c = self.handle_pos(&m, &out, &curve, t);
            let r = Rect::from_center_size(c, Vec2::new(30.0, 18.0));
            let focused = focus_of(t) == self.focus;
            let hot = hovered_t == Some(t) || self.drag == Some(t);
            let label = if t == DragTarget::HighPass { "HP" } else { "LP" };
            if x.slope == 0 {
                fp.rect(r, CornerRadius::same(9), BG1, Stroke::new(1.0_f32, if hot || focused { TEXT2 } else { LINE2 }), StrokeKind::Inside);
                fp.text(r.center(), Align2::CENTER_CENTER, label, semibold(10.0), if hot || focused { TEXT2 } else { TEXT4 });
            } else {
                fp.vline(c.x, (r.bottom())..=(plot.bottom()), Stroke::new(1.0_f32, color.gamma_multiply(0.25)));
                fp.rect(r, CornerRadius::same(9), if hot { BG4 } else { BG3 }, Stroke::new(if focused { 1.8_f32 } else { 1.2 }, if focused { TEXT } else { color }), StrokeKind::Inside);
                fp.text(r.center(), Align2::CENTER_CENTER, label, semibold(10.0), TEXT);
            }
        }
        for b in 0..BANDS {
            let band = &out.peq[b];
            let c = self.handle_pos(&m, &out, &curve, DragTarget::Band(b));
            let focused = self.focus == Focus::Band(b);
            let hot = hovered_t == Some(DragTarget::Band(b)) || self.drag == Some(DragTarget::Band(b));
            let active = !band.bypass && (band.gain_db.abs() > 0.05 || band.kind >= 3);
            let rad = if focused || hot { 9.5 } else if active { 8.5 } else { 7.0 };
            if band.bypass {
                fp.circle(c, rad, BG2, Stroke::new(1.2_f32, TEXT4));
                fp.text(c, Align2::CENTER_CENTER, format!("{}", b + 1), semibold(10.5), TEXT3);
            } else if active {
                fp.circle(c, rad, color, Stroke::new(if focused { 2.0_f32 } else { 0.0 }, TEXT));
                fp.text(c, Align2::CENTER_CENTER, format!("{}", b + 1), semibold(10.5), Color32::from_rgb(0x0d, 0x0f, 0x12));
            } else {
                fp.circle(c, rad, BG1, Stroke::new(if focused { 2.0_f32 } else { 1.2 }, if focused { TEXT } else { color.gamma_multiply(0.5) }));
                fp.text(c, Align2::CENTER_CENTER, format!("{}", b + 1), semibold(if focused || hot { 10.5 } else { 9.5 }), if focused { TEXT } else { color.gamma_multiply(0.8) });
            }
            if hot && self.drag.is_none() || self.drag == Some(DragTarget::Band(b)) {
                let txt = if band.kind <= 2 {
                    format!("{}  {}  Q {:.2}", fmt_hz(band.freq_hz), fmt_db(band.gain_db), band.q)
                } else {
                    format!("{}  Q {:.2}", fmt_hz(band.freq_hz), band.q)
                };
                tag(&fp, c + Vec2::new(0.0, -22.0), &txt);
            }
        }
        if let Some(t @ (DragTarget::HighPass | DragTarget::LowPass)) = self.drag.or(hovered_t) {
            let x = if t == DragTarget::HighPass { &out.lowcut } else { &out.highcut };
            let c = self.handle_pos(&m, &out, &curve, t);
            let txt = if x.slope == 0 { "off — drag to switch on".to_string() } else { format!("{}  {}", fmt_hz(x.freq_hz), SLOPES[x.slope as usize]) };
            tag(&fp, c + Vec2::new(0.0, -22.0), &txt);
        }
        // level tab
        let lc = self.handle_pos(&m, &out, &curve, DragTarget::Level);
        let lr = Rect::from_center_size(lc, Vec2::new(42.0, 20.0));
        let lhot = hovered_t == Some(DragTarget::Level) || self.drag == Some(DragTarget::Level);
        let lfocus = self.focus == Focus::Level;
        fp.rect(lr, CornerRadius::same(4), if lhot { BG4 } else { BG3 }, Stroke::new(if lfocus { 1.6_f32 } else { 1.0 }, if lfocus { TEXT } else { color.gamma_multiply(0.8) }), StrokeKind::Inside);
        fp.text(lr.center(), Align2::CENTER_CENTER, fmt_signed(out.gain_db, 1), mono(10.5), TEXT);
        fp.line(vec![Pos2::new(lr.left() - 1.0, lc.y - 4.0), Pos2::new(lr.left() - 6.0, lc.y), Pos2::new(lr.left() - 1.0, lc.y + 4.0)], Stroke::new(1.0_f32, color.gamma_multiply(0.8)));
        paint_caption(&fp, Pos2::new(lr.center().x, plot.top() + 2.0), Align2::CENTER_CENTER, "Level", TEXT4);

        // pointer readout and hints
        if let Some(pp) = hover.filter(|p| plot.contains(*p)) {
            if self.drag.is_none() {
                let f = m.f(pp.x);
                let txt = format!("{}   curve {}", fmt_hz(f), fmt_db(curve_at(&curve, f)));
                fp.text(Pos2::new(plot.left() + 10.0, plot.top() + 12.0), Align2::LEFT_CENTER, txt, mono(11.0), TEXT3);
            }
        }
        fp.text(
            Pos2::new(plot.right() - 8.0, plot.top() + 12.0),
            Align2::RIGHT_CENTER,
            "drag points  ·  wheel: Q / slope  ·  double-click: add / reset  ·  right-click: type",
            regular(11.0),
            TEXT4,
        );
    }

    fn add_band_at(&mut self, s: &mut DspState, o: usize, f: f32, db_abs: f32) {
        let os = &mut s.outputs[o];
        let free = (0..BANDS).find(|&b| {
            let x = &os.peq[b];
            x.kind == 0 && x.gain_db.abs() < 0.05 && !x.bypass && self.focus != Focus::Band(b)
        });
        let free = free.or_else(|| (0..BANDS).find(|&b| os.peq[b].kind == 0 && os.peq[b].gain_db.abs() < 0.05 && !os.peq[b].bypass));
        match free {
            Some(b) => {
                os.peq[b].freq_hz = f;
                os.peq[b].gain_db = (db_abs - os.gain_db).clamp(-12.0, 12.0);
                os.peq[b].kind = 0;
                os.peq[b].q = p::q_default(0);
                self.focus = Focus::Band(b);
                self.touch("add-band");
            }
            None => self.toast("All 7 bands are in use — flatten one first (double-click it)"),
        }
    }

    fn eq_context_menu(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let b = self.ctx_band;
        if b < BANDS {
            ui.label(egui::RichText::new(format!("Band {}", b + 1)).font(semibold(12.0)).color(TEXT3));
            for (k, name) in EQ_TYPES.iter().enumerate() {
                if ui.selectable_label(s.outputs[o].peq[b].kind == k as u8, *name).clicked() {
                    s.outputs[o].peq[b].kind = k as u8;
                    self.touch("type");
                    ui.close();
                }
            }
            ui.separator();
            let byp = s.outputs[o].peq[b].bypass;
            if ui.button(if byp { "Switch on" } else { "Bypass" }).clicked() {
                s.outputs[o].peq[b].bypass = !byp;
                self.touch("bypass");
                ui.close();
            }
            if ui.button("Flatten").clicked() {
                s.outputs[o].peq[b].gain_db = 0.0;
                self.touch("flatten");
                ui.close();
            }
        } else {
            if ui.button("Flatten all bands").clicked() {
                for band in s.outputs[o].peq.iter_mut() {
                    band.gain_db = 0.0;
                    band.bypass = false;
                }
                self.touch("flatten-all");
                ui.close();
            }
            if ui.button("Reset all bands (40 Hz … 10 kHz)").clicked() {
                s.outputs[o].peq = crate::model::default_bands();
                self.touch("eq-reset");
                ui.close();
            }
            let eb = s.outputs[o].eq_bypass;
            if ui.button(if eb { "Switch the EQ on" } else { "Bypass the whole EQ" }).clicked() {
                s.outputs[o].eq_bypass = !eb;
                self.touch("eq-bypass");
                ui.close();
            }
            if ui.button(if self.show_sum { "Hide sum" } else { "Show sum" }).clicked() {
                self.show_sum = !self.show_sum;
                ui.close();
            }
            if ui.button(if self.show_others { "Hide other ways" } else { "Show other ways" }).clicked() {
                self.show_others = !self.show_others;
                ui.close();
            }
        }
    }

    fn eq_inspector(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let r = ui.max_rect();
        let footer = Rect::from_min_max(Pos2::new(r.left(), r.bottom() - 28.0), r.max);
        let body = Rect::from_min_max(r.min, Pos2::new(r.right(), footer.top() - 10.0));
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(body));
        b.set_clip_rect(body.expand2(Vec2::new(6.0, 0.0)));
        egui::ScrollArea::vertical().id_salt(("eqinsp", o)).auto_shrink([false, false]).show(&mut b, |ui| self.eq_inspector_body(ui, s, o));
        ui.painter().hline(r.x_range(), footer.top() - 5.0, Stroke::new(1.0_f32, LINE));
        let mut f = ui.new_child(egui::UiBuilder::new().max_rect(footer).layout(egui::Layout::left_to_right(egui::Align::Center)));
        if let Focus::Band(bi) = self.focus {
            if flat_button(&mut f, "Flatten", false).on_hover_text("Set this band to 0 dB (Delete key)").clicked() {
                s.outputs[o].peq[bi].gain_db = 0.0;
                s.outputs[o].peq[bi].bypass = false;
                self.touch("flatten");
            }
        }
        if flat_button(&mut f, "Flatten all", false).on_hover_text("All 7 bands to 0 dB").clicked() {
            for band in s.outputs[o].peq.iter_mut() {
                band.gain_db = 0.0;
                band.bypass = false;
            }
            self.touch("flatten-all");
        }
        f.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if flat_button(ui, "REW…", false).on_hover_text("Measure with REW and let it calculate the EQ, or paste REW's filter text").clicked() {
                self.rew_open = true;
            }
        });
    }

    fn eq_inspector_body(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let color = OUT_COLORS[o];
        ui.spacing_mut().item_spacing.y = 6.0;
        match self.focus {
            Focus::Band(b) => {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 22.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.0, color);
                    ui.label(egui::RichText::new(format!("Band {}", b + 1)).font(semibold(15.0)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let byp = s.outputs[o].peq[b].bypass;
                        if let Some(i) = segmented(ui, &["On", "Bypass"], byp as usize, 120.0, 26.0) {
                            s.outputs[o].peq[b].bypass = i == 1;
                            self.touch("bypass");
                        }
                    });
                });
                ui.add_space(6.0);
                let band = &mut s.outputs[o].peq[b];
                let mut changed = false;
                field_row(ui, "Type", |ui| {
                    egui::ComboBox::from_id_salt(("type", o, b)).width(FIELD_W - 8.0).selected_text(EQ_TYPES[band.kind as usize]).show_ui(ui, |ui| {
                        for (k, n) in EQ_TYPES.iter().enumerate() {
                            changed |= ui.selectable_value(&mut band.kind, k as u8, *n).changed();
                        }
                    });
                });
                field_row(ui, "Frequency", |ui| changed |= freq_field(ui, &mut band.freq_hz));
                ui.add_enabled_ui(band.kind <= 2, |ui| {
                    field_row(ui, "Gain", |ui| {
                        changed |= ui.add_sized([FIELD_W, 26.0], dv(&mut band.gain_db).range(-12.0..=12.0).speed(0.1).fixed_decimals(1).suffix(" dB")).changed();
                    });
                });
                ui.add_enabled_ui(band.kind != 5, |ui| {
                    let kind = band.kind;
                    field_row(ui, "Q", |ui| changed |= q_field(ui, &mut band.q, kind));
                });
                if changed {
                    self.touch(format!("insp{o}{b}"));
                }
            }
            Focus::HighPass | Focus::LowPass => {
                let hp = self.focus == Focus::HighPass;
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(if hp { "High-pass" } else { "Low-pass" }).font(semibold(15.0)));
                    ui.label(egui::RichText::new(if hp { "low-cut" } else { "high-cut" }).color(TEXT3).size(12.5));
                });
                ui.add_space(6.0);
                let x = if hp { &mut s.outputs[o].lowcut } else { &mut s.outputs[o].highcut };
                let mut changed = false;
                field_row(ui, "Slope", |ui| {
                    egui::ComboBox::from_id_salt(("slope", o, hp)).width(FIELD_W - 8.0).selected_text(slope_name(x.slope)).show_ui(ui, |ui| {
                        for (k, _) in SLOPES.iter().enumerate() {
                            changed |= ui.selectable_value(&mut x.slope, k as u8, slope_name(k as u8)).changed();
                        }
                    });
                });
                ui.add_enabled_ui(x.slope > 0, |ui| {
                    field_row(ui, "Frequency", |ui| changed |= freq_field(ui, &mut x.freq_hz));
                });
                ui.horizontal(|ui| {
                    ui.add_space(86.0);
                    for (lbl, v) in [("LR 24", 10u8), ("BW 12", 3u8), ("Off", 0u8)] {
                        if ui.selectable_label(x.slope == v, lbl).clicked() {
                            x.slope = v;
                            changed = true;
                        }
                    }
                });
                if changed {
                    self.touch(format!("xo{o}{hp}"));
                }
                ui.label(egui::RichText::new("Linkwitz-Riley 24 dB is the usual choice between two ways: both sides set to the same frequency sum flat.").color(TEXT3).size(11.5));
            }
            Focus::Level => {
                ui.label(egui::RichText::new("Output level").font(semibold(15.0)));
                ui.add_space(6.0);
                let os = &mut s.outputs[o];
                let mut changed = false;
                field_row(ui, "Gain", |ui| {
                    changed |= ui.add_sized([FIELD_W, 26.0], dv(&mut os.gain_db).range(-60.0..=12.0).speed(0.1).fixed_decimals(1).suffix(" dB")).changed();
                });
                field_row(ui, "Polarity", |ui| {
                    if let Some(i) = segmented(ui, &["Normal", "Inverted"], os.phase_invert as usize, 160.0, 26.0) {
                        os.phase_invert = i == 1;
                        changed = true;
                    }
                });
                if changed {
                    self.touch(format!("lvl{o}"));
                }
            }
        }

        ui.add_space(10.0);
        hairline(ui);
        ui.add_space(8.0);
        // caption row with the switch for the whole EQ
        {
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
            paint_caption(ui.painter(), Pos2::new(r.left(), r.center().y), Align2::LEFT_CENTER, "Filters", TEXT3);
            let eb = s.outputs[o].eq_bypass;
            let tr = Rect::from_center_size(Pos2::new(r.right() - 14.0, r.center().y), Vec2::splat(22.0));
            if power_toggle(ui, tr, ("eq-all", o), !eb, color, if eb { "The whole EQ is bypassed — click to switch it on" } else { "Bypass all 7 bands at once (the bands keep their settings)" }).clicked() {
                s.outputs[o].eq_bypass = !eb;
                self.touch("eq-bypass");
            }
            ui.painter().text(Pos2::new(tr.left() - 6.0, r.center().y), Align2::RIGHT_CENTER, if eb { "EQ bypassed" } else { "EQ on" }, regular(11.0), if eb { WARN } else { TEXT3 });
        }
        ui.add_space(2.0);
        let out = s.outputs[o].clone();
        let mut rows: Vec<(Focus, String, String, String, String, bool)> = Vec::new();
        let xo_row = |x: &crate::model::XFilter, name: &str| {
            if x.slope == 0 {
                (name.to_string(), "off".to_string(), String::new(), String::new(), false)
            } else {
                (name.to_string(), fmt_hz(x.freq_hz), SLOPES[x.slope as usize].replace(' ', ""), String::new(), true)
            }
        };
        let (a, b, c, d, e) = xo_row(&out.lowcut, "HP");
        rows.push((Focus::HighPass, a, b, c, d, e));
        for (k, band) in out.peq.iter().enumerate() {
            let active = !band.bypass && !out.eq_bypass && (band.gain_db.abs() > 0.05 || band.kind >= 3);
            rows.push((
                Focus::Band(k),
                format!("{}", k + 1),
                fmt_hz(band.freq_hz),
                if band.kind <= 2 { fmt_db(band.gain_db) } else { TYPE_SHORT[band.kind as usize].to_string() },
                if band.kind <= 2 { format!("{} · Q {:.1}", TYPE_SHORT[band.kind as usize], band.q) } else { format!("Q {:.1}", band.q) },
                active,
            ));
        }
        let (a, b, c, d, e) = xo_row(&out.highcut, "LP");
        rows.push((Focus::LowPass, a, b, c, d, e));
        for (f, id, freq, gain, extra, active) in rows {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
            let pnt = ui.painter().clone();
            let sel = self.focus == f;
            if sel {
                pnt.rect_filled(r, CornerRadius::same(4), BG4);
            } else if resp.hovered() {
                pnt.rect_filled(r, CornerRadius::same(4), BG3);
            }
            let cy = r.center().y;
            let idc = Pos2::new(r.left() + 14.0, cy);
            if matches!(f, Focus::Band(_)) {
                if active {
                    pnt.circle_filled(idc, 7.0, color);
                    pnt.text(idc, Align2::CENTER_CENTER, &id, semibold(9.5), Color32::from_rgb(0x0d, 0x0f, 0x12));
                } else {
                    pnt.circle_stroke(idc, 6.5, Stroke::new(1.0_f32, TEXT4));
                    pnt.text(idc, Align2::CENTER_CENTER, &id, semibold(9.5), TEXT3);
                }
            } else {
                pnt.text(idc, Align2::CENTER_CENTER, &id, semibold(10.0), if active { TEXT2 } else { TEXT4 });
            }
            let tc = if active { TEXT } else { TEXT3 };
            pnt.text(Pos2::new(r.left() + 32.0, cy), Align2::LEFT_CENTER, &freq, mono(11.5), tc);
            pnt.text(Pos2::new(r.left() + 152.0, cy), Align2::RIGHT_CENTER, &gain, mono(11.5), tc);
            let is_band = matches!(f, Focus::Band(_));
            pnt.text(Pos2::new(r.right() - if is_band { 34.0 } else { 8.0 }, cy), Align2::RIGHT_CENTER, &extra, mono(11.0), TEXT3);
            let mut toggled = false;
            if let Focus::Band(k) = f {
                let byp = s.outputs[o].peq[k].bypass;
                let tr = Rect::from_center_size(Pos2::new(r.right() - 14.0, cy), Vec2::splat(20.0));
                if power_toggle(ui, tr, ("band", o, k), !byp, color, if byp { "Band bypassed — click to switch on" } else { "Bypass this band" }).clicked() {
                    s.outputs[o].peq[k].bypass = !byp;
                    self.touch(format!("bypass{o}{k}"));
                    toggled = true;
                }
            }
            if resp.clicked() && !toggled {
                self.focus = f;
            }
        }
    }
}

fn focus_of(t: DragTarget) -> Focus {
    match t {
        DragTarget::Band(b) => Focus::Band(b),
        DragTarget::HighPass => Focus::HighPass,
        DragTarget::LowPass => Focus::LowPass,
        DragTarget::Level => Focus::Level,
    }
}

pub fn slope_name(s: u8) -> String {
    match s {
        0 => "Off".into(),
        k => {
            let n = SLOPES[k as usize];
            let kind = match &n[..2] {
                "BW" => "Butterworth",
                "BL" => "Bessel",
                _ => "Linkwitz-Riley",
            };
            format!("{kind} {} dB", &n[3..])
        }
    }
}

/// Frequency field that steps through the unit's 301 frequency steps.
pub fn freq_field(ui: &mut Ui, hz: &mut f32) -> bool {
    let mut idx = p::freq_to_idx(*hz) as f64;
    let r = ui.add_sized(
        [FIELD_W, 26.0],
        dv(&mut idx)
            .range(0.0..=p::FREQ_MAX_IDX as f64)
            .speed(0.35)
            .custom_formatter(|v, _| fmt_hz(p::freq_from_idx(v.round() as u16)))
            .custom_parser(|t| parse_hz(t).map(|f| p::freq_to_idx(f) as f64)),
    );
    if r.changed() {
        *hz = p::freq_from_idx(idx.round() as u16);
        true
    } else {
        false
    }
}

/// Q as the unit has it: a step of its Q table (shelves, low- and high-pass up to 3.0).
pub fn q_field(ui: &mut Ui, q: &mut f32, kind: u8) -> bool {
    let mut idx = p::q_to_idx(*q) as f64;
    let max = p::q_max_idx(kind) as f64;
    let r = ui.add_sized(
        [FIELD_W, 26.0],
        dv(&mut idx)
            .range(0.0..=max)
            .speed(0.3)
            .custom_formatter(|v, _| format!("{:.2}", p::q_from_idx(v.round() as u8)))
            .custom_parser(|t| t.trim().replace(',', ".").parse::<f32>().ok().map(|q| p::q_to_idx(q) as f64)),
    );
    if r.changed() {
        *q = p::q_from_idx(idx.round() as u8);
        true
    } else {
        false
    }
}

/// Small value tag above a handle.
pub fn tag(p: &Painter, anchor: Pos2, text: &str) {
    let g = p.layout_no_wrap(text.to_string(), mono(11.0), TEXT);
    let r = Rect::from_center_size(anchor, g.size() + Vec2::new(14.0, 8.0));
    p.rect(r, CornerRadius::same(4), Color32::from_rgba_unmultiplied(0x2b, 0x30, 0x38, 240), Stroke::new(1.0_f32, LINE2), StrokeKind::Inside);
    p.galley(r.min + Vec2::new(7.0, 4.0), g, TEXT);
}
