//! Live page: every channel's level as a big fader with its meter, plus mute and solo. For use
//! after the setup is done (no EQ, delay or dynamics here), on a laptop at the desk or on stage.

use super::console::{fader_db, fader_pos};
use super::meters::{draw_bar, draw_scale, fmt_level};
use super::theme::*;
use super::App;
use crate::model::{DspState, INPUTS, OUTPUTS};
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

impl App {
    pub(super) fn live_page(&mut self, ui: &mut Ui, s: &mut DspState) {
        let full = ui.max_rect();
        let p = ui.painter().clone();

        // header
        let hy = full.top() + 16.0;
        let t = p.text(Pos2::new(full.left(), hy), Align2::LEFT_CENTER, "Live", semibold(19.0), TEXT);
        p.text(
            Pos2::new(t.right() + 14.0, hy + 1.0),
            Align2::LEFT_CENTER,
            "Levels, mute and solo. Drag a fader, or touch it and use ↑ ↓ (Shift = 0.1 dB). Click a level to type it.",
            regular(12.5),
            TEXT3,
        );
        if self.meters.ch.iter().any(|c| c.clip) {
            let r = p.text(Pos2::new(full.right(), hy), Align2::RIGHT_CENTER, "Clear clip lights", regular(12.0), TEXT2);
            let resp = ui.interact(r.expand(4.0), ui.id().with("live-clear"), Sense::click());
            if resp.hovered() {
                p.hline(r.x_range(), r.bottom() + 1.0, Stroke::new(1.0_f32, TEXT3));
            }
            if resp.clicked() {
                for c in self.meters.ch.iter_mut() {
                    c.reset();
                }
            }
        }

        // eight columns: inputs | outputs
        let top = full.top() + 40.0;
        let group_gap = 28.0;
        let gap = 10.0;
        let col_w = ((full.width() - group_gap - 6.0 * gap) / 8.0).floor().min(170.0);
        let used = 8.0 * col_w + 6.0 * gap + group_gap;
        let x0 = full.left() + ((full.width() - used) / 2.0).max(0.0);
        let col_x = |ch: usize| x0 + ch as f32 * (col_w + gap) + if ch >= INPUTS { group_gap - gap } else { 0.0 };
        paint_caption(&p, Pos2::new(col_x(0) + 2.0, top + 6.0), Align2::LEFT_CENTER, "Inputs", TEXT3);
        paint_caption(&p, Pos2::new(col_x(INPUTS) + 2.0, top + 6.0), Align2::LEFT_CENTER, "Outputs", TEXT3);
        let sep_x = col_x(INPUTS) - group_gap / 2.0;
        p.vline(sep_x, (top + 22.0)..=(full.bottom() - 4.0), Stroke::new(1.0_f32, LINE));
        for ch in 0..INPUTS + OUTPUTS {
            let r = Rect::from_min_max(Pos2::new(col_x(ch), top + 18.0), Pos2::new(col_x(ch) + col_w, full.bottom()));
            self.live_column(ui, s, ch, r);
        }
    }

