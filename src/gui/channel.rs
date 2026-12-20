//! Channel pages (name, level, polarity, delay, routing, copy) and the system overview.

use super::eq::{acoustic_sum, draw_freq_grid};
use super::meters::{self, fmt_level};
use super::theme::*;
use super::App;
use crate::model::{DspState, INPUTS, OUTPUTS};
use crate::protocol::{self as p};
use egui::{Align2, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

const SPEED_OF_SOUND: f32 = 343.0; // m/s at about 20 °C

fn card(ui: &mut Ui, title: &str, width: f32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(BG2)
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(width - 28.0);
            caption(ui, title);
            ui.add_space(6.0);
            add(ui);
        });
    ui.add_space(12.0);
}

impl App {
    /// "Link with" rows: other channels of the same kind; a linked channel follows this one.
    fn link_card(&mut self, ui: &mut Ui, s: &DspState, ch: usize, colw: f32) {
        let lk = self.engine.links();
        card(ui, "Link (stereo pair)", colw, |ui| {
            let range = if ch < 4 { 0..INPUTS } else { 4..4 + OUTPUTS };
            for c in range {
                if c == ch {
                    continue;
                }
                let on = lk[ch] != 0 && lk[c] == lk[ch];
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                let pnt = ui.painter();
                if resp.hovered() {
                    pnt.rect_filled(r, CornerRadius::same(5), BG3);
                }
                let color = if c < 4 { IN_COLOR } else { OUT_COLORS[c - 4] };
                link_icon(pnt, Pos2::new(r.left() + 14.0, r.center().y), if on { color } else { BG4 });
                let (tag, name) = if c < 4 {
                    (format!("In {}", (b'A' + c as u8) as char), s.inputs[c].name.clone())
                } else {
                    (format!("Out {}", c - 3), s.outputs[c - 4].name.clone())
                };
                let t = pnt.text(Pos2::new(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, &tag, semibold(12.5), if on { TEXT } else { TEXT3 });
                pnt.text(Pos2::new(t.right() + 8.0, r.center().y), Align2::LEFT_CENTER, name, regular(12.5), TEXT3);
                if on {
                    pnt.text(Pos2::new(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, "linked", regular(11.5), color);
                }
                if resp.clicked() {
                    match self.engine.set_link(ch, c, !on) {
                        Ok(_) if !on => self.toast(format!("{tag} now follows this channel")),
                        Ok(_) => self.toast(format!("{tag} unlinked")),
                        Err(e) => self.toast(e),
                    }
                }
            }
            let what = if ch < 4 { "Level, mute, polarity and gate" } else { "Level, mute, polarity, EQ, crossover, dynamics" };
            ui.label(egui::RichText::new(format!("{what} move together{}; name and routing stay separate. The link is kept in the unit.", if ch < 4 { "" } else { ", and the unit copies a delay change to the linked outputs too" })).color(TEXT3).size(11.5));
        });
    }

    /// Copy a channel with the unit's own command (undo with Ctrl+Z).
    fn copy_channel(&mut self, s: &DspState, src: usize, dst: usize) {
        self.history.undo.push(s.clone());
        self.history.break_group();
        match self.engine.copy_channel(src, dst) {
            Ok(()) => self.toast(format!("Copied {} to {} — undo with Ctrl+Z", crate::links::label(src), crate::links::label(dst))),
            Err(e) => self.toast(e),
        }
    }

    fn name_field(&mut self, ui: &mut Ui, ch: usize, name: &mut String) -> bool {
        let mut buf = match &self.name_buf {
            Some((c, b)) if *c == ch => b.clone(),
            _ => name.clone(),
        };
        let len = if ch < 4 { crate::model::INPUT_NAME_LEN } else { crate::model::OUTPUT_NAME_LEN };
        let r = ui.add(egui::TextEdit::singleline(&mut buf).desired_width(200.0).char_limit(len).font(semibold(14.0)).hint_text(format!("up to {len} characters")));
        let mut changed = false;
        if r.changed() {
            *name = buf.clone();
            changed = true;
        }
        if r.has_focus() {
            self.name_buf = Some((ch, buf));
        } else if self.name_buf.as_ref().is_some_and(|b| b.0 == ch) {
            self.name_buf = None;
        }
        changed
    }

    pub(super) fn output_channel_page(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let full = ui.max_rect();
        let colw = ((full.width() - 24.0) / 3.0).clamp(300.0, 420.0);
        let mut cols = [0.0f32; 3];
        for (k, c) in cols.iter_mut().enumerate() {
            *c = full.left() + k as f32 * (colw + 12.0);
        }
        let col = |ui: &mut Ui, k: usize| ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::new(cols[k], full.top()), Vec2::new(colw, full.height()))));

