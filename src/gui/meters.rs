//! Level meters: ballistics (fast rise, steady fall, peak hold), clip latch, history, drawing.
//! Values are on the original editor's meter scale (MECHANICS §9); clip = its top LED (+11).

use super::theme::*;
use crate::link::Levels;
use crate::protocol::{METER_CLIP_DB, METER_FLOOR_DB};
use egui::{Align2, Color32, CornerRadius, Painter, Pos2, Rect, Stroke, Vec2};
use std::collections::VecDeque;

pub const MIN_DB: f32 = -60.0;
pub const MAX_DB: f32 = 15.0;
pub const TICKS: [f32; 9] = [11.0, 6.0, 0.0, -6.0, -12.0, -20.0, -30.0, -40.0, -60.0];
const FALL_DB_PER_S: f32 = 26.0;
const HOLD_S: f64 = 1.6;
const HISTORY_S: f64 = 10.0;
const HISTORY_STEP: f64 = 0.05;

/// 0..1 position of a level on the meter: the top 50 dB get 85 % of the height.
pub fn pos(db: f32) -> f32 {
    let db = db.clamp(MIN_DB, MAX_DB);
    let knee = -35.0;
    if db >= knee {
        0.15 + 0.85 * (db - knee) / (MAX_DB - knee)
    } else {
        0.15 * (db - MIN_DB) / (knee - MIN_DB)
    }
}

#[derive(Clone)]
pub struct Meter {
    pub disp: f32,
    pub peak: f32,
    peak_t: f64,
    /// highest level since the last reset (shown as a number)
    pub max: f32,
    pub clip: bool,
    pub hist: VecDeque<f32>,
}

impl Default for Meter {
    fn default() -> Self {
        Self { disp: METER_FLOOR_DB, peak: METER_FLOOR_DB, peak_t: 0.0, max: METER_FLOOR_DB, clip: false, hist: VecDeque::new() }
    }
}

impl Meter {
    pub fn reset(&mut self) {
        self.clip = false;
        self.max = self.disp;
        self.peak = self.disp;
    }
}

pub struct Meters {
    pub ch: [Meter; 8],
    pub live: bool,
    pub simulated: bool,
    pub limit: u8,
    last_t: f64,
    hist_t: f64,
}

impl Default for Meters {
    fn default() -> Self {
        Self { ch: Default::default(), live: false, simulated: false, limit: 0, last_t: 0.0, hist_t: 0.0 }
    }
}

impl Meters {
    pub fn update(&mut self, l: &Levels, online: bool, now: f64) {
        let dt = (now - self.last_t).clamp(0.0, 0.25) as f32;
        self.last_t = now;
        self.live = online && l.live();
        self.simulated = l.simulated;
        self.limit = if self.live { l.limit } else { 0 };
        let rise = 1.0 - (-dt / 0.025).exp();
        let take_hist = now - self.hist_t >= HISTORY_STEP;
        if take_hist {
            self.hist_t = now;
        }
        for (k, m) in self.ch.iter_mut().enumerate() {
            let target = if self.live { l.db[k] } else { METER_FLOOR_DB };
            if target > m.disp {
                m.disp += (target - m.disp) * rise;
                if target - m.disp < 0.05 {
                    m.disp = target;
                }
            } else {
                m.disp = (m.disp - FALL_DB_PER_S * dt).max(target);
            }
            if self.live && target >= METER_CLIP_DB {
                m.clip = true;
            }
            if m.disp >= m.peak {
                m.peak = m.disp;
                m.peak_t = now;
            } else if now - m.peak_t > HOLD_S {
                m.peak = (m.peak - FALL_DB_PER_S * 0.6 * dt).max(m.disp);
            }
            if self.live {
                m.max = m.max.max(target);
            }
            if take_hist {
                m.hist.push_back(m.disp);
                while m.hist.len() > (HISTORY_S / HISTORY_STEP) as usize {
                    m.hist.pop_front();
                }
            }
        }
    }
}

pub fn level_color(db: f32) -> Color32 {
    if db >= METER_CLIP_DB {
        DANGER
    } else if db >= 6.0 {
        Color32::from_rgb(0xe8, 0x7a, 0x3c)
    } else if db >= 0.0 {
        WARN
    } else {
        Color32::from_rgb(0x4f, 0xbf, 0x86)
    }
}

/// Bar meter inside `rect` (clip light on top). Returns the rect of the clip light.
pub fn draw_bar(p: &Painter, rect: Rect, m: &Meter, live: bool) -> Rect {
    let clip_r = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 5.0));
    p.rect_filled(clip_r, CornerRadius::same(1), if m.clip { DANGER } else { BG3 });
    let track = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 8.0), rect.max);
    p.rect_filled(track, CornerRadius::same(1), BG0);
    let y = |db: f32| track.bottom() - pos(db) * track.height();
    // faint tick marks inside the track
    for t in TICKS {
        p.hline(track.x_range(), y(t).round() + 0.5, Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 8)));
    }
    if live && m.disp > MIN_DB {
        // colour zones: green below 0, amber to +6, orange to clip, red above
        let zones = [(MIN_DB, 0.0), (0.0, 6.0), (6.0, METER_CLIP_DB), (METER_CLIP_DB, MAX_DB)];
        for (lo, hi) in zones {
            if m.disp <= lo {
                break;
            }
            let top = m.disp.min(hi);
            let r = Rect::from_min_max(Pos2::new(track.left(), y(top)), Pos2::new(track.right(), y(lo)));
            p.rect_filled(r, CornerRadius::ZERO, level_color(lo + 0.01));
        }
    }
    if live && m.peak > MIN_DB + 1.0 {
        let py = y(m.peak).round();
        p.hline(track.x_range(), py, Stroke::new(2.0_f32, level_color(m.peak).gamma_multiply(1.1)));
    }
    clip_r
}

/// dB scale next to a meter (labels right-aligned to `x`).
pub fn draw_scale(p: &Painter, track: Rect, x: f32, align_right: bool) {
    let track = Rect::from_min_max(Pos2::new(track.left(), track.top() + 8.0), track.max);
    for t in TICKS {
        let y = track.bottom() - pos(t) * track.height();
        let s = if t > 0.0 { format!("+{t:.0}") } else { format!("{t:.0}").replace('-', "\u{2212}") };
        let (pos2, al) = if align_right { (Pos2::new(x, y), Align2::RIGHT_CENTER) } else { (Pos2::new(x, y), Align2::LEFT_CENTER) };
        p.text(pos2, al, s, mono(9.0), if t == 0.0 { TEXT2 } else { TEXT4 });
    }
}

pub fn fmt_level(db: f32) -> String {
    if db <= MIN_DB {
        "\u{2212}\u{221e}".into()
    } else {
        fmt_signed(db, 1)
    }
}
