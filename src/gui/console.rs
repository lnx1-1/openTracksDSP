//! The always-visible console: input strips → routing → output strips. Each strip shows its
//! processing blocks in signal order (click = open in the editor), a fader, a meter and
//! mute/solo/polarity. It is both the signal-flow view and the navigation.

use super::meters::{self, draw_bar, draw_scale, fmt_level};
use super::theme::*;
use super::{App, Focus, Page, Sel};
use crate::model::{DspState, INPUTS, OUTPUTS};
use crate::protocol::{self as p, RATIOS};
use egui::{Align2, Color32, CornerRadius, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

pub const HEIGHT: f32 = 352.0;
const ROUTE_W: f32 = 176.0;
const ARROW_W: f32 = 26.0;
const GAP: f32 = 6.0;
const HEAD_H: f32 = 28.0;
const ROW_H: f32 = 22.0;
const BLOCKS_H: f32 = 4.0 * ROW_H + 8.0;
const BUTTONS_H: f32 = 34.0;

/// Fader travel: the unit's own 0..400 gain steps (finer near 0 dB).
pub(super) fn fader_pos(db: f32) -> f32 {
    let db = db.clamp(-60.0, 12.0);
    let r = if db <= -20.0 {
        (db + 60.0) / 0.5
    } else if db <= 0.0 {
        80.0 + (db + 20.0) / 0.1
    } else {
        280.0 + db / 0.1
    };
    r / 400.0
}
pub(super) fn fader_db(pos: f32) -> f32 {
    p::gain_from_raw((pos.clamp(0.0, 1.0) * 400.0).round() as u16)
}

impl App {
    pub(super) fn console(&mut self, ui: &mut Ui, s: &mut DspState) {
        let full = ui.max_rect();
        let pnt = ui.painter().clone();
        let clip = ui.clip_rect();
        pnt.hline(clip.x_range(), clip.top() + 0.5, Stroke::new(1.0_f32, LINE));
        // grip: the console's top edge can be dragged to make the faders taller
        let grip = Rect::from_center_size(Pos2::new(clip.center().x, clip.top() + 4.0), Vec2::new(40.0, 4.0));
        let hot = ui.rect_contains_pointer(grip.expand2(Vec2::new(200.0, 6.0)));
        pnt.rect_filled(grip, CornerRadius::same(2), if hot { TEXT3 } else { LINE2 });

        let strip_w = ((full.width() - ROUTE_W - 2.0 * ARROW_W - 6.0 * GAP) / 8.0).floor();
        let top = full.top() + 22.0;
        let in_x = |i: usize| full.left() + i as f32 * (strip_w + GAP);
        let route_x = in_x(3) + strip_w + ARROW_W;
        let out_x0 = route_x + ROUTE_W + ARROW_W;
        let out_x = |o: usize| out_x0 + o as f32 * (strip_w + GAP);

        // group captions
        paint_caption(&pnt, Pos2::new(in_x(0) + 2.0, full.top() + 7.0), Align2::LEFT_CENTER, "Inputs", TEXT3);
        paint_caption(&pnt, Pos2::new(route_x + 2.0, full.top() + 7.0), Align2::LEFT_CENTER, "Routing", TEXT3);
        paint_caption(&pnt, Pos2::new(out_x(0) + 2.0, full.top() + 7.0), Align2::LEFT_CENTER, "Outputs", TEXT3);
        self.meter_status(ui, &pnt, Pos2::new(full.right(), full.top() + 7.0));

        for i in 0..INPUTS {
            let r = Rect::from_min_max(Pos2::new(in_x(i), top), Pos2::new(in_x(i) + strip_w, full.bottom()));
            self.strip(ui, s, i, r);
        }
        for o in 0..OUTPUTS {
            let r = Rect::from_min_max(Pos2::new(out_x(o), top), Pos2::new(out_x(o) + strip_w, full.bottom()));
            self.strip(ui, s, INPUTS + o, r);
        }
        let rr = Rect::from_min_max(Pos2::new(route_x, top), Pos2::new(route_x + ROUTE_W, full.bottom()));
        self.routing_block(ui, s, rr);

        // flow arrows
        let ay = top + HEAD_H + BLOCKS_H / 2.0;
        flow_arrow(&pnt, in_x(3) + strip_w + 5.0, route_x - 5.0, ay);
        flow_arrow(&pnt, route_x + ROUTE_W + 5.0, out_x0 - 5.0, ay);
    }

    fn meter_status(&mut self, ui: &mut Ui, pnt: &Painter, right: Pos2) {
        let m = &self.meters;
        let any_clip = m.ch.iter().any(|c| c.clip);
        let mut x = right.x;
        if any_clip {
            let r = pnt.text(Pos2::new(x, right.y), Align2::RIGHT_CENTER, "Clear clip lights", regular(11.5), TEXT2);
            let resp = ui.interact(r.expand(3.0), ui.id().with("clearclips"), Sense::click());
            if resp.hovered() {
                pnt.hline(r.x_range(), r.bottom() + 1.0, Stroke::new(1.0_f32, TEXT3));
            }
            if resp.clicked() {
                for c in self.meters.ch.iter_mut() {
                    c.reset();
                }
            }
            x = r.left() - 16.0;
        }
        let m = &self.meters;
        let (dot, text, col) = if m.live && m.simulated {
            (WARN, "Meters: simulated by the demo unit", TEXT3)
        } else if m.live {
            (OK, "Meters live", TEXT3)
        } else if self.engine.link.is_online() {
            (TEXT4, "No level data from the unit", TEXT3)
        } else {
            (TEXT4, "Meters idle — not connected", TEXT4)
        };
        let r = pnt.text(Pos2::new(x, right.y), Align2::RIGHT_CENTER, text, regular(11.5), col);
        pnt.circle_filled(Pos2::new(r.left() - 8.0, right.y), 3.0, dot);
    }

    fn strip(&mut self, ui: &mut Ui, s: &mut DspState, ch: usize, r: Rect) {
        let is_out = ch >= INPUTS;
        let o = ch.wrapping_sub(INPUTS);
        let color = if is_out { OUT_COLORS[o] } else { IN_COLOR };
        let selected = match self.sel {
            Sel::In(i) => !is_out && i == ch,
            Sel::Out(k) => is_out && k == o,
            Sel::System => false,
        };
        let muted = if is_out { s.outputs[o].mute } else { s.inputs[ch].mute };
        // the whole strip selects the channel and has the right-click menu; the controls
        // on it are added later and so take their own clicks first
        let body = ui.interact(r, ui.id().with(("strip-body", ch)), Sense::click());
        if body.clicked() {
            self.select_channel(ch);
        }
        body.context_menu(|ui| self.strip_menu(ui, s, ch));
        let pnt = ui.painter().clone();
        pnt.rect(
            r,
            CornerRadius::same(8),
            if selected { BG2 } else { BG1 },
            Stroke::new(1.0_f32, if selected { color.gamma_multiply(0.55) } else { LINE }),
            StrokeKind::Inside,
        );

        // header: id + name, click selects the channel
        let head = Rect::from_min_size(r.min, Vec2::new(r.width(), HEAD_H));
        let resp = ui.interact(head, ui.id().with(("strip-head", ch)), Sense::click());
        if resp.hovered() && !selected {
            pnt.rect_filled(head.shrink(1.0), CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, BG2);
        }
        pnt.hline((head.left() + 8.0)..=(head.right() - 8.0), head.top() + 1.0, Stroke::new(2.0_f32, color.gamma_multiply(if selected { 0.9 } else { 0.5 })));
        let id = if is_out { format!("{}", o + 1) } else { format!("{}", (b'A' + ch as u8) as char) };
        let t = pnt.text(Pos2::new(head.left() + 10.0, head.center().y + 1.0), Align2::LEFT_CENTER, &id, semibold(13.0), color);
        let name = if is_out { s.outputs[o].name.clone() } else { s.inputs[ch].name.clone() };
        let (name, ncol) = if name.is_empty() { (if is_out { "unnamed".to_string() } else { "—".to_string() }, TEXT4) } else { (name, if muted { TEXT3 } else { TEXT }) };
        let linked = crate::links::members(&self.engine.links(), ch).len() > 1;
        pnt.with_clip_rect(Rect::from_min_max(head.min, Pos2::new(head.right() - if linked { 36.0 } else { 20.0 }, head.bottom())))
            .text(Pos2::new(t.right() + 7.0, head.center().y + 1.0), Align2::LEFT_CENTER, &name, semibold(12.5), ncol);
        if linked {
            super::channel::link_icon(&pnt, Pos2::new(head.right() - 27.0, head.center().y + 1.0), color.gamma_multiply(0.85));
        }
        if let Some(level) = self.channel_warning(ch) {
            pnt.circle_filled(Pos2::new(head.right() - 12.0, head.center().y + 1.0), 3.5, if level >= 2 { DANGER } else { WARN });
        }
        if resp.clicked() {
            self.select_channel(ch);
        }
        if resp.double_clicked() {
            self.rename = Some((ch, name_of(s, ch), true));
        }
        resp.context_menu(|ui| self.strip_menu(ui, s, ch));
        resp.on_hover_text(if is_out { "Open this output · double-click to rename · right-click for more" } else { "Open this input · double-click to rename · right-click for more" });
        pnt.hline((r.left() + 1.0)..=(r.right() - 1.0), head.bottom(), Stroke::new(1.0_f32, LINE));

        // processing blocks in signal order
        let blocks = Rect::from_min_size(Pos2::new(r.left() + 4.0, head.bottom() + 4.0), Vec2::new(r.width() - 8.0, BLOCKS_H - 8.0));
        if is_out {
            self.output_blocks(ui, s, o, blocks);
        } else {
            self.input_blocks(ui, s, ch, blocks);
        }
        pnt.hline((r.left() + 1.0)..=(r.right() - 1.0), head.bottom() + BLOCKS_H, Stroke::new(1.0_f32, LINE));

        // fader + meter
        let zone = Rect::from_min_max(Pos2::new(r.left(), head.bottom() + BLOCKS_H + 6.0), Pos2::new(r.right(), r.bottom() - BUTTONS_H));
        self.fader_meter(ui, s, ch, zone, color, muted);

        // buttons
        let by = r.bottom() - BUTTONS_H / 2.0 - 3.0;
        let bw = 30.0;
        let n = if is_out { 3.0 } else { 2.0 };
        let total = n * bw + (n - 1.0) * 6.0;
        let mut bx = r.center().x - total / 2.0;
        let mut place = |ui: &mut Ui| {
            let rect = Rect::from_min_size(Pos2::new(bx, by - 11.0), Vec2::new(bw, 22.0));
            bx += bw + 6.0;
            ui.new_child(egui::UiBuilder::new().max_rect(rect))
        };
        if is_out {
            let mut c = place(ui);
            if console_button(&mut c, "M", s.outputs[o].mute, MUTE, Vec2::new(bw, 22.0), "Mute").clicked() {
                self.touch(format!("mute{ch}"));
                s.outputs[o].mute = !s.outputs[o].mute;
                if self.solo.is_some_and(|x| x.0 == o) && s.outputs[o].mute {
                    self.solo = None;
                }
            }
            let mut c = place(ui);
            let soloed = self.solo.is_some_and(|x| x.0 == o);
            if console_button(&mut c, "S", soloed, SOLO, Vec2::new(bw, 22.0), "Solo: listen to this output only (mutes the others until you press it again)").clicked() {
                self.toggle_solo(s, o);
            }
            let mut c = place(ui);
            if console_button(&mut c, "Ø", s.outputs[o].phase_invert, ACCENT, Vec2::new(bw, 22.0), "Invert polarity").clicked() {
                self.touch(format!("pol{ch}"));
                s.outputs[o].phase_invert = !s.outputs[o].phase_invert;
            }
        } else {
            let mut c = place(ui);
            if console_button(&mut c, "M", s.inputs[ch].mute, MUTE, Vec2::new(bw, 22.0), "Mute").clicked() {
                self.touch(format!("mute{ch}"));
                s.inputs[ch].mute = !s.inputs[ch].mute;
            }
            let mut c = place(ui);
            if console_button(&mut c, "Ø", s.inputs[ch].phase_invert, ACCENT, Vec2::new(bw, 22.0), "Invert polarity").clicked() {
                self.touch(format!("pol{ch}"));
                s.inputs[ch].phase_invert = !s.inputs[ch].phase_invert;
            }
        }
    }

    /// Right-click menu of a strip: rename, link, copy, mute/solo/polarity, open a page.
    pub fn strip_menu(&mut self, ui: &mut Ui, s: &mut DspState, ch: usize) {
        let is_out = ch >= INPUTS;
        let o = ch.wrapping_sub(INPUTS);
        ui.set_min_width(200.0);
        let title = if name_of(s, ch).is_empty() { crate::links::label(ch) } else { format!("{} · {}", crate::links::label(ch), name_of(s, ch)) };
        ui.label(egui::RichText::new(title).font(semibold(12.5)).color(TEXT3));
        ui.separator();
        if ui.button("Rename…").clicked() {
            self.rename = Some((ch, name_of(s, ch), true));
            ui.close();
        }
        let lk = self.engine.links();
        let range: Vec<usize> = if is_out { (INPUTS..INPUTS + OUTPUTS).collect() } else { (0..INPUTS).collect() };
        ui.menu_button("Link with", |ui| {
            for c in range.iter().copied().filter(|&c| c != ch) {
                let on = lk[ch] != 0 && lk[c] == lk[ch];
                let label = if name_of(s, c).is_empty() { crate::links::label(c) } else { format!("{}  ({})", crate::links::label(c), name_of(s, c)) };
                if ui.selectable_label(on, label).on_hover_text(if on { "Unlink" } else { "Link: it takes over this channel's settings and follows it" }).clicked() {
                    match self.engine.set_link(ch, c, !on) {
                        Ok(_) if !on => self.toast_ok(format!("{} now follows {}", crate::links::label(c), crate::links::label(ch))),
                        Ok(_) => self.toast(format!("{} unlinked", crate::links::label(c))),
                        Err(e) => self.toast(e),
                    }
                    ui.close();
                }
            }
        });
        if crate::links::members(&lk, ch).len() > 1 && ui.button("Unlink").clicked() {
            match self.engine.set_link(ch, ch, false) {
                Ok(_) => self.toast(format!("{} unlinked", crate::links::label(ch))),
                Err(e) => self.toast(e),
            }
            ui.close();
        }
        ui.menu_button("Copy settings to", |ui| {
            for c in range.iter().copied().filter(|&c| c != ch) {
                if ui.button(crate::links::label(c)).clicked() {
                    self.history.undo.push(s.clone());
                    self.history.break_group();
                    match self.engine.copy_channel(ch, c) {
                        Ok(()) => self.toast_ok(format!("Copied {} to {} — undo with Ctrl+Z", crate::links::label(ch), crate::links::label(c))),
                        Err(e) => self.toast(e),
                    }
                    ui.close();
                }
            }
        });
        ui.separator();
        let muted = if is_out { s.outputs[o].mute } else { s.inputs[ch].mute };
        if ui.button(if muted { "Unmute" } else { "Mute" }).clicked() {
            self.touch(format!("mute{ch}"));
            if is_out {
                s.outputs[o].mute = !muted;
            } else {
                s.inputs[ch].mute = !muted;
            }
            ui.close();
        }
        if is_out {
            let soloed = self.solo.is_some_and(|x| x.0 == o);
            if ui.button(if soloed { "End solo" } else { "Solo" }).clicked() {
                self.toggle_solo(s, o);
                ui.close();
            }
        }
        let inv = if is_out { s.outputs[o].phase_invert } else { s.inputs[ch].phase_invert };
        if ui.button(if inv { "Polarity normal" } else { "Invert polarity" }).clicked() {
            self.touch(format!("pol{ch}"));
            if is_out {
                s.outputs[o].phase_invert = !inv;
            } else {
                s.inputs[ch].phase_invert = !inv;
            }
            ui.close();
        }
        if ui.button("Level to 0 dB").clicked() {
            self.touch(format!("gain{ch}"));
            if is_out {
                s.outputs[o].gain_db = 0.0;
            } else {
                s.inputs[ch].gain_db = 0.0;
            }
            ui.close();
        }
        ui.separator();
        let pages: &[(&str, Page)] = if is_out {
            &[("EQ & crossover", Page::Freq), ("Dynamics", Page::Dyn), ("Delay", Page::Delay), ("Channel", Page::Channel)]
        } else {
            &[("Gate", Page::Dyn), ("Channel", Page::Channel)]
        };
        for (label, pg) in pages {
            if ui.button(format!("Open {label}")).clicked() {
                self.select_channel(ch);
                self.page = *pg;
                ui.close();
            }
        }
    }

    pub fn select_channel(&mut self, ch: usize) {
        if ch < INPUTS {
            if !matches!(self.sel, Sel::In(_)) {
                self.page = Page::Dyn;
            }
            self.sel = Sel::In(ch);
            if self.page == Page::Freq {
                self.page = Page::Dyn;
            }
        } else {
            if !matches!(self.sel, Sel::Out(_)) {
                self.page = Page::Freq;
            }
            self.sel = Sel::Out(ch - INPUTS);
        }
    }

    /// One clickable block row. Returns true when clicked.
    fn block_row(&mut self, ui: &mut Ui, r: Rect, id: (usize, usize), label: &str, active: bool, value: &str, value_col: Color32, tip: &str) -> bool {
        let resp = ui.interact(r, ui.id().with(("block", id)), Sense::click());
        let pnt = ui.painter();
        if active {
            pnt.rect_filled(r, CornerRadius::same(4), BG4);
            pnt.vline(r.left() + 1.0, (r.top() + 5.0)..=(r.bottom() - 5.0), Stroke::new(2.0_f32, ACCENT));
        } else if resp.hovered() {
            pnt.rect_filled(r, CornerRadius::same(4), BG3);
        }
        pnt.text(Pos2::new(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, label, semibold(10.0), if active { TEXT2 } else { TEXT3 });
        if !value.is_empty() {
            pnt.text(Pos2::new(r.right() - 6.0, r.center().y), Align2::RIGHT_CENTER, value, mono(11.0), value_col);
        }
        resp.on_hover_text(tip).clicked()
    }

    fn output_blocks(&mut self, ui: &mut Ui, s: &mut DspState, o: usize, area: Rect) {
        let out = s.outputs[o].clone();
        let here = self.sel == Sel::Out(o);
        let row = |k: usize| Rect::from_min_size(area.min + Vec2::new(0.0, k as f32 * ROW_H), Vec2::new(area.width(), ROW_H - 1.0));

        // EQ with a small curve
        let r0 = row(0);
        let eq_active = here && self.page == Page::Freq && matches!(self.focus, Focus::Band(_) | Focus::Level);
        let n_active = out.peq.iter().filter(|b| !b.bypass && (b.gain_db.abs() > 0.05 || b.kind >= 3)).count();
        if self.block_row(ui, r0, (o, 0), "EQ", eq_active, "", TEXT2, "Parametric EQ — 7 bands") {
            self.sel = Sel::Out(o);
            self.page = Page::Freq;
            if !matches!(self.focus, Focus::Band(_)) {
                self.focus = Focus::Band(0);
            }
        }
        let spark = Rect::from_min_max(Pos2::new(r0.left() + 30.0, r0.top() + 3.0), Pos2::new(r0.right() - 6.0, r0.bottom() - 3.0));
        let curve = self.curve(o, &out);
        let pnt = ui.painter();
        pnt.hline(spark.x_range(), spark.center().y, Stroke::new(1.0_f32, LINE2));
        let pts: Vec<Pos2> = curve
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let x = spark.left() + spark.width() * i as f32 / (curve.len() - 1) as f32;
                let db = (c.1 - out.gain_db as f64) as f32;
                Pos2::new(x, spark.center().y - (db / 15.0).clamp(-1.0, 1.0) * spark.height() / 2.0)
            })
            .collect();
        let col = if n_active == 0 && out.lowcut.slope == 0 && out.highcut.slope == 0 { TEXT4 } else { OUT_COLORS[o] };
        pnt.add(egui::Shape::line(pts, Stroke::new(1.3_f32, if out.mute { TEXT4 } else { col })));

        // crossover
        let hp = out.lowcut.slope > 0;
        let lp = out.highcut.slope > 0;
        let xo = match (hp, lp) {
            (true, true) => format!("{}–{}", fmt_hz_short(out.lowcut.freq_hz), fmt_hz_short(out.highcut.freq_hz)),
            (true, false) => format!("HP {}", fmt_hz_short(out.lowcut.freq_hz)),
            (false, true) => format!("LP {}", fmt_hz_short(out.highcut.freq_hz)),
            _ => "off".into(),
        };
        let xo_active = here && self.page == Page::Freq && matches!(self.focus, Focus::HighPass | Focus::LowPass);
        if self.block_row(ui, row(1), (o, 1), "X-OVER", xo_active, &xo, if hp || lp { TEXT2 } else { TEXT4 }, "Crossover: high-pass and low-pass") {
            self.sel = Sel::Out(o);
            self.page = Page::Freq;
            self.focus = if hp || !lp { Focus::HighPass } else { Focus::LowPass };
        }

        // dynamics
        let c = &out.comp;
        let dyn_txt = if c.ratio == 0 {
            "off".to_string()
        } else {
            let r = RATIOS[c.ratio as usize];
            let rs = if r.is_infinite() { "∞".to_string() } else { format!("{}", (r * 10.0).round() / 10.0) };
            format!("{} · {rs}:1", fmt_signed(c.threshold_db, 0))
        };
        let dyn_active = here && self.page == Page::Dyn;
        let r2 = row(2);
        if self.block_row(ui, r2, (o, 2), "DYN", dyn_active, &dyn_txt, if c.ratio == 0 { TEXT4 } else { TEXT2 }, "Compressor / limiter") {
            self.sel = Sel::Out(o);
            self.page = Page::Dyn;
        }
        if self.meters.limit & (1 << o) != 0 {
            ui.painter().circle_filled(Pos2::new(r2.left() + 42.0, r2.center().y), 3.0, WARN);
        }

        // delay
        let d = if out.delay_ms > 0.0 { format!("{:.2} ms", out.delay_ms) } else { "0".into() };
        let dly_active = here && self.page == Page::Delay;
        if self.block_row(ui, row(3), (o, 3), "DELAY", dly_active, &d, if out.delay_ms > 0.0 { TEXT2 } else { TEXT4 }, "Delay: all outputs on one time line") {
            self.sel = Sel::Out(o);
            self.page = Page::Delay;
        }
    }

    fn input_blocks(&mut self, ui: &mut Ui, s: &mut DspState, i: usize, area: Rect) {
        let here = self.sel == Sel::In(i);
        let row = |k: usize| Rect::from_min_size(area.min + Vec2::new(0.0, k as f32 * ROW_H), Vec2::new(area.width(), ROW_H - 1.0));
        let g = &s.inputs[i].gate;
        let gate_on = g.threshold_db > -89.5;
        let gt = if gate_on { fmt_db(g.threshold_db).replace(" dB", "") } else { "off".into() };
        if self.block_row(ui, row(0), (10 + i, 0), "GATE", here && self.page == Page::Dyn, &gt, if gate_on { TEXT2 } else { TEXT4 }, "Noise gate") {
            self.sel = Sel::In(i);
            self.page = Page::Dyn;
        }
        // which outputs this input feeds
        let r1 = row(1);
        if self.block_row(ui, r1, (10 + i, 1), "FEEDS", here && self.page == Page::Channel, "", TEXT2, "Name, level, polarity and which outputs it feeds") {
            self.sel = Sel::In(i);
            self.page = Page::Channel;
        }
        let pnt = ui.painter();
        let mut x = r1.right() - 6.0;
        let mut any = false;
        for o in (0..OUTPUTS).rev() {
            if s.outputs[o].matrix & (1 << i) != 0 {
                let t = pnt.text(Pos2::new(x, r1.center().y), Align2::RIGHT_CENTER, format!("{}", o + 1), mono(11.5), OUT_COLORS[o]);
                x = t.left() - 5.0;
                any = true;
            }
        }
        if !any {
            pnt.text(Pos2::new(x, r1.center().y), Align2::RIGHT_CENTER, "none", mono(11.0), TEXT4);
        }
        // recent level history (fills the space the outputs use for EQ/X-over)
        let hist = Rect::from_min_max(Pos2::new(area.left() + 8.0, row(2).top() + 4.0), Pos2::new(area.right() - 6.0, area.bottom()));
        pnt.rect_filled(hist, CornerRadius::same(3), BG0);
        let h = &self.meters.ch[i].hist;
        if h.len() > 2 && self.meters.live {
            let n = 200usize;
            let start = h.len().saturating_sub(n);
            let mut pts = Vec::new();
            for (k, v) in h.iter().skip(start).enumerate() {
                let x = hist.right() - (h.len() - start - 1 - k) as f32 * hist.width() / n as f32;
                let y = hist.bottom() - meters::pos(*v) * hist.height();
                pts.push(Pos2::new(x, y.max(hist.top())));
            }
            fill_under(pnt, &pts, hist.bottom(), IN_COLOR.gamma_multiply(0.18));
            pnt.add(egui::Shape::line(pts, Stroke::new(1.0_f32, IN_COLOR.gamma_multiply(0.7))));
        }
        pnt.text(Pos2::new(hist.left() + 5.0, hist.top() + 7.0), Align2::LEFT_CENTER, "10 s", regular(9.5), TEXT4);
    }

    fn fader_meter(&mut self, ui: &mut Ui, s: &mut DspState, ch: usize, zone: Rect, color: Color32, muted: bool) {
        let is_out = ch >= INPUTS;
        let gain = if is_out { s.outputs[ch - INPUTS].gain_db } else { s.inputs[ch].gain_db };
        let pnt = ui.painter().clone();

        // readouts
        let ry = zone.top() + 7.0;
        pnt.text(Pos2::new(zone.left() + 10.0, ry), Align2::LEFT_CENTER, fmt_signed(gain, 1), mono(11.5), if muted { TEXT3 } else { TEXT2 });
        let m = self.meters.ch[ch].clone();
        let peak_txt = if self.meters.live { fmt_level(m.max) } else { "—".into() };
        let pr = pnt.text(
            Pos2::new(zone.right() - 10.0, ry),
            Align2::RIGHT_CENTER,
            &peak_txt,
            mono(11.5),
            if m.clip { DANGER } else if m.max >= 0.0 { WARN } else { TEXT3 },
        );
        let presp = ui.interact(pr.expand(4.0), ui.id().with(("peak", ch)), Sense::click());
        if presp.clicked() {
            self.meters.ch[ch].reset();
        }
        presp.on_hover_text("Highest level since reset — click to reset");

        let body = Rect::from_min_max(Pos2::new(zone.left(), zone.top() + 18.0), Pos2::new(zone.right(), zone.bottom() - 4.0));
        // meter on the right
        let mr = Rect::from_min_max(Pos2::new(body.right() - 20.0, body.top()), Pos2::new(body.right() - 10.0, body.bottom()));
        let clip_r = draw_bar(&pnt, mr, &m, self.meters.live);
        if muted {
            pnt.rect_filled(mr, CornerRadius::ZERO, Color32::from_black_alpha(110));
        }
        draw_scale(&pnt, mr, mr.left() - 5.0, true);
        let cresp = ui.interact(clip_r.union(mr).expand(3.0), ui.id().with(("meter", ch)), Sense::click());
        if cresp.clicked() {
            self.meters.ch[ch].reset();
        }
        cresp.on_hover_text(format!("{} level: {} — click to clear the clip light", super::ch_name(ch), fmt_level(m.disp)));

        // fader on the left
        let cx = body.left() + 24.0;
        let track = Rect::from_min_max(Pos2::new(cx - 2.0, body.top() + 8.0), Pos2::new(cx + 2.0, body.bottom()));
        pnt.rect_filled(track, CornerRadius::same(2), BG0);
        let y_of = |db: f32| track.bottom() - fader_pos(db) * track.height();
        // 0 dB and a few marks
        for (db, strong) in [(12.0, false), (6.0, false), (0.0, true), (-10.0, false), (-20.0, false), (-40.0, false), (-60.0, false)] {
            let y = y_of(db).round() + 0.5;
            pnt.hline((cx - 10.0)..=(cx - 5.0), y, Stroke::new(1.0_f32, if strong { TEXT3 } else { TEXT4 }));
        }
        let ty = y_of(gain);
        let fill_col = if muted { TEXT4 } else { color };
        pnt.rect_filled(Rect::from_min_max(Pos2::new(track.left(), ty), track.max), CornerRadius::same(2), fill_col.gamma_multiply(0.45));
        let thumb = Rect::from_center_size(Pos2::new(cx, ty), Vec2::new(26.0, 13.0));
        let hit = Rect::from_min_max(Pos2::new(cx - 16.0, track.top() - 8.0), Pos2::new(cx + 16.0, track.bottom() + 8.0));
        let resp = ui.interact(hit, ui.id().with(("fader", ch)), Sense::click_and_drag());
        let hot = resp.hovered() || resp.dragged();
        let keyed = self.key_fader == Some(ch);
        pnt.rect(thumb, CornerRadius::same(3), if hot { Color32::from_rgb(0x4a, 0x51, 0x5c) } else { BG4 }, Stroke::new(1.0_f32, if hot { TEXT3 } else { LINE2 }), StrokeKind::Inside);
        if keyed {
            pnt.rect_stroke(thumb.expand(2.5), CornerRadius::same(4), Stroke::new(1.5_f32, color), StrokeKind::Outside);
        }
        pnt.hline((thumb.left() + 5.0)..=(thumb.right() - 5.0), ty, Stroke::new(1.5_f32, if muted { TEXT3 } else { TEXT }));

        let mut new_gain = None;
        if resp.drag_started() || resp.clicked() {
            self.key_fader = Some(ch);
        }
        if resp.drag_started() {
            self.fader_acc = Some((ch, fader_pos(gain)));
        }
        if keyed {
            if let Some(g) = self.fader_keys(ui, gain) {
                new_gain = Some(g);
            }
        }
        if resp.dragged() {
            if let Some((c, acc)) = self.fader_acc.as_mut() {
                if *c == ch {
                    let fine = ui.input(|i| i.modifiers.shift);
                    *acc = (*acc - resp.drag_delta().y / track.height() * if fine { 0.2 } else { 1.0 }).clamp(0.0, 1.0);
                    new_gain = Some(fader_db(*acc));
                }
            }
        }
        if resp.drag_stopped() {
            self.fader_acc = None;
        }
        if resp.double_clicked() {
            new_gain = Some(0.0);
        }
        if resp.hovered() {
            let dy = ui.input(|i| i.raw_scroll_delta.y);
            if dy != 0.0 {
                new_gain = Some((gain + dy.signum() * 0.5).clamp(-60.0, 12.0));
            }
        }
        let resp = resp.on_hover_text("Drag to set the level (Shift = fine), wheel = ±0.5 dB, double-click = 0 dB. After touching it: ↑/↓ = ±0.5 dB (Shift ±0.1), Page Up/Down = ±3 dB");
        let _ = resp;
        if let Some(g) = new_gain {
            self.touch(format!("gain{ch}"));
            if is_out {
                s.outputs[ch - INPUTS].gain_db = g;
            } else {
                s.inputs[ch].gain_db = g;
            }
        }
    }

    /// Arrow keys for the fader touched last: ↑/↓ ±0.5 dB, Shift ±0.1 dB, Page Up/Down ±3 dB.
    pub fn fader_keys(&mut self, ui: &Ui, gain: f32) -> Option<f32> {
        if ui.ctx().wants_keyboard_input() || self.modal_open() || self.popup.is_some() {
            return None;
        }
        let d = ui.input(|i| {
            let f = if i.modifiers.shift { 0.1 } else { 0.5 };
            let mut d = 0.0;
            if i.key_pressed(egui::Key::ArrowUp) {
                d += f;
            }
            if i.key_pressed(egui::Key::ArrowDown) {
                d -= f;
            }
            if i.key_pressed(egui::Key::PageUp) {
                d += 3.0;
            }
            if i.key_pressed(egui::Key::PageDown) {
                d -= 3.0;
            }
            d
        });
        if d == 0.0 {
            return None;
        }
        // below −20 dB the unit has 0.5 dB steps
        let step = if gain + d < -20.0 { d.signum() * d.abs().max(0.5) } else { d };
        Some(((gain + step) * 10.0).round() / 10.0).map(|g| g.clamp(-60.0, 12.0))
    }

    fn routing_block(&mut self, ui: &mut Ui, s: &mut DspState, r: Rect) {
        let pnt = ui.painter().clone();
        let sys = self.sel == Sel::System;
        pnt.rect(r, CornerRadius::same(8), BG1, Stroke::new(1.0_f32, if sys { ACCENT.gamma_multiply(0.5) } else { LINE }), StrokeKind::Inside);
        let row_h = 34.0;
        let grid_top = (r.top() + 40.0).max(r.top() + (r.height() - 50.0 - 4.0 * row_h) / 2.0 + 10.0);
        let label_w = 26.0;
        let cell = ((r.width() - label_w - 16.0) / 4.0).floor();
        let gx = r.left() + label_w + 8.0;
        // column labels: inputs
        for i in 0..INPUTS {
            let x = gx + cell * (i as f32 + 0.5);
            pnt.text(Pos2::new(x, grid_top - 24.0), Align2::CENTER_CENTER, format!("{}", (b'A' + i as u8) as char), semibold(12.0), TEXT2);
            let n = &s.inputs[i].name;
            let short: String = n.chars().take(5).collect();
            pnt.text(Pos2::new(x, grid_top - 11.0), Align2::CENTER_CENTER, short, regular(9.5), TEXT4);
        }
        for o in 0..OUTPUTS {
            let y = grid_top + row_h * (o as f32 + 0.5);
            pnt.text(Pos2::new(r.left() + 16.0, y), Align2::CENTER_CENTER, format!("{}", o + 1), semibold(12.0), OUT_COLORS[o]);
            if o > 0 {
                pnt.hline((gx + 4.0)..=(r.right() - 10.0), grid_top + row_h * o as f32, Stroke::new(1.0_f32, LINE));
            }
            for i in 0..INPUTS {
                let c = Pos2::new(gx + cell * (i as f32 + 0.5), y);
                let hit = Rect::from_center_size(c, Vec2::new(cell, row_h));
                let resp = ui.interact(hit, ui.id().with(("route", o, i)), Sense::click());
                let on = s.outputs[o].matrix & (1 << i) != 0;
                if on {
                    pnt.circle_filled(c, 7.5, OUT_COLORS[o]);
                    if resp.hovered() {
                        pnt.circle_stroke(c, 10.0, Stroke::new(1.0_f32, TEXT3));
                    }
                } else {
                    pnt.circle_stroke(c, 6.5, Stroke::new(1.2_f32, if resp.hovered() { TEXT2 } else { BG4 }));
                }
                if resp.clicked() {
                    self.touch(format!("route{o}{i}"));
                    s.outputs[o].matrix ^= 1 << i;
                }
                resp.on_hover_text(format!(
                    "{} In {} → Out {}",
                    if on { "Unlink" } else { "Link" },
                    (b'A' + i as u8) as char,
                    o + 1
                ));
            }
        }
        // system view link
        let br = Rect::from_min_max(Pos2::new(r.left() + 8.0, r.bottom() - 40.0), Pos2::new(r.right() - 8.0, r.bottom() - 10.0));
        let resp = ui.interact(br, ui.id().with("systemview"), Sense::click());
        pnt.rect(br, CornerRadius::same(5), if sys { BG4 } else if resp.hovered() { BG3 } else { BG2 }, Stroke::new(1.0_f32, LINE2), StrokeKind::Inside);
        pnt.text(br.center(), Align2::CENTER_CENTER, "System response", regular(12.0), if sys { TEXT } else { TEXT2 });
        if resp.clicked() {
            self.sel = Sel::System;
        }
        resp.on_hover_text("All outputs together and how each input's ways add up");
    }
}