        let mut c0 = col(ui, 0);
        card(&mut c0, "Name", colw, |ui| {
            let mut n = s.outputs[o].name.clone();
            if self.name_field(ui, 4 + o, &mut n) {
                s.outputs[o].name = n;
                self.touch(format!("name{o}"));
            }
            ui.label(egui::RichText::new("Shown on the unit and in presets.").color(TEXT3).size(11.5));
        });
        card(&mut c0, "Level & polarity", colw, |ui| {
            let os = &mut s.outputs[o];
            let mut ch = false;
            field_row(ui, "Gain", |ui| {
                ui.spacing_mut().slider_width = colw - 200.0;
                ch |= ui.add(egui::Slider::new(&mut os.gain_db, -60.0..=12.0).step_by(0.1).fixed_decimals(1).suffix(" dB")).changed();
            });
            field_row(ui, "Mute", |ui| {
                if let Some(i) = segmented(ui, &["On air", "Muted"], os.mute as usize, 170.0, 26.0) {
                    os.mute = i == 1;
                    ch = true;
                }
            });
            field_row(ui, "Polarity", |ui| {
                if let Some(i) = segmented(ui, &["Normal", "Inverted"], os.phase_invert as usize, 170.0, 26.0) {
                    os.phase_invert = i == 1;
                    ch = true;
                }
            });
            if ch {
                self.touch(format!("lvlch{o}"));
            }
        });

        let mut c1 = col(ui, 1);
        let mut go_delay = false;
        card(&mut c1, "Delay", colw, |ui| {
            let os = &mut s.outputs[o];
            let mut ch = false;
            let max_ms = p::delay_ms_from_raw(p::DELAY_MAX_RAW);
            field_row(ui, "Time", |ui| {
                ch |= ui.add_sized([FIELD_W, 26.0], dv(&mut os.delay_ms).range(0.0..=max_ms).speed(0.02).fixed_decimals(3).suffix(" ms")).changed();
            });
            let mut cm = os.delay_ms * SPEED_OF_SOUND / 10.0;
            field_row(ui, "Distance", |ui| {
                if ui.add_sized([FIELD_W, 26.0], dv(&mut cm).range(0.0..=max_ms * SPEED_OF_SOUND / 10.0).speed(0.5).fixed_decimals(1).suffix(" cm")).changed() {
                    os.delay_ms = cm * 10.0 / SPEED_OF_SOUND;
                    ch = true;
                }
            });
            field_row(ui, "Samples", |ui| {
                ui.label(egui::RichText::new(format!("{} at 48 kHz", p::delay_ms_to_raw(os.delay_ms))).font(mono(12.0)).color(TEXT3));
            });
            ui.horizontal(|ui| {
                ui.add_space(86.0);
                if flat_button(ui, "Zero", false).clicked() {
                    os.delay_ms = 0.0;
                    ch = true;
                }
                if flat_button(ui, "All outputs…", false).on_hover_text("Delay tab: every output on one time line").clicked() {
                    go_delay = true;
                }
            });
            if ch {
                self.touch(format!("delay{o}"));
            }
            ui.label(egui::RichText::new("Delay the driver that is closer to the listener by the difference in distance, so both arrive together.").color(TEXT3).size(11.5));
        });
        if go_delay {
            self.page = super::Page::Delay;
        }
        self.link_card(&mut c1, s, 4 + o, colw);

        let mut c2 = col(ui, 2);
        card(&mut c2, "Sources", colw, |ui| {
            for i in 0..INPUTS {
                let on = s.outputs[o].matrix & (1 << i) != 0;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                let pnt = ui.painter();
                if resp.hovered() {
                    pnt.rect_filled(r, CornerRadius::same(5), BG3);
                }
                let c = Pos2::new(r.left() + 14.0, r.center().y);
                if on {
                    pnt.circle_filled(c, 7.0, OUT_COLORS[o]);
                } else {
                    pnt.circle_stroke(c, 6.5, Stroke::new(1.2_f32, BG4));
                }
                let name = &s.inputs[i].name;
                let t = pnt.text(Pos2::new(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, format!("In {}", (b'A' + i as u8) as char), semibold(12.5), if on { TEXT } else { TEXT3 });
                pnt.text(Pos2::new(t.right() + 8.0, r.center().y), Align2::LEFT_CENTER, name, regular(12.5), TEXT3);
                // small live level of the source
                let lb = Rect::from_min_size(Pos2::new(r.right() - 90.0, r.center().y - 2.0), Vec2::new(80.0, 4.0));
                pnt.rect_filled(lb, CornerRadius::same(2), BG0);
                if self.meters.live {
                    let v = meters::pos(self.meters.ch[i].disp);
                    pnt.rect_filled(Rect::from_min_size(lb.min, Vec2::new(lb.width() * v, 4.0)), CornerRadius::same(2), meters::level_color(self.meters.ch[i].disp));
                }
                if resp.clicked() {
                    s.outputs[o].matrix ^= 1 << i;
                    self.touch(format!("route{o}{i}"));
                }
            }
            if s.outputs[o].matrix.count_ones() > 1 {
                ui.label(egui::RichText::new("Several sources are summed (e.g. L+R for a mono subwoofer).").color(TEXT3).size(11.5));
            }
        });
        card(&mut c2, "Copy this output", colw, |ui| {
            ui.label(egui::RichText::new("The unit's channel copy: every setting goes to the other output; its name and links stay.").color(TEXT3).size(11.5));
            ui.horizontal(|ui| {
                for k in 0..OUTPUTS {
                    if k != o && flat_button(ui, &format!("→ Out {}", k + 1), false).clicked() {
                        self.copy_channel(s, 4 + o, 4 + k);
                    }
                }
            });
        });
    }

