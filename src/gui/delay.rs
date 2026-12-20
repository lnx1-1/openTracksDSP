//! Delay page: every output's delay on one time line, so it is plain which speaker plays first
//! and how far the others follow (in ms and as distance). Drag a puck to change a delay.

use super::theme::*;
use super::{App, Sel};
use crate::model::{DspState, OUTPUTS};
use crate::protocol as p;
use egui::{Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

/// speed of sound at about 20 °C, m/s
pub const SPEED_OF_SOUND: f32 = 343.0;
const ZOOMS: [(&str, f32); 5] = [("Auto", 0.0), ("2 ms", 2.0), ("10 ms", 10.0), ("50 ms", 50.0), ("200 ms", 200.0)];
const SAMPLE_MS: f32 = 1000.0 / p::SAMPLE_RATE;

pub fn ms_to_cm(ms: f32) -> f32 {
    ms * SPEED_OF_SOUND / 10.0
}

/// "34.3 cm" or "1.72 m"
pub fn fmt_dist(cm: f32) -> String {
    if cm.abs() >= 100.0 {
        format!("{:.2} m", cm / 100.0)
    } else {
        format!("{:.1} cm", cm)
    }
}

fn fmt_ms(ms: f32) -> String {
    if ms >= 100.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.2} ms")
    }
}

/// The next "round" time range at or above `x` ms.
fn nice_range(x: f32) -> f32 {
    let max = p::delay_ms_from_raw(p::DELAY_MAX_RAW);
    for v in [1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 30.0, 50.0, 100.0, 200.0, 300.0, 500.0] {
        if v >= x {
            return v;
        }
    }
    max
}

fn tick_step(range: f32) -> f32 {
    let raw = range / 8.0;
    let mag = 10f32.powf(raw.log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if m * mag >= raw {
            return m * mag;
        }
    }
    10.0 * mag
}

fn snap(ms: f32) -> f32 {
    let max = p::delay_ms_from_raw(p::DELAY_MAX_RAW);
    ((ms / SAMPLE_MS).round() * SAMPLE_MS).clamp(0.0, max)
}