    fn live_column(&mut self, ui: &mut Ui, s: &mut DspState, ch: usize, r: Rect) {
        let is_out = ch >= INPUTS;
        let o = ch.wrapping_sub(INPUTS);
        let color = if is_out { OUT_COLORS[o] } else { IN_COLOR };
        let (gain, muted, name) = if is_out {
            (s.outputs[o].gain_db, s.outputs[o].mute, s.outputs[o].name.clone())
        } else {
            (s.inputs[ch].gain_db, s.inputs[ch].mute, s.inputs[ch].name.clone())
        };
        let p = ui.painter().clone();
        let keyed = self.key_fader == Some(ch);
        p.rect(r, CornerRadius::same(10), if keyed { BG2 } else { BG1 }, Stroke::new(1.0_f32, if keyed { color.gamma_multiply(0.6) } else { LINE }), StrokeKind::Inside);
        p.hline((r.left() + 10.0)..=(r.right() - 10.0), r.top() + 1.5, Stroke::new(3.0_f32, color.gamma_multiply(if muted { 0.3 } else { 0.8 })));

        // name
        let id = if is_out { format!("{}", o + 1) } else { format!("{}", (b'A' + ch as u8) as char) };
        let t = p.text(Pos2::new(r.left() + 12.0, r.top() + 20.0), Align2::LEFT_CENTER, &id, semibold(15.0), color);
        let shown = if name.trim().is_empty() { super::ch_name(ch) } else { name };
        let max_w = r.right() - 10.0 - (t.right() + 8.0);
        let galley = ui.painter().layout(shown, semibold(14.0), TEXT, f32::INFINITY);
        let clip = Rect::from_min_max(Pos2::new(t.right() + 8.0, r.top() + 8.0), Pos2::new(t.right() + 8.0 + max_w, r.top() + 32.0));
        p.with_clip_rect(clip).galley(Pos2::new(clip.left(), r.top() + 20.0 - galley.size().y / 2.0), galley, TEXT);

        // level readout: click to type
        let ry = r.top() + 52.0;
        let rd = Rect::from_center_size(Pos2::new(r.center().x, ry), Vec2::new(r.width() - 20.0, 30.0));
        let mut new_gain: Option<f32> = None;
        let editing = self.live_edit.as_ref().filter(|e| e.0 == ch).map(|e| e.1.clone());
        if let Some(mut buf) = editing {
            let te_id = ui.id().with(("live-edit", ch));
            let te = egui::TextEdit::singleline(&mut buf).id(te_id).font(mono(20.0)).horizontal_align(egui::Align::Center).desired_width(rd.width());
            let resp = ui.put(rd, te);
            if !resp.has_focus() && self.live_edit_new {
                resp.request_focus();
            }
            self.live_edit_new = false;
            let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
            if esc {
                self.live_edit = None;
            } else if enter || resp.lost_focus() {
                if let Some(v) = parse_num(&buf) {
                    new_gain = Some(((v as f32).clamp(-60.0, 12.0) * 10.0).round() / 10.0);
                }
                self.live_edit = None;
            } else {
                self.live_edit = Some((ch, buf));
            }
        } else {
            let txt = if muted { "muted".to_string() } else { format!("{} dB", fmt_signed(gain, 1)) };
            let resp = ui.interact(rd, ui.id().with(("live-read", ch)), Sense::click());
            if resp.hovered() {
                p.rect_filled(rd, CornerRadius::same(6), BG3);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            p.text(rd.center(), Align2::CENTER_CENTER, txt, mono(20.0), if muted { MUTE } else { TEXT });
            if resp.clicked() {
                self.live_edit = Some((ch, format!("{gain:.1}")));
                self.live_edit_new = true;
            }
            resp.on_hover_text("Click to type a level (−60 … +12 dB; comma or point)");
        }

        // peak hold
        let m = self.meters.ch[ch].clone();
        let peak_txt = if self.meters.live { format!("peak {}", fmt_level(m.max)) } else { "no meter".into() };
        let pr = p.text(Pos2::new(r.center().x, ry + 24.0), Align2::CENTER_CENTER, &peak_txt, mono(11.5), if m.clip { DANGER } else if m.max >= 0.0 { WARN } else { TEXT3 });
        if ui.interact(pr.expand(3.0), ui.id().with(("live-peak", ch)), Sense::click()).on_hover_text("Click to reset").clicked() {
            self.meters.ch[ch].reset();
        }

        // fader + meter
        let buttons_h = 50.0;
        let body = Rect::from_min_max(Pos2::new(r.left(), ry + 40.0), Pos2::new(r.right(), r.bottom() - buttons_h));
        let mw = (r.width() * 0.12).clamp(10.0, 18.0);
        let mr = Rect::from_min_max(Pos2::new(r.right() - 14.0 - mw, body.top()), Pos2::new(r.right() - 14.0, body.bottom()));
        let clip_r = draw_bar(&p, mr, &m, self.meters.live);
        if muted {
            p.rect_filled(mr, CornerRadius::ZERO, Color32::from_black_alpha(110));
        }
        draw_scale(&p, mr, mr.left() - 6.0, true);
        if ui.interact(clip_r.union(mr).expand(3.0), ui.id().with(("live-meter", ch)), Sense::click()).clicked() {
            self.meters.ch[ch].reset();
        }

        let cx = r.left() + (mr.left() - 30.0 - r.left()) / 2.0 + 4.0;
        let track = Rect::from_min_max(Pos2::new(cx - 3.0, body.top() + 14.0), Pos2::new(cx + 3.0, body.bottom() - 6.0));
        p.rect_filled(track, CornerRadius::same(3), BG0);
        let y_of = |db: f32| track.bottom() - fader_pos(db) * track.height();
        for (db, label) in [(12.0, "+12"), (6.0, "+6"), (0.0, "0"), (-6.0, "−6"), (-10.0, "−10"), (-20.0, "−20"), (-40.0, "−40"), (-60.0, "−60")] {
            let y = y_of(db).round() + 0.5;
            let strong = db == 0.0;
            p.hline((cx - 18.0)..=(cx - 9.0), y, Stroke::new(1.0_f32, if strong { TEXT2 } else { TEXT4 }));
            p.text(Pos2::new(cx - 21.0, y), Align2::RIGHT_CENTER, label, regular(10.0), if strong { TEXT2 } else { TEXT4 });
        }
        let ty = y_of(gain);
        p.rect_filled(Rect::from_min_max(Pos2::new(track.left(), ty), track.max), CornerRadius::same(3), if muted { TEXT4 } else { color.gamma_multiply(0.5) });
        let thumb_w = (r.width() * 0.42).clamp(34.0, 56.0);
        let thumb = Rect::from_center_size(Pos2::new(cx, ty), Vec2::new(thumb_w, 22.0));
        let hit = Rect::from_min_max(Pos2::new(cx - thumb_w / 2.0 - 6.0, track.top() - 12.0), Pos2::new(cx + thumb_w / 2.0 + 6.0, track.bottom() + 12.0));
        let resp = ui.interact(hit, ui.id().with(("live-fader", ch)), Sense::click_and_drag());
        let hot = resp.hovered() || resp.dragged();
        p.rect(thumb, CornerRadius::same(4), if hot { Color32::from_rgb(0x4a, 0x51, 0x5c) } else { BG4 }, Stroke::new(1.0_f32, if hot { TEXT3 } else { LINE2 }), StrokeKind::Inside);
        p.hline((thumb.left() + 6.0)..=(thumb.right() - 6.0), ty, Stroke::new(2.0_f32, if muted { TEXT3 } else { TEXT }));
        if keyed {
            p.rect_stroke(thumb.expand(3.0), CornerRadius::same(6), Stroke::new(1.5_f32, color), StrokeKind::Outside);
        }
        if resp.drag_started() || resp.clicked() {
            self.key_fader = Some(ch);
        }
        if resp.drag_started() {
            self.fader_acc = Some((ch, fader_pos(gain)));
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
        if keyed && self.live_edit.is_none() {
            if let Some(g) = self.fader_keys(ui, gain) {
                new_gain = Some(g);
            }
        }
        resp.on_hover_text("Drag (Shift = fine) · wheel ±0.5 dB · double-click 0 dB · after touching: ↑/↓ ±0.5 dB, Shift ±0.1, Page Up/Down ±3 dB");
        if let Some(g) = new_gain {
            self.touch(format!("gain{ch}"));
            if is_out {
                s.outputs[o].gain_db = g;
            } else {
                s.inputs[ch].gain_db = g;
            }
        }

        // mute / solo
        let by = r.bottom() - buttons_h / 2.0;
        let n = if is_out { 2.0 } else { 1.0 };
        let bw = ((r.width() - 24.0 - (n - 1.0) * 8.0) / n).min(70.0);
        let total = n * bw + (n - 1.0) * 8.0;
        let mut bx = r.center().x - total / 2.0;
        let mut place = |ui: &mut Ui| {
            let rect = Rect::from_min_size(Pos2::new(bx, by - 15.0), Vec2::new(bw, 30.0));
            bx += bw + 8.0;
            ui.new_child(egui::UiBuilder::new().max_rect(rect))
        };
        let mut c = place(ui);
        if console_button(&mut c, "Mute", muted, MUTE, Vec2::new(bw, 30.0), "Mute this channel").clicked() {
            self.touch(format!("mute{ch}"));
            if is_out {
                s.outputs[o].mute = !muted;
                if self.solo.is_some_and(|x| x.0 == o) && s.outputs[o].mute {
                    self.solo = None;
                }
            } else {
                s.inputs[ch].mute = !muted;
            }
        }
        if is_out {
            let mut c = place(ui);
            let soloed = self.solo.is_some_and(|x| x.0 == o);
            if console_button(&mut c, "Solo", soloed, SOLO, Vec2::new(bw, 30.0), "Listen to this output only (press again to end)").clicked() {
                self.toggle_solo(s, o);
            }
        }
    }
}