fn flow_arrow(p: &Painter, x0: f32, x1: f32, y: f32) {
    let c = TEXT4;
    p.hline(x0..=x1, y, Stroke::new(1.0_f32, c));
    p.line(vec![Pos2::new(x1 - 5.0, y - 4.0), Pos2::new(x1, y), Pos2::new(x1 - 5.0, y + 4.0)], Stroke::new(1.0_f32, c));
}

/// Fill between a polyline and a horizontal baseline.
pub fn fill_under(p: &Painter, pts: &[Pos2], base: f32, color: Color32) {
    if pts.len() < 2 {
        return;
    }
    let mut m = egui::Mesh::default();
    for w in pts.windows(2) {
        let i = m.vertices.len() as u32;
        m.colored_vertex(w[0], color);
        m.colored_vertex(Pos2::new(w[0].x, base), color);
        m.colored_vertex(w[1], color);
        m.colored_vertex(Pos2::new(w[1].x, base), color);
        m.add_triangle(i, i + 1, i + 2);
        m.add_triangle(i + 1, i + 3, i + 2);
    }
    p.add(egui::Shape::mesh(m));
}

fn name_of(s: &DspState, ch: usize) -> String {
    if ch < INPUTS {
        s.inputs[ch].name.clone()
    } else {
        s.outputs[ch - INPUTS].name.clone()
    }
}
