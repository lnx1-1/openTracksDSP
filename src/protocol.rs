//! Wire protocol of the 4x4 mini DSP (see MECHANICS.md §2–§7).
//! Follows the hardware-verified notes (Docs/NOTIZEN.md, Docs/minidsp_hid.lua);
//! no code was copied from the original editor or other projects.

pub const VID: u16 = 0x0168;
pub const PID: u16 = 0x0821;
pub const HID_REPORT: usize = 64;

pub mod cmd {
    /// reply to most set commands (after SET_NAME it echoes `[01, 14-byte name]`)
    pub const ACK: u8 = 0x01;
    /// GET_STATUS → one byte (0x1e on the Mini)
    pub const HELLO: u8 = 0x10;
    /// INIT_DONE, sent after every full or partial read
    pub const END_SYNC: u8 = 0x12;
    /// GET_VERSION → ASCII, e.g. "4x4MINI V010"
    pub const INFO: u8 = 0x13;
    /// GET_CURRENT_PRESET → active preset 1..30, 0 = none
    pub const CUR_PRESET: u8 = 0x14;
    /// RECALL_PRESET [1..30]
    pub const RECALL: u8 = 0x20;
    /// STORE_PRESET [1..30] (after SET_NAME)
    pub const STORE_SLOT: u8 = 0x21;
    /// GET_PRESET_TABLE → 30 bytes, index 0..29: 0xff used, 0x00 empty
    pub const STATUS: u8 = 0x22;
    /// FACTORY_RESET (no data): wipes all 30 presets, ACK after ~1.8 s
    pub const FACTORY_RESET: u8 = 0x23;
    /// reply to READ_PROGRAM: [page, 50 bytes]
    pub const PROGRAM_CHUNK: u8 = 0x24;
    /// SET_NAME [14 ASCII] (preset name, before STORE_PRESET)
    pub const STORE_NAME: u8 = 0x26;
    /// READ_CHANNEL [page 0..8]
    pub const READ_PROGRAM: u8 = 0x27;
    /// READ_PRESET_NAME [index 0..29] → [index, 14 ASCII]
    pub const PRESET_NAME: u8 = 0x29;
    /// CHANNEL_COPY [source, destination]
    pub const CHANNEL_COPY: u8 = 0x2a;
    /// GET_CONFIG → 7 bytes, byte 5 = 1 when a password lock is set
    pub const INFO2: u8 = 0x2c;
    /// UNLOCK [00, 4 ASCII] → reply 2d [00, 01 = right password]
    pub const UNLOCK: u8 = 0x2d;
    /// SET_PASSWORD [4 ASCII]
    pub const SET_PASSWORD: u8 = 0x2f;
    pub const COMP: u8 = 0x30;
    pub const HIGHCUT: u8 = 0x31;
    pub const LOWCUT: u8 = 0x32;
    pub const PEQ: u8 = 0x33;
    pub const GAIN: u8 = 0x34;
    pub const MUTE: u8 = 0x35;
    pub const PHASE: u8 = 0x36;
    pub const DELAY: u8 = 0x38;
    pub const TEST_TONE: u8 = 0x39;
    pub const MATRIX: u8 = 0x3a;
    /// LINK [channel, link mask]: main = all bits of the group, follower = 0, alone = own bit
    pub const LINK: u8 = 0x3b;
    /// EQ_BYPASS [channel, 1 = whole EQ bypassed] (not in the preset image)
    pub const EQ_BYPASS: u8 = 0x3c;
    /// channel rename, taken from the editor program; not seen in captures yet (see unknowns)
    pub const CH_NAME: u8 = 0x3d;
    pub const GATE: u8 = 0x3e;
    /// level meters: request has no payload; reply = 27 bytes, channel k's 3 bytes at data
    /// offset 3k − 1 (In A = bytes 0–1 without its low byte, In B at 2 … Out 4 at 20)
    pub const LEVELS: u8 = 0x40;
}

