//! Predicted frequency response of an output channel (PEQ + crossover + gain), computed with
//! standard biquad formulas at 48 kHz. Used by the graphs and by AI agents to plan corrections.

use crate::model::{Output, PeqBand, XFilter};
use crate::protocol::SAMPLE_RATE;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    pub b: [f64; 3],
    pub a: [f64; 3],
}

impl Biquad {
    fn norm(b: [f64; 3], a: [f64; 3]) -> Self {
        Self { b: [b[0] / a[0], b[1] / a[0], b[2] / a[0]], a: [1.0, a[1] / a[0], a[2] / a[0]] }
    }

    /// Complex response at `f` Hz → (magnitude, phase radians).
    pub fn at(&self, f: f64) -> (f64, f64) {
        let w = 2.0 * PI * f / SAMPLE_RATE as f64;
        let (c1, s1, c2, s2) = (w.cos(), -w.sin(), (2.0 * w).cos(), -(2.0 * w).sin());
        let nr = self.b[0] + self.b[1] * c1 + self.b[2] * c2;
        let ni = self.b[1] * s1 + self.b[2] * s2;
        let dr = 1.0 + self.a[1] * c1 + self.a[2] * c2;
        let di = self.a[1] * s1 + self.a[2] * s2;
        let mag = ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt();
        (mag, ni.atan2(nr) - di.atan2(dr))
    }
}

fn w0(f: f64) -> (f64, f64) {
    let w = 2.0 * PI * f.clamp(1.0, SAMPLE_RATE as f64 * 0.49) / SAMPLE_RATE as f64;
    (w.cos(), w.sin())
}

pub fn lowpass(f: f64, q: f64) -> Biquad {
    let (c, s) = w0(f);
    let al = s / (2.0 * q);
    Biquad::norm([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al])
}
pub fn highpass(f: f64, q: f64) -> Biquad {
    let (c, s) = w0(f);
    let al = s / (2.0 * q);
    Biquad::norm([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al])
}
pub fn lowpass1(f: f64) -> Biquad {
    let k = (PI * f.clamp(1.0, 23_000.0) / SAMPLE_RATE as f64).tan();
    Biquad::norm([k, k, 0.0], [k + 1.0, k - 1.0, 0.0])
}
pub fn highpass1(f: f64) -> Biquad {
    let k = (PI * f.clamp(1.0, 23_000.0) / SAMPLE_RATE as f64).tan();
    Biquad::norm([1.0, -1.0, 0.0], [k + 1.0, k - 1.0, 0.0])
}
pub fn allpass1(f: f64) -> Biquad {
    let k = (PI * f.clamp(1.0, 23_000.0) / SAMPLE_RATE as f64).tan();
    Biquad::norm([k - 1.0, k + 1.0, 0.0], [k + 1.0, k - 1.0, 0.0])
}
pub fn allpass2(f: f64, q: f64) -> Biquad {
    let (c, s) = w0(f);
    let al = s / (2.0 * q);
    Biquad::norm([1.0 - al, -2.0 * c, 1.0 + al], [1.0 + al, -2.0 * c, 1.0 - al])
}
pub fn peak(f: f64, q: f64, db: f64) -> Biquad {
    let (c, s) = w0(f);
    let a = 10f64.powf(db / 40.0);
    let al = s / (2.0 * q);
    Biquad::norm([1.0 + al * a, -2.0 * c, 1.0 - al * a], [1.0 + al / a, -2.0 * c, 1.0 - al / a])
}
pub fn shelf(f: f64, q: f64, db: f64, high: bool) -> Biquad {
    let (c, s) = w0(f);
    let a = 10f64.powf(db / 40.0);
    let al = s / (2.0 * q);
    let sa = 2.0 * a.sqrt() * al;
    if high {
        Biquad::norm(
            [a * ((a + 1.0) + (a - 1.0) * c + sa), -2.0 * a * ((a - 1.0) + (a + 1.0) * c), a * ((a + 1.0) + (a - 1.0) * c - sa)],
            [(a + 1.0) - (a - 1.0) * c + sa, 2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - sa],
        )
    } else {
        Biquad::norm(
            [a * ((a + 1.0) - (a - 1.0) * c + sa), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - sa)],
            [(a + 1.0) + (a - 1.0) * c + sa, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - sa],
        )
    }
}