impl App {
    pub(super) fn delay_page(&mut self, ui: &mut Ui, s: &mut DspState, o: usize) {
        let full = ui.max_rect();
        let insp_w = 304.0;
        let frame = Rect::from_min_max(full.min, Pos2::new(full.right() - insp_w - 14.0, full.bottom()));
        let insp = Rect::from_min_max(Pos2::new(frame.right() + 14.0, full.top()), full.max);
        let pnt = ui.painter().clone();
        pnt.rect(frame, CornerRadius::same(8), BG0, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);

        // which outputs count when deciding who plays first: routed and not muted
        let live: Vec<usize> = (0..OUTPUTS).filter(|&k| s.outputs[k].matrix != 0 && !s.outputs[k].mute).collect();
        let pool: Vec<usize> = if live.is_empty() { (0..OUTPUTS).collect() } else { live.clone() };
        let first_ms = pool.iter().map(|&k| s.outputs[k].delay_ms).fold(f32::MAX, f32::min);
        let max_ms = (0..OUTPUTS).map(|k| s.outputs[k].delay_ms).fold(0.0, f32::max);

        // time range: zoom choice, or automatic (kept still while dragging)
        let auto = nice_range((max_ms * 1.25).max(1.0));
        let mut range = match self.delay_drag {
            Some((_, r)) => r,
            None if self.delay_zoom == 0 => auto,
            None => ZOOMS[self.delay_zoom].1.max(nice_range(max_ms * 1.02)),
        };

        // header: caption + zoom
        paint_caption(&pnt, Pos2::new(frame.left() + 16.0, frame.top() + 18.0), Align2::LEFT_CENTER, "Time alignment — when each output plays", TEXT3);
        {
            let names: Vec<&str> = ZOOMS.iter().map(|z| z.0).collect();
            let w = 300.0;
            let r = Rect::from_min_size(Pos2::new(frame.right() - w - 12.0, frame.top() + 6.0), Vec2::new(w, 26.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
            if let Some(i) = segmented(&mut child, &names, self.delay_zoom, w, 26.0) {
                self.delay_zoom = i;
            }
        }

        let label_w = 168.0;
        let plot = Rect::from_min_max(Pos2::new(frame.left() + label_w, frame.top() + 64.0), Pos2::new(frame.right() - 28.0, frame.bottom() - 56.0));
        let x_of = |ms: f32, range: f32| plot.left() + (ms / range).clamp(0.0, 1.02) * plot.width();

        // axes: time on top, distance below
        let step = tick_step(range);
        let mut t = 0.0;
        while t <= range + 1e-4 {
            let x = x_of(t, range).round() + 0.5;
            pnt.vline(x, plot.y_range(), Stroke::new(1.0_f32, if t == 0.0 { Color32::from_rgb(0x3c, 0x42, 0x4c) } else { Color32::from_rgb(0x1a, 0x1d, 0x22) }));
            let lbl = if step < 0.1 { format!("{t:.2}") } else if step < 1.0 { format!("{t:.1}") } else { format!("{t:.0}") };
            pnt.text(Pos2::new(x, plot.top() - 12.0), Align2::CENTER_CENTER, lbl, mono(10.5), TEXT3);
            pnt.text(Pos2::new(x, plot.bottom() + 12.0), Align2::CENTER_CENTER, fmt_dist(ms_to_cm(t)), mono(10.0), TEXT4);
            t += step;
        }
        pnt.text(Pos2::new(frame.left() + 32.0, plot.top() - 12.0), Align2::LEFT_CENTER, "time (ms)", regular(10.5), TEXT4);
        pnt.text(Pos2::new(frame.left() + 32.0, plot.bottom() + 12.0), Align2::LEFT_CENTER, "distance", regular(10.5), TEXT4);

        // the "first" line
        if first_ms < f32::MAX {
            let fx = x_of(first_ms, range);
            pnt.extend(egui::Shape::dashed_line(&[Pos2::new(fx, plot.top()), Pos2::new(fx, plot.bottom())], Stroke::new(1.0_f32, OK.gamma_multiply(0.55)), 4.0, 4.0));
        }

        let lane_h = (plot.height() / OUTPUTS as f32).min(84.0);
        let lanes_top = plot.top() + (plot.height() - lane_h * OUTPUTS as f32) / 2.0;
        let shift = ui.input(|i| i.modifiers.shift);
        for k in 0..OUTPUTS {
            let lane = Rect::from_min_size(Pos2::new(frame.left() + 8.0, lanes_top + k as f32 * lane_h), Vec2::new(frame.width() - 16.0, lane_h));
            let track = Rect::from_min_max(Pos2::new(plot.left(), lane.top()), Pos2::new(plot.right(), lane.bottom()));
            let color = OUT_COLORS[k];
            let out = &s.outputs[k];
            let counts = pool.contains(&k);
            let selected = k == o;
            let resp = ui.interact(lane, ui.id().with(("dlane", k)), Sense::click_and_drag());
            let hot = resp.hovered() || self.delay_drag.is_some_and(|d| d.0 == k);
            if selected {
                pnt.rect_filled(lane.shrink2(Vec2::new(0.0, 3.0)), CornerRadius::same(6), BG2);
            } else if hot {
                pnt.rect_filled(lane.shrink2(Vec2::new(0.0, 3.0)), CornerRadius::same(6), Color32::from_rgb(0x16, 0x19, 0x1d));
            }
            // label column
            let cy = lane.center().y;
            pnt.circle_filled(Pos2::new(lane.left() + 12.0, cy - 8.0), 4.5, if counts { color } else { color.gamma_multiply(0.35) });
            let t = pnt.text(Pos2::new(lane.left() + 24.0, cy - 8.0), Align2::LEFT_CENTER, format!("Out {}", k + 1), semibold(13.0), if counts { TEXT } else { TEXT3 });
            if !out.name.is_empty() {
                pnt.text(Pos2::new(t.right() + 6.0, cy - 8.0), Align2::LEFT_CENTER, &out.name, regular(12.5), TEXT3);
            }
            let first = counts && (out.delay_ms - first_ms).abs() < SAMPLE_MS * 0.5;
            let rel = out.delay_ms - first_ms;
            if !counts {
                pnt.text(Pos2::new(lane.left() + 24.0, cy + 10.0), Align2::LEFT_CENTER, if out.matrix == 0 { "no source" } else { "muted" }, regular(11.0), TEXT4);
            } else if first {
                let g = pnt.layout_no_wrap("plays first".into(), semibold(10.5), OK);
                let br = Rect::from_min_size(Pos2::new(lane.left() + 22.0, cy + 2.0), g.size() + Vec2::new(14.0, 5.0));
                pnt.rect_filled(br, CornerRadius::same(8), OK.gamma_multiply(0.16));
                pnt.galley(br.min + Vec2::new(7.0, 2.5), g, OK);
            } else {
                pnt.text(Pos2::new(lane.left() + 24.0, cy + 10.0), Align2::LEFT_CENTER, format!("+{} after", fmt_ms(rel)), mono(11.0), TEXT2);
            }

            // track: bar from 0 to the delay
            let ty = cy;
            pnt.hline(track.x_range(), ty, Stroke::new(2.0_f32, BG3));
            let px = x_of(out.delay_ms, range);
            let fill = if counts { color } else { TEXT4 };
            pnt.rect_filled(Rect::from_min_max(Pos2::new(track.left(), ty - 2.0), Pos2::new(px, ty + 2.0)), CornerRadius::same(2), fill.gamma_multiply(0.55));
            // relative span from the first output (bracket)
            if counts && !first && first_ms < f32::MAX {
                let fx = x_of(first_ms, range);
                let y = ty + 14.0;
                pnt.hline(fx..=px, y, Stroke::new(1.0_f32, TEXT4));
                pnt.vline(fx, (y - 3.0)..=(y + 3.0), Stroke::new(1.0_f32, TEXT4));
                pnt.vline(px, (y - 3.0)..=(y + 3.0), Stroke::new(1.0_f32, TEXT4));
            }
            // puck
            let puck = Rect::from_center_size(Pos2::new(px, ty), Vec2::new(12.0, (lane_h - 30.0).clamp(20.0, 34.0)));
            pnt.rect(puck, CornerRadius::same(4), if hot { fill } else { fill.gamma_multiply(0.85) }, Stroke::new(if selected { 2.0_f32 } else { 1.0 }, if selected { TEXT } else { BG0 }), StrokeKind::Outside);
            pnt.hline((puck.left() + 3.0)..=(puck.right() - 3.0), ty, Stroke::new(1.0_f32, BG0));
            // value next to the puck (flips to the left near the right edge)
            let txt = format!("{}  ·  {}", fmt_ms(out.delay_ms), fmt_dist(ms_to_cm(out.delay_ms)));
            let g = pnt.layout_no_wrap(txt, mono(11.0), if hot || selected { TEXT } else { TEXT2 });
            let right = px + 14.0 + g.size().x < track.right();
            let gx = if right { px + 12.0 } else { px - 12.0 - g.size().x };
            pnt.galley(Pos2::new(gx, ty - 10.0 - g.size().y), g, TEXT);

            // interaction
            if resp.drag_started() {
                self.delay_drag = Some((k, range));
                self.sel = Sel::Out(k);
            }
            if resp.dragged() && self.delay_drag.is_some_and(|d| d.0 == k) {
                let dx = resp.drag_delta().x;
                if dx != 0.0 {
                    let per_px = range / plot.width();
                    let cur = s.outputs[k].delay_ms;
                    let mut nv = cur + dx * per_px * if shift { 0.1 } else { 1.0 };
                    if (snap(nv) - cur).abs() < 1e-6 && shift {
                        nv = cur + SAMPLE_MS * dx.signum();
                    }
                    let nv = snap(nv);
                    s.outputs[k].delay_ms = nv;
                    // let the range grow when the puck reaches the right edge
                    if nv > range * 0.96 {
                        range = nice_range(nv * 1.3);
                        self.delay_drag = Some((k, range));
                    }
                    self.touch(format!("delay{k}"));
                }
            }
            if resp.drag_stopped() {
                self.delay_drag = None;
            }
            if resp.clicked() {
                self.sel = Sel::Out(k);
            }
            if resp.double_clicked() && puck.expand(8.0).contains(resp.interact_pointer_pos().unwrap_or_default()) {
                s.outputs[k].delay_ms = 0.0;
                self.touch(format!("delay{k}"));
            }
            if resp.hovered() {
                let dy = ui.input(|i| i.raw_scroll_delta.y);
                if dy != 0.0 {
                    let n = if shift { 10.0 } else { 1.0 };
                    s.outputs[k].delay_ms = snap(s.outputs[k].delay_ms + dy.signum() * n * SAMPLE_MS);
                    self.touch(format!("delay{k}"));
                }
                ui.ctx().set_cursor_icon(if self.delay_drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::ResizeHorizontal });
            }
            resp.on_hover_text("Drag to change the delay (Shift = fine) · wheel = 1 sample (Shift = 10) · double-click the marker = 0");
        }
        pnt.text(
            Pos2::new(frame.left() + 16.0, frame.bottom() - 16.0),
            Align2::LEFT_CENTER,
            "The output with the least delay plays first. Delay the speaker nearest to you by the difference in distance, so all arrive together.",
            regular(11.0),
            TEXT4,
        );

        // ---- inspector
        pnt.rect(insp, CornerRadius::same(8), BG2, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(insp.shrink(14.0)));
        let ui = &mut child;
        egui::ScrollArea::vertical().id_salt("delay-insp").auto_shrink([false, false]).show(ui, |ui| self.delay_inspector(ui, s, o, first_ms));
    }

    fn delay_inspector(&mut self, ui: &mut Ui, s: &mut DspState, o: usize, first_ms: f32) {
        let color = OUT_COLORS[o];
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 22.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 5.0, color);
            ui.label(egui::RichText::new(format!("Out {}", o + 1)).font(semibold(15.0)));
            ui.label(egui::RichText::new(&s.outputs[o].name).color(TEXT3).size(13.0));
        });
        ui.add_space(4.0);
        let max_ms = p::delay_ms_from_raw(p::DELAY_MAX_RAW);
        let os = &mut s.outputs[o];
        let mut ch = false;
        field_row(ui, "Time", |ui| {
            ch |= ui.add_sized([FIELD_W, 26.0], dv(&mut os.delay_ms).range(0.0..=max_ms).speed(0.01).fixed_decimals(3).suffix(" ms")).changed();
        });
        let mut cm = ms_to_cm(os.delay_ms);
        field_row(ui, "Distance", |ui| {
            if ui.add_sized([FIELD_W, 26.0], dv(&mut cm).range(0.0..=ms_to_cm(max_ms)).speed(0.3).fixed_decimals(1).suffix(" cm")).changed() {
                os.delay_ms = cm * 10.0 / SPEED_OF_SOUND;
                ch = true;
            }
        });
        let mut smp = p::delay_ms_to_raw(os.delay_ms) as f64;
        field_row(ui, "Samples", |ui| {
            if ui.add_sized([FIELD_W, 26.0], dv(&mut smp).range(0.0..=p::DELAY_MAX_RAW as f64).speed(0.5).fixed_decimals(0).suffix(" @ 48k")).changed() {
                os.delay_ms = p::delay_ms_from_raw(smp.round() as u16);
                ch = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Step").color(TEXT3).size(12.0));
            ui.add_space(4.0);
            for (lbl, d) in [("−1", -SAMPLE_MS), ("+1", SAMPLE_MS), ("−10", -10.0 * SAMPLE_MS), ("+10", 10.0 * SAMPLE_MS)] {
                if flat_button(ui, lbl, false).on_hover_text("samples").clicked() {
                    os.delay_ms = snap(os.delay_ms + d);
                    ch = true;
                }
            }
            if flat_button(ui, "Zero", false).clicked() {
                os.delay_ms = 0.0;
                ch = true;
            }
        });
        if ch {
            self.touch(format!("delay-insp{o}"));
        }
        let rel = s.outputs[o].delay_ms - first_ms;
        if first_ms < f32::MAX && rel > SAMPLE_MS * 0.5 {
            ui.label(egui::RichText::new(format!("Plays {} ({}) after the first output.", fmt_ms(rel), fmt_dist(ms_to_cm(rel)))).color(TEXT2).size(12.0));
        } else if first_ms < f32::MAX {
            ui.label(egui::RichText::new("Plays first.").color(OK).size(12.0));
        }

        ui.add_space(10.0);
        hairline(ui);
        ui.add_space(8.0);
        caption(ui, "Align from speaker distances");
        ui.label(egui::RichText::new("Measure from each speaker to where you listen. The farthest gets no delay; nearer ones wait for it.").color(TEXT3).size(11.5));
        let lk = crate::links::from_masks(s);
        let groups: Vec<String> = (4..8)
            .filter(|&c| lk[c] != 0 && crate::links::members(&lk, c)[0] == c)
            .map(|c| crate::links::members(&lk, c).iter().map(|m| (m - 3).to_string()).collect::<Vec<_>>().join(" + "))
            .collect();
        if !groups.is_empty() {
            ui.label(
                egui::RichText::new(format!(
                    "Out {} linked: the unit gives linked outputs the same delay. Unlink them (Channel page) to align them separately.",
                    groups.join(", Out ")
                ))
                .color(WARN)
                .size(11.5),
            );
        }
        ui.add_space(4.0);
        // two outputs per row, so the button stays in view
        for row in [[0usize, 1], [2, 3]] {
            ui.horizontal(|ui| {
                for k in row {
                    let quiet = s.outputs[k].matrix == 0 || s.outputs[k].mute;
                    let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 26.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, if quiet { TEXT4 } else { OUT_COLORS[k] });
                    ui.label(egui::RichText::new(format!("Out {}", k + 1)).color(if quiet { TEXT4 } else { TEXT2 }).size(12.0));
                    ui.add_sized([70.0, 26.0], dv(&mut self.spk_dist[k]).range(0.0..=50.0).speed(0.01).fixed_decimals(2).suffix(" m"))
                        .on_hover_text(if quiet { "no source or muted: not counted" } else { "distance from this speaker to the listening place" });
                    ui.add_space(4.0);
                }
            });
        }
        let set: Vec<usize> = (0..OUTPUTS).filter(|&k| self.spk_dist[k] > 0.0).collect();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(set.len() >= 2, |ui| {
                if flat_button(ui, "Set delays", true).on_hover_text("Needs at least two distances").clicked() {
                    let far = set.iter().map(|&k| self.spk_dist[k]).fold(0.0, f32::max);
                    for &k in &set {
                        s.outputs[k].delay_ms = snap((far - self.spk_dist[k]) / SPEED_OF_SOUND * 1000.0);
                    }
                    self.touch("delay-from-distances");
                    self.toast_ok(format!("Delays set for {} outputs from their distances", set.len()));
                }
            });
        });
    }
}