/// One protocol frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: u8,
    pub cmd: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(id: u8, cmd: u8, payload: Vec<u8>) -> Self {
        Self { id, cmd, payload }
    }

    /// `10 02 00 ID LEN CMD payload 10 03 CHK`, CHK = XOR of all previous bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.payload.len() + 9);
        out.extend_from_slice(&[0x10, 0x02, 0x00, self.id, (self.payload.len() + 1) as u8, self.cmd]);
        out.extend_from_slice(&self.payload);
        out.extend_from_slice(&[0x10, 0x03]);
        let chk = out.iter().fold(0u8, |a, b| a ^ b);
        out.push(chk);
        out
    }

    /// Key used to coalesce queued set commands: same command + same channel/band target.
    pub fn coalesce_key(&self) -> Option<(u8, u8, u8)> {
        match self.cmd {
            cmd::PEQ => Some((self.cmd, *self.payload.first()?, *self.payload.get(1)?)),
            cmd::COMP | cmd::HIGHCUT | cmd::LOWCUT | cmd::GAIN | cmd::MUTE | cmd::PHASE
            | cmd::DELAY | cmd::MATRIX | cmd::CH_NAME | cmd::GATE | cmd::EQ_BYPASS => {
                Some((self.cmd, *self.payload.first()?, 0))
            }
            cmd::TEST_TONE => Some((self.cmd, 0, 0)),
            _ => None,
        }
    }
}

/// Incremental frame parser: feed raw bytes (from HID reports, serial or TCP), pop frames.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    pub bad_checksums: u64,
}

