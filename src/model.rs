//! DSP state in physical units, its program-block layout and the frames that set it.
//! Layout and encodings come from MECHANICS.md §5–§7 (checked against the hardware notes).

use crate::protocol::{self as p, cmd, Frame};
use serde::{Deserialize, Serialize};

pub const INPUTS: usize = 4;
pub const OUTPUTS: usize = 4;
pub const BANDS: usize = 7;
pub const PRESETS: usize = 30;
/// preset image: 9 pages of 50 bytes
pub const PROGRAM_LEN: usize = 450;
/// words kept as read from byte 408 to the end (byte 408 is an unknown flag)
pub const TAIL_WORDS: usize = 21;
/// name lengths in the image: inputs 10, outputs 8, preset 14
pub const INPUT_NAME_LEN: usize = 10;
pub const OUTPUT_NAME_LEN: usize = 8;
pub const INPUT_NAMES: [&str; 4] = ["In A", "In B", "In C", "In D"];
pub const OUTPUT_NAMES: [&str; 4] = ["Out 1", "Out 2", "Out 3", "Out 4"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PeqBand {
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
    /// 0 Peak, 1 Low shelf, 2 High shelf, 3 Low-pass, 4 High-pass, 5 All-pass 1, 6 All-pass 2
    pub kind: u8,
    pub bypass: bool,
}

impl Default for PeqBand {
    fn default() -> Self {
        Self { freq_hz: 1000.0, gain_db: 0.0, q: 1.70, kind: 0, bypass: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct XFilter {
    pub freq_hz: f32,
    /// 0 = off, 1..10 = BW6, BL6, BW12, BL12, LR12, BW18, BL18, BW24, BL24, LR24
    pub slope: u8,
}

impl Default for XFilter {
    fn default() -> Self {
        Self { freq_hz: 20.0, slope: 0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Compressor {
    /// index into the 16-step ratio table (0 = 1:1, off)
    pub ratio: u8,
    pub knee_db: u8,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub threshold_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Self { ratio: 0, knee_db: 0, attack_ms: 50.0, release_ms: 500.0, threshold_db: 20.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gate {
    pub attack_ms: f32,
    pub release_ms: f32,
    pub hold_ms: f32,
    pub threshold_db: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Self { attack_ms: 50.0, release_ms: 500.0, hold_ms: 100.0, threshold_db: -90.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub name: String,
    pub gain_db: f32,
    pub mute: bool,
    pub phase_invert: bool,
    pub gate: Gate,
    /// link mask at +22 (bit i = In A..D): alone = own bit, group main = every member's
    /// bit, follower = 0. Changed only through the link commands (see engine/links.rs).
    pub link_mask: u8,
}

impl Default for Input {
    fn default() -> Self {
        Self { name: String::new(), gain_db: 0.0, mute: false, phase_invert: false, gate: Gate::default(), link_mask: 0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    pub name: String,
    pub gain_db: f32,
    pub mute: bool,
    pub phase_invert: bool,
    pub delay_ms: f32,
    /// bit 0 = In A … bit 3 = In D
    pub matrix: u8,
    pub lowcut: XFilter,
    pub highcut: XFilter,
    pub peq: Vec<PeqBand>,
    pub comp: Compressor,
    /// the whole EQ bypassed (command 0x3c; the unit never reports it back)
    pub eq_bypass: bool,
    /// link mask at +72 (bit i = Out 1..4), as for inputs
    pub link_mask: u8,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            name: String::new(),
            gain_db: 0.0,
            mute: false,
            phase_invert: false,
            delay_ms: 0.0,
            matrix: 0,
            lowcut: XFilter { freq_hz: 20.0, slope: 0 },
            highcut: XFilter { freq_hz: 20000.0, slope: 0 },
            peq: default_bands(),
            comp: Compressor::default(),
            eq_bypass: false,
            link_mask: 0,
        }
    }
}

/// The editor's "EQ reset": flat peaks, Q 1.70, at 40 Hz … 10 kHz.
pub fn default_bands() -> Vec<PeqBand> {
    p::EQ_RESET_IDX.iter().map(|&i| PeqBand { freq_hz: p::freq_from_idx(i), ..Default::default() }).collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DspState {
    pub preset_name: String,
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
    /// words from byte 408 to the end of the image (byte 408 is an unknown flag), kept as read
    pub globals: Vec<u16>,
    pub header: [u8; 2],
}

impl Default for DspState {
    fn default() -> Self {
        let inputs =
            (0..INPUTS).map(|i| Input { name: INPUT_NAMES[i].into(), link_mask: 1 << i, ..Default::default() }).collect();
        let outputs = (0..OUTPUTS)
            .map(|o| Output { name: OUTPUT_NAMES[o].into(), matrix: 1 << o, link_mask: 1 << o, ..Default::default() })
            .collect();
        Self { preset_name: "Default".into(), inputs, outputs, globals: vec![0; TAIL_WORDS], header: [0xff, 0] }
    }
}

impl DspState {
    /// Clamp/repair after deserializing user data.
    pub fn normalize(&mut self) {
        self.inputs.resize_with(INPUTS, Input::default);
        self.outputs.resize_with(OUTPUTS, Output::default);
        self.globals.resize(TAIL_WORDS, 0);
        for i in &mut self.inputs {
            i.gain_db = p::gain_from_raw(p::gain_to_raw(i.gain_db));
            norm_gate(&mut i.gate);
            i.name = clean_name(&i.name, INPUT_NAME_LEN);
        }
        for o in &mut self.outputs {
            o.peq.resize_with(BANDS, PeqBand::default);
            o.gain_db = p::gain_from_raw(p::gain_to_raw(o.gain_db));
            o.delay_ms = p::delay_ms_from_raw(p::delay_ms_to_raw(o.delay_ms));
            o.matrix &= 0x0f;
            for f in [&mut o.lowcut, &mut o.highcut] {
                f.freq_hz = p::freq_from_idx(p::freq_to_idx(f.freq_hz));
                f.slope = f.slope.min(10);
            }
            for b in &mut o.peq {
                b.freq_hz = p::freq_from_idx(p::freq_to_idx(b.freq_hz));
                b.gain_db = p::eq_gain_from_idx(p::eq_gain_to_idx(b.gain_db));
                b.kind = b.kind.min(6);
                b.q = p::q_snap(b.q, b.kind);
            }
            o.comp.ratio = o.comp.ratio.min(15);
            o.comp.knee_db = o.comp.knee_db.min(12);
            o.comp.attack_ms = o.comp.attack_ms.clamp(1.0, 999.0).round();
            o.comp.release_ms = o.comp.release_ms.clamp(10.0, 3000.0).round();
            o.comp.threshold_db = p::thr_from_raw(p::thr_to_raw(o.comp.threshold_db));
            o.name = clean_name(&o.name, OUTPUT_NAME_LEN);
        }
        self.preset_name = clean_name(&self.preset_name, 14);
        let mut im: Vec<u8> = self.inputs.iter().map(|i| i.link_mask).collect();
        let mut om: Vec<u8> = self.outputs.iter().map(|o| o.link_mask).collect();
        fix_masks(&mut im);
        fix_masks(&mut om);
        for (i, m) in self.inputs.iter_mut().zip(im) {
            i.link_mask = m;
        }
        for (o, m) in self.outputs.iter_mut().zip(om) {
            o.link_mask = m;
        }
    }

    // ------------------------------------------------------------ program block

    pub fn from_program(b: &[u8]) -> DspState {
        let mut buf = b.to_vec();
        buf.resize(PROGRAM_LEN, 0);
        let u16at = |i: usize| buf[i] as u16 | (buf[i + 1] as u16) << 8;
        let mut s = DspState { header: [buf[0], buf[1]], preset_name: p::name_from_bytes(&buf[2..16]), ..Default::default() };
        for i in 0..INPUTS {
            let o = 16 + i * 24;
            s.inputs[i] = Input {
                name: p::name_from_bytes(&buf[o..o + INPUT_NAME_LEN]),
                gate: Gate {
                    attack_ms: u16at(o + 10) as f32 + 1.0,
                    release_ms: u16at(o + 12) as f32 + 1.0,
                    hold_ms: u16at(o + 14) as f32 + 1.0,
                    threshold_db: p::thr_from_raw(u16at(o + 16)),
                },
                gain_db: p::gain_from_raw(u16at(o + 18)),
                phase_invert: u16at(o + 20) != 0,
                // the unit does not report mute; +22 is the link mask
                mute: false,
                link_mask: buf[o + 22] & 0x0f,
            };
        }
        for k in 0..OUTPUTS {
            let o = 112 + k * 74;
            let mut peq = Vec::with_capacity(BANDS);
            for band in 0..BANDS {
                let b = o + 16 + band * 6;
                // band layout: gain idx u16, freq idx u16, q idx u8, type u8
                // (bypass is command-only and never read back)
                peq.push(PeqBand {
                    gain_db: p::eq_gain_from_idx(u16at(b)),
                    freq_hz: p::freq_from_idx(u16at(b + 2)),
                    q: p::q_from_idx(buf[b + 4]),
                    kind: buf[b + 5].min(6),
                    bypass: false,
                });
            }
            s.outputs[k] = Output {
                name: p::name_from_bytes(&buf[o..o + OUTPUT_NAME_LEN]),
                matrix: (u16at(o + 8) & 0x0f) as u8,
                lowcut: XFilter { freq_hz: p::freq_from_idx(u16at(o + 10)), slope: buf[o + 14].min(10) },
                highcut: XFilter { freq_hz: p::freq_from_idx(u16at(o + 12)), slope: buf[o + 15].min(10) },
                peq,
                comp: Compressor {
                    ratio: buf[o + 58].min(15),
                    knee_db: buf[o + 59].min(12),
                    attack_ms: u16at(o + 60) as f32 + 1.0,
                    release_ms: u16at(o + 62) as f32 + 1.0,
                    threshold_db: p::thr_from_raw(u16at(o + 64)),
                },
                gain_db: p::gain_from_raw(u16at(o + 66)),
                phase_invert: u16at(o + 68) != 0,
                delay_ms: p::delay_ms_from_raw(u16at(o + 70)),
                mute: false,
                eq_bypass: false,
                link_mask: buf[o + 72] & 0x0f,
            };
        }
        s.globals = (0..TAIL_WORDS).map(|g| u16at(408 + g * 2)).collect();
        s
    }

    pub fn to_program(&self) -> Vec<u8> {
        let mut buf = vec![0u8; PROGRAM_LEN];
        let put = |buf: &mut Vec<u8>, i: usize, v: u16| {
            buf[i] = v as u8;
            buf[i + 1] = (v >> 8) as u8;
        };
        buf[0] = self.header[0];
        buf[1] = self.header[1];
        buf[2..16].copy_from_slice(&p::name_bytes(&self.preset_name, 14));
        for (i, inp) in self.inputs.iter().enumerate().take(INPUTS) {
            let o = 16 + i * 24;
            buf[o..o + INPUT_NAME_LEN].copy_from_slice(&p::name_bytes(&inp.name, INPUT_NAME_LEN));
            let g = gate_raw(&inp.gate);
            for (n, v) in g.iter().enumerate() {
                put(&mut buf, o + 10 + n * 2, *v);
            }
            put(&mut buf, o + 18, p::gain_to_raw(inp.gain_db));
            put(&mut buf, o + 20, inp.phase_invert as u16);
            put(&mut buf, o + 22, inp.link_mask as u16);
        }
        for (k, out) in self.outputs.iter().enumerate().take(OUTPUTS) {
            let o = 112 + k * 74;
            buf[o..o + OUTPUT_NAME_LEN].copy_from_slice(&p::name_bytes(&out.name, OUTPUT_NAME_LEN));
            put(&mut buf, o + 8, out.matrix as u16);
            put(&mut buf, o + 10, p::freq_to_idx(out.lowcut.freq_hz));
            put(&mut buf, o + 12, p::freq_to_idx(out.highcut.freq_hz));
            buf[o + 14] = out.lowcut.slope;
            buf[o + 15] = out.highcut.slope;
            for (band, b) in out.peq.iter().enumerate().take(BANDS) {
                let at = o + 16 + band * 6;
                put(&mut buf, at, p::eq_gain_to_idx(b.gain_db));
                put(&mut buf, at + 2, p::freq_to_idx(b.freq_hz));
                buf[at + 4] = p::q_to_idx(b.q);
                buf[at + 5] = b.kind.min(6);
            }
            let c = comp_raw(&out.comp);
            buf[o + 58] = c.0;
            buf[o + 59] = c.1;
            put(&mut buf, o + 60, c.2);
            put(&mut buf, o + 62, c.3);
            put(&mut buf, o + 64, c.4);
            put(&mut buf, o + 66, p::gain_to_raw(out.gain_db));
            put(&mut buf, o + 68, out.phase_invert as u16);
            put(&mut buf, o + 70, p::delay_ms_to_raw(out.delay_ms));
            put(&mut buf, o + 72, out.link_mask as u16);
        }
        for (g, v) in self.globals.iter().enumerate().take(TAIL_WORDS) {
            put(&mut buf, 408 + g * 2, *v);
        }
        buf
    }

    // ------------------------------------------------------------ frames

    /// Frames that make the device match `self`, for every value that differs from `old`
    /// (`old = None` → everything).
    pub fn diff_frames(&self, old: Option<&DspState>, id: u8) -> Vec<Frame> {
        let mut f = Vec::new();
        for (i, inp) in self.inputs.iter().enumerate() {
            let prev = old.map(|o| &o.inputs[i]);
            let ch = i as u8;
            if prev.map_or(true, |p| p.name != inp.name) {
                f.push(name_frame(id, ch, &inp.name, INPUT_NAME_LEN));
            }
            if prev.map_or(true, |p| p.gain_db != inp.gain_db) {
                f.push(gain_frame(id, ch, inp.gain_db));
            }
            if prev.map_or(true, |p| p.mute != inp.mute) {
                f.push(Frame::new(id, cmd::MUTE, vec![ch, inp.mute as u8]));
            }
            if prev.map_or(true, |p| p.phase_invert != inp.phase_invert) {
                f.push(Frame::new(id, cmd::PHASE, vec![ch, inp.phase_invert as u8]));
            }
            if prev.map_or(true, |p| p.gate != inp.gate) {
                f.push(gate_frame(id, ch, &inp.gate));
            }
        }
        for (k, out) in self.outputs.iter().enumerate() {
            let prev = old.map(|o| &o.outputs[k]);
            let ch = (k + INPUTS) as u8;
            if prev.map_or(true, |p| p.name != out.name) {
                f.push(name_frame(id, ch, &out.name, OUTPUT_NAME_LEN));
            }
            if prev.map_or(true, |p| p.gain_db != out.gain_db) {
                f.push(gain_frame(id, ch, out.gain_db));
            }
            if prev.map_or(true, |p| p.mute != out.mute) {
                f.push(Frame::new(id, cmd::MUTE, vec![ch, out.mute as u8]));
            }
            if prev.map_or(true, |p| p.phase_invert != out.phase_invert) {
                f.push(Frame::new(id, cmd::PHASE, vec![ch, out.phase_invert as u8]));
            }
            if prev.map_or(true, |p| p.delay_ms != out.delay_ms) {
                let r = p::delay_ms_to_raw(out.delay_ms);
                f.push(Frame::new(id, cmd::DELAY, vec![ch, r as u8, (r >> 8) as u8]));
            }
            if prev.map_or(true, |p| p.matrix != out.matrix) {
                f.push(Frame::new(id, cmd::MATRIX, vec![ch, out.matrix]));
            }
            if prev.map_or(true, |p| p.lowcut != out.lowcut) {
                f.push(xfilter_frame(id, cmd::LOWCUT, ch, &out.lowcut));
            }
            if prev.map_or(true, |p| p.highcut != out.highcut) {
                f.push(xfilter_frame(id, cmd::HIGHCUT, ch, &out.highcut));
            }
            for (b, band) in out.peq.iter().enumerate() {
                if prev.map_or(true, |p| p.peq.get(b) != Some(band)) {
                    f.push(peq_frame(id, ch, b as u8, band));
                }
            }
            if prev.map_or(true, |p| p.comp != out.comp) {
                f.push(comp_frame(id, ch, &out.comp));
            }
            if prev.map_or(out.eq_bypass, |p| p.eq_bypass != out.eq_bypass) {
                f.push(Frame::new(id, cmd::EQ_BYPASS, vec![ch, out.eq_bypass as u8]));
            }
        }
        f
    }
}

/// Repair one kind's link masks: four bits only; a channel with mask 0 that no group
/// main claims (e.g. a file saved before masks were kept) stands alone (own bit).
pub fn fix_masks(m: &mut [u8]) {
    for x in m.iter_mut() {
        *x &= 0x0f;
    }
    for c in 0..m.len() {
        let claimed = (0..m.len()).any(|o| o != c && m[o].count_ones() > 1 && m[o] & (1 << c) != 0);
        if m[c] == 0 && !claimed {
            m[c] = 1 << c;
        }
    }
}

fn clean_name(s: &str, len: usize) -> String {
    s.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(len).collect::<String>().trim().to_string()
}

fn norm_gate(g: &mut Gate) {
    g.attack_ms = g.attack_ms.clamp(1.0, 999.0).round();
    g.release_ms = g.release_ms.clamp(10.0, 3000.0).round();
    g.hold_ms = g.hold_ms.clamp(10.0, 999.0).round();
    g.threshold_db = p::thr_from_raw(p::thr_to_raw(g.threshold_db));
}

fn gate_raw(g: &Gate) -> [u16; 4] {
    [
        (g.attack_ms.round() as i32 - 1).clamp(0, 998) as u16,
        (g.release_ms.round() as i32 - 1).clamp(9, 2999) as u16,
        (g.hold_ms.round() as i32 - 1).clamp(9, 998) as u16,
        p::thr_to_raw(g.threshold_db),
    ]
}

fn comp_raw(c: &Compressor) -> (u8, u8, u16, u16, u16) {
    (
        c.ratio.min(15),
        c.knee_db.min(12),
        (c.attack_ms.round() as i32 - 1).clamp(0, 998) as u16,
        (c.release_ms.round() as i32 - 1).clamp(9, 2999) as u16,
        p::thr_to_raw(c.threshold_db),
    )
}

pub fn gain_frame(id: u8, ch: u8, db: f32) -> Frame {
    let r = p::gain_to_raw(db);
    Frame::new(id, cmd::GAIN, vec![ch, r as u8, (r >> 8) as u8])
}

pub fn name_frame(id: u8, ch: u8, name: &str, len: usize) -> Frame {
    let mut v = vec![ch];
    v.extend(p::name_bytes(name, len));
    Frame::new(id, cmd::CH_NAME, v)
}

pub fn xfilter_frame(id: u8, which: u8, ch: u8, f: &XFilter) -> Frame {
    let i = p::freq_to_idx(f.freq_hz);
    Frame::new(id, which, vec![ch, i as u8, (i >> 8) as u8, f.slope.min(10)])
}

pub fn peq_frame(id: u8, ch: u8, band: u8, b: &PeqBand) -> Frame {
    let fi = p::freq_to_idx(b.freq_hz);
    let gi = p::eq_gain_to_idx(b.gain_db);
    Frame::new(
        id,
        cmd::PEQ,
        // gain first, then frequency (checked against the original editor's band setter)
        vec![
            ch,
            band,
            gi as u8,
            (gi >> 8) as u8,
            fi as u8,
            (fi >> 8) as u8,
            p::q_to_idx(b.q).min(p::q_max_idx(b.kind)),
            b.kind.min(6),
            b.bypass as u8,
        ],
    )
}

pub fn comp_frame(id: u8, ch: u8, c: &Compressor) -> Frame {
    let r = comp_raw(c);
    Frame::new(
        id,
        cmd::COMP,
        vec![ch, r.0, r.1, r.2 as u8, (r.2 >> 8) as u8, r.3 as u8, (r.3 >> 8) as u8, r.4 as u8, (r.4 >> 8) as u8],
    )
}

pub fn gate_frame(id: u8, ch: u8, g: &Gate) -> Frame {
    let mut v = vec![ch];
    for w in gate_raw(g) {
        v.push(w as u8);
        v.push((w >> 8) as u8);
    }
    Frame::new(id, cmd::GATE, v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn program_roundtrip() {
        let mut s = DspState::default();
        s.outputs[2].peq[3].gain_db = -4.5;
        s.outputs[1].delay_ms = 3.0;
        s.inputs[0].gain_db = -6.0;
        s.normalize();
        let back = DspState::from_program(&s.to_program());
        assert_eq!(back, s);
    }

    /// A flat band at ~100 Hz, Q 0.7: gain word first, then the frequency word.
    #[test]
    fn peq_frame_order() {
        let b = PeqBand { freq_hz: p::freq_from_idx(70), gain_db: 0.0, q: p::q_from_idx(10), kind: 4, bypass: false };
        let f = peq_frame(1, 4, 0, &b);
        assert_eq!(f.payload, vec![4, 0, 0x78, 0x00, 0x46, 0x00, 0x0a, 0x04, 0x00]);
    }

    #[test]
    fn mute_is_not_read_back() {
        let mut s = DspState::default();
        s.outputs[0].mute = true;
        s.outputs[0].link_mask = 0b0011;
        s.outputs[1].link_mask = 0;
        let back = DspState::from_program(&s.to_program());
        assert!(!back.outputs[0].mute);
        assert_eq!((back.outputs[0].link_mask, back.outputs[1].link_mask, back.inputs[2].link_mask), (3, 0, 4));
    }

    /// Image offsets from the hardware notes: In A name is 10 bytes, gate times are ms − 1,
    /// level at +18, link mask at +22; Out 1 link mask at 112 + 72.
    #[test]
    fn image_offsets() {
        let mut s = DspState::default();
        s.inputs[0].name = "Turntable1".into();
        s.normalize();
        let b = s.to_program();
        assert_eq!(b.len(), 450);
        assert_eq!(&b[16..26], b"Turntable1");
        assert_eq!((b[26], b[27]), (49, 0)); // gate attack 50 ms
        assert_eq!(u16::from_le_bytes([b[28], b[29]]), 499); // release 500 ms
        assert_eq!(u16::from_le_bytes([b[30], b[31]]), 99); // hold 100 ms
        assert_eq!(u16::from_le_bytes([b[34], b[35]]), 280); // 0 dB
        assert_eq!(b[38], 1);
        assert_eq!(b[112 + 72], 1);
        assert_eq!(u16::from_le_bytes([b[112 + 16 + 2], b[112 + 16 + 3]]), 31); // band 1 at 40 Hz
        assert_eq!(b[112 + 16 + 4], 25); // Q 1.70
    }
}

/// Apply every setting that differs between `before` and `after` onto `cur` (which may have
/// changed meanwhile, e.g. read from the unit); settings this frame did not touch keep `cur`'s value.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub fn merge_changes(before: &DspState, after: &DspState, cur: &mut DspState) {
    fn walk(b: &serde_json::Value, a: &serde_json::Value, c: &mut serde_json::Value) {
        match (b, a) {
            (serde_json::Value::Object(bm), serde_json::Value::Object(am)) => {
                for (k, av) in am {
                    match (bm.get(k), c.get_mut(k)) {
                        (Some(bv), Some(cv)) => walk(bv, av, cv),
                        _ => {
                            if let Some(o) = c.as_object_mut() {
                                o.insert(k.clone(), av.clone());
                            }
                        }
                    }
                }
            }
            (serde_json::Value::Array(ba), serde_json::Value::Array(aa)) if ba.len() == aa.len() && c.as_array().is_some_and(|x| x.len() == aa.len()) => {
                let ca = c.as_array_mut().unwrap();
                for i in 0..aa.len() {
                    walk(&ba[i], &aa[i], &mut ca[i]);
                }
            }
            _ => {
                if a != b {
                    *c = a.clone();
                }
            }
        }
    }
    let (Ok(b), Ok(a), Ok(mut c)) = (serde_json::to_value(before), serde_json::to_value(after), serde_json::to_value(&*cur)) else {
        *cur = after.clone();
        return;
    };
    walk(&b, &a, &mut c);
    if let Ok(n) = serde_json::from_value(c) {
        *cur = n;
    }
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    #[test]
    fn merge_keeps_changes_made_meanwhile() {
        let before = DspState::default();
        // this frame changed Out 1's gain
        let mut after = before.clone();
        after.outputs[0].gain_db = -6.0;
        // meanwhile the unit was read: Out 3 delay and In A name differ
        let mut cur = before.clone();
        cur.outputs[2].delay_ms = 1.5;
        cur.inputs[0].name = "Music".into();
        merge_changes(&before, &after, &mut cur);
        assert_eq!(cur.outputs[0].gain_db, -6.0);
        assert_eq!(cur.outputs[2].delay_ms, 1.5);
        assert_eq!(cur.inputs[0].name, "Music");
    }
}