pub fn band_biquads(b: &PeqBand) -> Vec<Biquad> {
    if b.bypass {
        return vec![];
    }
    let (f, q, g) = (b.freq_hz as f64, b.q as f64, b.gain_db as f64);
    match b.kind {
        0 => vec![peak(f, q, g)],
        1 => vec![shelf(f, q.min(4.0), g, false)],
        2 => vec![shelf(f, q.min(4.0), g, true)],
        3 => vec![lowpass(f, q)],
        4 => vec![highpass(f, q)],
        5 => vec![allpass1(f)],
        _ => vec![allpass2(f, q)],
    }
}

/// Crossover filter sections. `(order1?, [Q of each 2nd-order section], fc scale)`.
fn slope_sections(slope: u8) -> (bool, &'static [f64], f64) {
    match slope {
        1 | 2 => (true, &[], 1.0),
        3 => (false, &[0.7071], 1.0),
        4 => (false, &[0.5773], 1.272),
        5 => (false, &[0.5], 1.0),
        6 => (true, &[1.0], 1.0),
        7 => (true, &[0.6910], 1.405),
        8 => (false, &[0.5412, 1.3066], 1.0),
        9 => (false, &[0.5219, 0.8055], 1.419),
        10 => (false, &[0.7071, 0.7071], 1.0),
        _ => (false, &[], 1.0),
    }
}

pub fn xover_biquads(x: &XFilter, high_pass: bool) -> Vec<Biquad> {
    if x.slope == 0 {
        return vec![];
    }
    let (first, qs, scale) = slope_sections(x.slope);
    let f = x.freq_hz as f64;
    let mut v = Vec::new();
    if first {
        v.push(if high_pass { highpass1(f) } else { lowpass1(f) });
    }
    for &q in qs {
        // Bessel sections are frequency-scaled so the −3 dB point sits near fc.
        let fc = if high_pass { f / scale } else { f * scale };
        v.push(if high_pass { highpass(fc, q) } else { lowpass(fc, q) });
    }
    v
}

pub fn output_biquads(o: &Output) -> Vec<Biquad> {
    let mut v = xover_biquads(&o.lowcut, true);
    v.extend(xover_biquads(&o.highcut, false));
    if !o.eq_bypass {
        for b in &o.peq {
            v.extend(band_biquads(b));
        }
    }
    v
}

/// Log-spaced frequencies from 20 Hz to 20 kHz.
pub fn freq_axis(points: usize) -> Vec<f64> {
    let n = points.clamp(8, 2000);
    (0..n).map(|i| 20.0 * 1000f64.powf(i as f64 / (n - 1) as f64)).collect()
}

/// (freq, dB, phase°) for an output, including channel gain, mute and polarity.
pub fn output_response(o: &Output, points: usize, include_gain: bool) -> Vec<(f64, f64, f64)> {
    let qs = output_biquads(o);
    freq_axis(points)
        .into_iter()
        .map(|f| {
            let (mut m, mut ph) = (1.0, 0.0);
            for q in &qs {
                let (a, p) = q.at(f);
                m *= a;
                ph += p;
            }
            let mut db = 20.0 * m.max(1e-9).log10();
            if include_gain {
                db += o.gain_db as f64;
            }
            if o.phase_invert {
                ph += PI;
            }
            let mut deg = ph.to_degrees() % 360.0;
            if deg > 180.0 {
                deg -= 360.0;
            }
            if deg < -180.0 {
                deg += 360.0;
            }
            (f, db, deg)
        })
        .collect()
}

pub fn band_response_db(b: &PeqBand, f: f64) -> f64 {
    band_biquads(b).iter().map(|q| 20.0 * q.at(f).0.max(1e-9).log10()).sum()
}