impl Parser {
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
        if self.buf.len() > 4096 {
            let cut = self.buf.len() - 1024;
            self.buf.drain(..cut);
        }
    }

    pub fn next_frame(&mut self) -> Option<Frame> {
        loop {
            // find start 10 02
            let start = self.buf.windows(2).position(|w| w == [0x10, 0x02])?;
            if start > 0 {
                self.buf.drain(..start);
            }
            if self.buf.len() < 6 {
                return None;
            }
            let len = self.buf[4] as usize;
            let total = len + 8;
            if len == 0 {
                self.buf.drain(..2);
                continue;
            }
            if self.buf.len() < total {
                return None;
            }
            let ok_tail = self.buf[total - 3] == 0x10 && self.buf[total - 2] == 0x03;
            let chk = self.buf[..total - 1].iter().fold(0u8, |a, b| a ^ b);
            if !ok_tail || chk != self.buf[total - 1] {
                self.bad_checksums += 1;
                self.buf.drain(..2);
                continue;
            }
            let f = Frame {
                id: self.buf[3],
                cmd: self.buf[5],
                payload: self.buf[6..6 + len - 1].to_vec(),
            };
            self.buf.drain(..total);
            return Some(f);
        }
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

// ---------------------------------------------------------------- value codecs

/// Test generator sources for `cmd::TEST_TONE` `[source, sine index]`.
pub mod tone {
    pub const OFF: u8 = 0;
    pub const PINK: u8 = 1;
    #[allow(dead_code)]
    pub const WHITE: u8 = 2;
    pub const SINE: u8 = 3;
    /// sine frequencies, one per index (1/3-octave steps, 20 Hz … 20 kHz)
    pub const SINE_HZ: [f32; 31] = [
        20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0,
        800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0,
        16000.0, 20000.0,
    ];
    /// nearest sine index for a frequency
    pub fn sine_index(hz: f32) -> u8 {
        let mut best = 0;
        for (i, f) in SINE_HZ.iter().enumerate() {
            if (f.ln() - hz.max(1.0).ln()).abs() < (SINE_HZ[best].ln() - hz.max(1.0).ln()).abs() {
                best = i;
            }
        }
        best as u8
    }
}

pub const FREQ_MAX_IDX: u16 = 300;

/// Frequency index (PEQ and crossover): 19.7 Hz · 2^(index/30), index 0..300.
pub fn freq_from_idx(i: u16) -> f32 {
    19.7 * 2f32.powf(i.min(FREQ_MAX_IDX) as f32 / 30.0)
}

pub fn freq_to_idx(hz: f32) -> u16 {
    let hz = hz.clamp(freq_from_idx(0), freq_from_idx(FREQ_MAX_IDX));
    let i = (hz / 19.7).log2() * 30.0;
    (i.round() as i32).clamp(0, FREQ_MAX_IDX as i32) as u16
}

pub fn eq_gain_to_idx(db: f32) -> u16 {
    ((db.clamp(-12.0, 12.0) * 10.0).round() as i32 + 120).clamp(0, 240) as u16
}

pub fn eq_gain_from_idx(i: u16) -> f32 {
    (i.min(240) as f32 - 120.0) / 10.0
}

/// PEQ Q: the device value is an index into this fixed table (from the editor, checked
/// against its screen). Peak and all-pass use 0..100; shelves, low- and high-pass 0..35.
pub const Q_TABLE: [f32; 101] = [
    0.40, 0.42, 0.45, 0.47, 0.50, 0.53, 0.56, 0.59, 0.63, 0.67, //
    0.71, 0.75, 0.79, 0.84, 0.89, 0.94, 1.00, 1.06, 1.12, 1.19, //
    1.26, 1.30, 1.40, 1.50, 1.60, 1.70, 1.80, 1.90, 2.00, 2.10, //
    2.20, 2.40, 2.50, 2.70, 2.80, 3.00, 3.20, 3.40, 3.60, 3.80, //
    4.00, 4.20, 4.50, 4.80, 5.00, 5.30, 5.70, 6.00, 6.30, 6.70, //
    7.10, 7.60, 8.00, 8.50, 9.00, 9.50, 10.1, 10.7, 11.3, 12.0, //
    12.7, 13.5, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 20.0, 21.0, //
    23.0, 24.0, 25.0, 27.0, 29.0, 30.0, 32.0, 34.0, 36.0, 38.0, //
    40.0, 43.0, 45.0, 48.0, 51.0, 54.0, 57.0, 60.0, 64.0, 68.0, //
    72.0, 76.0, 81.0, 85.0, 91.0, 96.0, 102.0, 108.0, 114.0, 121.0, //
    128.0,
];

pub fn q_from_idx(i: u8) -> f32 {
    Q_TABLE[i.min(100) as usize]
}

/// Nearest table index (compared on a log scale).
pub fn q_to_idx(q: f32) -> u8 {
    let lq = q.clamp(Q_TABLE[0], Q_TABLE[100]).ln();
    let mut best = 0;
    for (i, v) in Q_TABLE.iter().enumerate() {
        if (v.ln() - lq).abs() < (Q_TABLE[best].ln() - lq).abs() {
            best = i;
        }
    }
    best as u8
}

/// Highest Q index the editor allows for a filter type (shelf, low-/high-pass: 35 = Q 3.0).
pub fn q_max_idx(kind: u8) -> u8 {
    if (1..=4).contains(&kind) {
        35
    } else {
        100
    }
}

/// Q the editor sets when the filter type changes: 0.71 for shelf/LP/HP, 1.70 otherwise.
pub fn q_default(kind: u8) -> f32 {
    q_from_idx(if (1..=4).contains(&kind) { 10 } else { 25 })
}

/// Clamp a Q to the table and to the range of the filter type.
pub fn q_snap(q: f32, kind: u8) -> f32 {
    q_from_idx(q_to_idx(q).min(q_max_idx(kind)))
}

/// Default band frequencies (EQ reset): indexes 31/71/118/161/200/240/270 (40 Hz … 10 kHz).
pub const EQ_RESET_IDX: [u16; 7] = [31, 71, 118, 161, 200, 240, 270];

/// Channel gain: device value 0..400 ↔ −60..+12 dB (three linear segments).
pub fn gain_from_raw(r: u16) -> f32 {
    let r = r.min(400) as f32;
    if r <= 80.0 {
        -60.0 + r * 0.5
    } else if r <= 280.0 {
        -20.0 + (r - 80.0) * 0.1
    } else {
        (r - 280.0) * 0.1
    }
}

pub fn gain_to_raw(db: f32) -> u16 {
    let db = db.clamp(-60.0, 12.0);
    let r = if db <= -20.0 {
        (db + 60.0) / 0.5
    } else if db <= 0.0 {
        80.0 + (db + 20.0) / 0.1
    } else {
        280.0 + db / 0.1
    };
    (r.round() as i32).clamp(0, 400) as u16
}

/// Threshold (comp/gate): dB = raw/2 − 90, −90..+20 dB.
pub fn thr_from_raw(r: u16) -> f32 {
    (r.min(220) as f32 - 180.0) * 0.5
}
pub fn thr_to_raw(db: f32) -> u16 {
    ((db.clamp(-90.0, 20.0) / 0.5).round() as i32 + 180).clamp(0, 220) as u16
}

pub const DELAY_MAX_RAW: u16 = 32640;
pub const SAMPLE_RATE: f32 = 48_000.0;

pub fn delay_ms_from_raw(r: u16) -> f32 {
    r.min(DELAY_MAX_RAW) as f32 * 1000.0 / SAMPLE_RATE
}
pub fn delay_ms_to_raw(ms: f32) -> u16 {
    ((ms.max(0.0) * SAMPLE_RATE / 1000.0).round() as u32).min(DELAY_MAX_RAW as u32) as u16
}

/// Level meters (MECHANICS §9). The 0x40 reply has 27 data bytes; each channel's three
/// bytes start at data offset 2 + 3k and form v = b0<<8 | b1<<16 | b2<<24 (all 0xFF =
/// silence). On the hardware only b0 moved while idle (0..21 ≈ the −60 dB floor). The original computes
/// 20·log10((v + 1e-6)·2^-27) and lights an LED when (threshold − 28) < that value,
/// so the meter scale it labels is that value + 28. `level_db` returns that meter scale.
pub const METER_OFFSET_DB: f64 = 28.0;
pub const METER_FLOOR_DB: f32 = -80.0;
/// top LED of the original's ladders ("clip")
pub const METER_CLIP_DB: f32 = 11.0;

pub fn level_db(b: [u8; 3]) -> f32 {
    if b == [0xff, 0xff, 0xff] {
        return METER_FLOOR_DB;
    }
    let v = (b[0] as u32) << 8 | (b[1] as u32) << 16 | (b[2] as u32) << 24;
    let db = 20.0 * ((v as f64 + 1e-6) * 2f64.powi(-27)).log10() + METER_OFFSET_DB;
    (db as f32).max(METER_FLOOR_DB)
}

/// Data offset of channel k's three level bytes in the 0x40 reply is `3k - 1`
/// (hardware-checked with pink noise and per-channel gain changes, 2026-12-19): In A's
/// lowest byte is not in the reply (it would sit at offset −1), so In A is data bytes 0–1,
/// In B starts at 2, In C at 5 … Out 4 at 20. Bytes 23–26 follow the levels; 23–25 read
/// `xx 00 01` (meaning unknown, not a level) and byte 26 is taken as the limiter bits.
pub const fn meter_offset(k: usize) -> isize {
    3 * k as isize - 1
}
pub const METER_LIMIT_BYTE: usize = 26;
pub const METER_REPLY_LEN: usize = 27;

fn meter_byte(data: &[u8], i: isize) -> u8 {
    if i < 0 {
        0
    } else {
        data.get(i as usize).copied().unwrap_or(0xff)
    }
}

/// Decode a 0x40 reply: 8 levels (In A–D, Out 1–4) and the output limiter bits. The limiter
/// byte (data offset 26) has only been seen as 0 so far.
pub fn meter_levels(data: &[u8]) -> Option<([f32; 8], u8)> {
    if data.len() < 23 {
        return None;
    }
    let mut db = [METER_FLOOR_DB; 8];
    for (k, d) in db.iter_mut().enumerate() {
        let i = meter_offset(k);
        let b = [meter_byte(data, i), meter_byte(data, i + 1), meter_byte(data, i + 2)];
        // In A has no low byte: all-ones in its two bytes means silence as for the others
        *d = if k == 0 && b[1] == 0xff && b[2] == 0xff { METER_FLOOR_DB } else { level_db(b) };
    }
    Some((db, data.get(METER_LIMIT_BYTE).copied().unwrap_or(0) & 0x0f))
}

/// Build a 0x40 reply in the unit's layout (used by the demo unit).
pub fn meter_reply(db: &[f32; 8], limit: u8) -> Vec<u8> {
    let mut v = vec![0u8; METER_REPLY_LEN];
    for (k, d) in db.iter().enumerate() {
        let b = level_bytes(*d);
        for j in 0..3 {
            let i = meter_offset(k) + j as isize;
            if i >= 0 {
                v[i as usize] = b[j];
            }
        }
    }
    v[23] = 0;
    v[24] = 0;
    v[25] = 1;
    v[METER_LIMIT_BYTE] = limit;
    v
}

/// Inverse of `level_db` (used by the demo unit).
pub fn level_bytes(db: f32) -> [u8; 3] {
    if db <= METER_FLOOR_DB {
        return [0xff; 3];
    }
    let v = (10f64.powf((db as f64 - METER_OFFSET_DB) / 20.0) * 2f64.powi(27)).clamp(0.0, 0xFEFF_FF00u32 as f64) as u32;
    [(v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8]
}

/// Compressor ratio table (16 steps, last = limit), confirmed on the hardware.
pub const RATIOS: [f32; 16] = [
    1.0, 1.1, 1.3, 1.5, 1.7, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0, 6.0, 8.0, 10.0, 20.0, f32::INFINITY,
];

pub const EQ_TYPES: [&str; 7] = ["Peak", "Low shelf", "High shelf", "Low-pass", "High-pass", "All-pass 1", "All-pass 2"];
pub const SLOPES: [&str; 11] = [
    "Off", "BW 6", "BL 6", "BW 12", "BL 12", "LR 12", "BW 18", "BL 18", "BW 24", "BL 24", "LR 24",
];

pub fn name_bytes(name: &str, len: usize) -> Vec<u8> {
    let mut v: Vec<u8> = name.bytes().filter(|b| (0x20..0x7f).contains(b)).take(len).collect();
    v.resize(len, b' ');
    v
}

pub fn name_from_bytes(b: &[u8]) -> String {
    b.iter()
        .map(|&c| if (0x20..0x7f).contains(&c) { c as char } else { ' ' })
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let f = Frame::new(1, 0x33, vec![4, 0, 170, 0, 120, 0, 50, 0, 0]);
        let mut p = Parser::default();
        p.push(&[0xff, 0x00]);
        p.push(&f.encode());
        assert_eq!(p.next_frame(), Some(f));
        assert_eq!(freq_to_idx(1000.0), 170);
        assert_eq!(freq_to_idx(freq_from_idx(37)), 37);
        assert_eq!(q_to_idx(q_from_idx(55)), 55);
        assert_eq!(q_from_idx(16), 1.0);
        assert_eq!(q_from_idx(56), 10.1);
        assert_eq!(q_snap(5.0, 1), 3.0);
        assert!((freq_from_idx(31) - 40.3).abs() < 0.05);
        assert!((freq_from_idx(270) - 10090.0).abs() < 10.0);
        assert_eq!(gain_to_raw(0.0), 280);
        assert_eq!(gain_to_raw(-60.0), 0);
        assert_eq!(gain_to_raw(12.0), 400);
        assert!((gain_from_raw(gain_to_raw(-7.3)) + 7.3).abs() < 0.06);
    }
    #[test]
    fn levels() {
        assert_eq!(level_db([0xff; 3]), METER_FLOOR_DB);
        for db in [-50.0f32, -20.0, 0.0, 6.0, 11.0] {
            assert!((level_db(level_bytes(db)) - db).abs() < 0.1, "{db}");
        }
        // v = 2^27 → 0 dB raw → meter value equals the offset
        assert!((level_db([0, 0, 8]) - 28.0).abs() < 0.01);
        // a real reply (In A/B silent, music on In C/D and all outputs); bytes 23–25 are
        // the `xx 00 01` trailer, which must not show up as a +10 dB Out 4
        let raw = "00 00 00 00 00 00 53 00 d3 46 00 55 73 00 e7 6a 00 23 29 00 c4 48 00 c3 00 01 00";
        let real: Vec<u8> = raw.split(' ').map(|h| u8::from_str_radix(h, 16).unwrap()).collect();
        let (db, lim) = meter_levels(&real).unwrap();
        assert!(db[0] <= METER_FLOOR_DB && db[1] <= METER_FLOOR_DB, "{db:?}");
        assert!(db[2] > -10.0 && db[3] > -10.0, "{db:?}");
        assert!(db[7] < 5.0 && db[7] > -10.0, "{db:?}");
        assert!((db[2] - level_db([0x00, 0x53, 0x00])).abs() < 0.01);
        assert!((db[7] - level_db([0xc4, 0x48, 0x00])).abs() < 0.01);
        assert_eq!(lim, 0);
        let mut set = [-10.0f32; 8];
        set[0] = -20.0;
        set[7] = 3.0;
        let back = meter_levels(&meter_reply(&set, 3)).unwrap();
        assert!((back.0[7] - 3.0).abs() < 0.1 && back.1 == 3, "{:?}", back);
        assert!((back.0[1] + 10.0).abs() < 0.1);
        assert!((back.0[0] + 20.0).abs() < 0.5, "{:?}", back);
    }
}