    pub(super) fn input_channel_page(&mut self, ui: &mut Ui, s: &mut DspState, i: usize) {
        let full = ui.max_rect();
        let colw = ((full.width() - 24.0) / 3.0).clamp(300.0, 420.0);
        let col = |ui: &mut Ui, k: usize| {
            ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::new(full.left() + k as f32 * (colw + 12.0), full.top()), Vec2::new(colw, full.height()))))
        };
        let mut c0 = col(ui, 0);
        card(&mut c0, "Name", colw, |ui| {
            let mut n = s.inputs[i].name.clone();
            if self.name_field(ui, i, &mut n) {
                s.inputs[i].name = n;
                self.touch(format!("name-in{i}"));
            }
        });
        card(&mut c0, "Level & polarity", colw, |ui| {
            let x = &mut s.inputs[i];
            let mut ch = false;
            field_row(ui, "Gain", |ui| {
                ui.spacing_mut().slider_width = colw - 200.0;
                ch |= ui.add(egui::Slider::new(&mut x.gain_db, -60.0..=12.0).step_by(0.1).fixed_decimals(1).suffix(" dB")).changed();
            });
            field_row(ui, "Mute", |ui| {
                if let Some(k) = segmented(ui, &["On air", "Muted"], x.mute as usize, 170.0, 26.0) {
                    x.mute = k == 1;
                    ch = true;
                }
            });
            field_row(ui, "Polarity", |ui| {
                if let Some(k) = segmented(ui, &["Normal", "Inverted"], x.phase_invert as usize, 170.0, 26.0) {
                    x.phase_invert = k == 1;
                    ch = true;
                }
            });
            if ch {
                self.touch(format!("lvl-in{i}"));
            }
        });
        let mut c1 = col(ui, 1);
        card(&mut c1, "Feeds outputs", colw, |ui| {
            for o in 0..OUTPUTS {
                let on = s.outputs[o].matrix & (1 << i) != 0;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                let pnt = ui.painter();
                if resp.hovered() {
                    pnt.rect_filled(r, CornerRadius::same(5), BG3);
                }
                let c = Pos2::new(r.left() + 14.0, r.center().y);
                if on {
                    pnt.circle_filled(c, 7.0, OUT_COLORS[o]);
                } else {
                    pnt.circle_stroke(c, 6.5, Stroke::new(1.2_f32, BG4));
                }
                let t = pnt.text(Pos2::new(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, format!("Out {}", o + 1), semibold(12.5), if on { TEXT } else { TEXT3 });
                pnt.text(Pos2::new(t.right() + 8.0, r.center().y), Align2::LEFT_CENTER, &s.outputs[o].name, regular(12.5), TEXT3);
                if resp.clicked() {
                    s.outputs[o].matrix ^= 1 << i;
                    self.touch(format!("route{o}{i}"));
                }
            }
        });
        card(&mut c1, "Copy this input", colw, |ui| {
            ui.label(egui::RichText::new("The unit's channel copy: level, polarity and gate go to the other input; its name and links stay.").color(TEXT3).size(11.5));
            ui.horizontal(|ui| {
                for k in 0..INPUTS {
                    if k != i && flat_button(ui, &format!("→ In {}", (b'A' + k as u8) as char), false).clicked() {
                        self.copy_channel(s, i, k);
                    }
                }
            });
        });
        let mut c2 = col(ui, 2);
        self.link_card(&mut c2, s, i, colw);
        card(&mut c2, "Signal", colw, |ui| {
            let m = &self.meters.ch[i];
            let txt = if self.meters.live { format!("now {}   ·   peak {}", fmt_level(m.disp), fmt_level(m.max)) } else { "no level data".into() };
            ui.label(egui::RichText::new(txt).font(mono(13.0)).color(TEXT2));
            ui.label(egui::RichText::new("The gate and the 10-second history are on the Gate tab.").color(TEXT3).size(11.5));
        });
    }

    pub(super) fn system_page(&mut self, ui: &mut Ui, s: &mut DspState) {
        let full = ui.max_rect();
        let insp_w = 304.0;
        let gr = Rect::from_min_max(full.min, Pos2::new(full.right() - insp_w - 14.0, full.bottom()));
        let insp = Rect::from_min_max(Pos2::new(gr.right() + 14.0, full.top()), full.max);
        let pnt = ui.painter().clone();
        let m = draw_freq_grid(&pnt, gr, 18.0, -30.0, 6.0);
        let clip = pnt.with_clip_rect(m.r.expand(1.0));
        let curves: Vec<_> = (0..OUTPUTS).map(|o| self.curve(o, &s.outputs[o].clone())).collect();
        for o in 0..OUTPUTS {
            if s.outputs[o].mute || s.outputs[o].matrix == 0 {
                continue;
            }
            let pts: Vec<Pos2> = curves[o].iter().map(|c| Pos2::new(m.x(c.0 as f32), m.y(c.1 as f32))).collect();
            clip.add(egui::Shape::line(pts, Stroke::new(1.8_f32, OUT_COLORS[o])));
        }
        // per input: the acoustic sum of the outputs it feeds
        let mut sums = Vec::new();
        for i in 0..INPUTS {
            let members: Vec<usize> = (0..OUTPUTS).filter(|&o| s.outputs[o].matrix & (1 << i) != 0 && !s.outputs[o].mute).collect();
            if members.len() < 2 {
                continue;
            }
            let parts: Vec<(&Vec<(f64, f64, f64)>, f32)> = members.iter().map(|&o| (&curves[o], s.outputs[o].delay_ms)).collect();
            let sum = acoustic_sum(&parts);
            let pts: Vec<Pos2> = sum.iter().map(|c| Pos2::new(m.x(c.0 as f32), m.y(c.1 as f32).max(m.r.top()))).collect();
            clip.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.3_f32, TEXT2), 6.0, 4.0));
            if let Some(l) = pts.last() {
                let k = sums.len() as f32;
                clip.text(*l + Vec2::new(-4.0 - 62.0 * k, -10.0), Align2::RIGHT_CENTER, format!("sum In {}", (b'A' + i as u8) as char), regular(11.0), TEXT2);
            }
            sums.push((i, members));
        }

        pnt.rect(insp, CornerRadius::same(8), BG2, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(insp.shrink(14.0)));
        caption(&mut ui, "Outputs");
        for o in 0..OUTPUTS {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
            let pp = ui.painter();
            if resp.hovered() {
                pp.rect_filled(r, CornerRadius::same(5), BG3);
            }
            pp.hline((r.left() + 6.0)..=(r.left() + 22.0), r.center().y, Stroke::new(2.5_f32, OUT_COLORS[o]));
            let t = pp.text(Pos2::new(r.left() + 30.0, r.center().y), Align2::LEFT_CENTER, format!("Out {}", o + 1), semibold(12.5), TEXT);
            pp.text(Pos2::new(t.right() + 8.0, r.center().y), Align2::LEFT_CENTER, &s.outputs[o].name, regular(12.5), TEXT3);
            let st = if s.outputs[o].mute { "muted".to_string() } else { fmt_db(s.outputs[o].gain_db) };
            pp.text(Pos2::new(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, st, mono(11.5), if s.outputs[o].mute { MUTE } else { TEXT3 });
            if resp.clicked() {
                self.sel = super::Sel::Out(o);
                self.page = super::Page::Freq;
            }
        }
        ui.add_space(10.0);
        hairline(&mut ui);
        ui.add_space(8.0);
        caption(&mut ui, "Speakers (inputs feeding several outputs)");
        if sums.is_empty() {
            ui.label(egui::RichText::new("No input feeds more than one output.").color(TEXT3).size(12.0));
        }
        for (i, members) in sums {
            let names: Vec<String> = members.iter().map(|o| format!("{}", o + 1)).collect();
            ui.label(egui::RichText::new(format!("In {} → Out {}   (dashed: acoustic sum)", (b'A' + i as u8) as char, names.join(" + "))).color(TEXT2).size(12.0));
        }
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Predicted from the settings with standard filter formulas; the room and the drivers are not included. Compare with a REW measurement.").color(TEXT3).size(11.5));
    }
}

/// Two interlocked rings: the "linked" mark.
pub fn link_icon(pnt: &egui::Painter, c: Pos2, color: egui::Color32) {
    let st = Stroke::new(1.6_f32, color);
    for dx in [-3.2f32, 3.2] {
        pnt.rect_stroke(Rect::from_center_size(Pos2::new(c.x + dx, c.y), Vec2::new(9.0, 6.0)), CornerRadius::same(3), st, StrokeKind::Middle);
    }
}
