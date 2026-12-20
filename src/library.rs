//! Part presets ("library"): one section of a channel (EQ, crossover, compressor / limiter, gate,
//! the whole output processing) or the delays of all outputs, saved by name on this computer
//! (`library.json` in the data folder) and applied to any channel without touching the rest.
//! Also `copy_parts`, which loads only chosen sections from a saved session.

use crate::model::{Compressor, DspState, Gate, PeqBand, XFilter, BANDS, INPUTS, OUTPUTS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// the 7 EQ bands (and the EQ on/off switch) of an output
    Eq,
    /// high-pass and low-pass of an output
    Crossover,
    /// compressor / limiter of an output
    Dynamics,
    /// noise gate of an input
    Gate,
    /// the delays of all four outputs
    Delay,
    /// everything an output does to the sound: EQ, crossover, dynamics, delay, level, polarity
    Output,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Eq, Kind::Crossover, Kind::Dynamics, Kind::Gate, Kind::Delay, Kind::Output];
    pub fn key(self) -> &'static str {
        match self {
            Kind::Eq => "eq",
            Kind::Crossover => "crossover",
            Kind::Dynamics => "dynamics",
            Kind::Gate => "gate",
            Kind::Delay => "delay",
            Kind::Output => "output",
        }
    }
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub fn label(self) -> &'static str {
        match self {
            Kind::Eq => "EQ",
            Kind::Crossover => "Crossover",
            Kind::Dynamics => "Compressor / limiter",
            Kind::Gate => "Gate",
            Kind::Delay => "Delays (all outputs)",
            Kind::Output => "Whole output",
        }
    }
    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key().eq_ignore_ascii_case(s.trim()))
    }
    /// whether it belongs to a channel (`false` for the delay set, which covers all outputs)
    pub fn per_channel(self) -> bool {
        self != Kind::Delay
    }
    /// which channels it fits: inputs (0..4) for the gate, outputs (4..8) for the rest
    pub fn fits(self, ch: usize) -> bool {
        match self {
            Kind::Gate => ch < INPUTS,
            Kind::Delay => true,
            _ => (INPUTS..INPUTS + OUTPUTS).contains(&ch),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub saved_unix: u64,
    pub data: Value,
    /// part of the program (cannot be deleted or replaced)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
}

/// The section `kind` of channel `ch` (0..3 inputs, 4..7 outputs) as JSON.
pub fn extract(kind: Kind, s: &DspState, ch: usize) -> Result<Value, String> {
    if !kind.fits(ch) {
        return Err(format!("{} does not fit this channel", kind.key()));
    }
    let out = |f: &dyn Fn(&crate::model::Output) -> Value| -> Value { f(&s.outputs[ch - INPUTS]) };
    Ok(match kind {
        Kind::Eq => out(&|o| json!({"peq": o.peq, "eq_bypass": o.eq_bypass})),
        Kind::Crossover => out(&|o| json!({"lowcut": o.lowcut, "highcut": o.highcut})),
        Kind::Dynamics => out(&|o| json!({"comp": o.comp})),
        Kind::Gate => json!({"gate": s.inputs[ch].gate}),
        Kind::Delay => json!({"delays_ms": s.outputs.iter().map(|o| o.delay_ms).collect::<Vec<_>>()}),
        Kind::Output => out(&|o| {
            json!({"peq": o.peq, "eq_bypass": o.eq_bypass, "lowcut": o.lowcut, "highcut": o.highcut, "comp": o.comp,
                   "delay_ms": o.delay_ms, "gain_db": o.gain_db, "phase_invert": o.phase_invert})
        }),
    })
}

/// Fields each kind may write (anything else in the data is ignored).
fn fields(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Eq => &["peq", "eq_bypass"],
        Kind::Crossover => &["lowcut", "highcut"],
        Kind::Dynamics => &["comp"],
        Kind::Gate => &["gate"],
        Kind::Delay => &[],
        Kind::Output => &["peq", "eq_bypass", "lowcut", "highcut", "comp", "delay_ms", "gain_db", "phase_invert"],
    }
}

/// Write the section in `data` onto channel `ch`; the rest of the channel stays as it is.
pub fn apply(kind: Kind, s: &mut DspState, ch: usize, data: &Value) -> Result<(), String> {
    if !kind.fits(ch) {
        return Err(format!("a {} preset does not fit {}", kind.key(), if ch < INPUTS { "an input" } else { "an output" }));
    }
    if kind == Kind::Delay {
        let d = data.get("delays_ms").and_then(|v| v.as_array()).ok_or("no delays in this preset")?;
        for (o, v) in d.iter().enumerate().take(OUTPUTS) {
            if let Some(ms) = v.as_f64() {
                s.outputs[o].delay_ms = (ms as f32).clamp(0.0, crate::protocol::DELAY_MAX_RAW as f32 * 1000.0 / crate::protocol::SAMPLE_RATE);
            }
        }
        return Ok(());
    }
    let mut cur = if ch < INPUTS { serde_json::to_value(&s.inputs[ch]) } else { serde_json::to_value(&s.outputs[ch - INPUTS]) }.map_err(|e| e.to_string())?;
    for f in fields(kind) {
        if let Some(v) = data.get(*f) {
            cur[*f] = v.clone();
        }
    }
    if ch < INPUTS {
        s.inputs[ch] = serde_json::from_value(cur).map_err(|e| format!("bad preset data: {e}"))?;
    } else {
        let mut o: crate::model::Output = serde_json::from_value(cur).map_err(|e| format!("bad preset data: {e}"))?;
        o.peq.resize(BANDS, PeqBand::default());
        s.outputs[ch - INPUTS] = o;
    }
    Ok(())
}

fn item(name: &str, kind: Kind, data: Value) -> Item {
    Item { name: name.into(), kind, saved_unix: 0, data, builtin: true }
}

/// Starting points that come with the program.
pub fn builtins() -> Vec<Item> {
    let bands = |b: Vec<PeqBand>| json!({"peq": b, "eq_bypass": false});
    let flat: Vec<PeqBand> = crate::model::default_bands();
    let comp = |ratio: u8, knee: u8, att: f32, rel: f32, thr: f32| json!({"comp": Compressor { ratio, knee_db: knee, attack_ms: att, release_ms: rel, threshold_db: thr }});
    let gate = |att: f32, rel: f32, hold: f32, thr: f32| json!({"gate": Gate { attack_ms: att, release_ms: rel, hold_ms: hold, threshold_db: thr }});
    let xo = |hp: (f32, u8), lp: (f32, u8)| json!({"lowcut": XFilter { freq_hz: hp.0, slope: hp.1 }, "highcut": XFilter { freq_hz: lp.0, slope: lp.1 }});
    vec![
        item("Flat", Kind::Eq, bands(flat)),
        item("Open (no filters)", Kind::Crossover, xo((20.0, 0), (20000.0, 0))),
        item("Top: high-pass 80 Hz LR24", Kind::Crossover, xo((80.0, 10), (20000.0, 0))),
        item("Top: high-pass 120 Hz LR24", Kind::Crossover, xo((120.0, 10), (20000.0, 0))),
        item("Sub: low-pass 80 Hz LR24", Kind::Crossover, xo((20.0, 0), (80.0, 10))),
        item("Sub: 30–100 Hz LR24", Kind::Crossover, xo((30.0, 10), (100.0, 10))),
        item("Off (1:1)", Kind::Dynamics, comp(0, 0, 50.0, 500.0, 20.0)),
        item("Limiter 0 dB (speaker protection)", Kind::Dynamics, comp(15, 0, 5.0, 200.0, 0.0)),
        item("Limiter −6 dB (safe)", Kind::Dynamics, comp(15, 0, 5.0, 200.0, -6.0)),
        item("Gentle 2:1 @ −10 dB", Kind::Dynamics, comp(5, 6, 30.0, 300.0, -10.0)),
        item("Speech 3:1 @ −18 dB", Kind::Dynamics, comp(7, 6, 10.0, 200.0, -18.0)),
        item("Off", Kind::Gate, gate(50.0, 500.0, 100.0, -90.0)),
        item("Noise gate −60 dB", Kind::Gate, gate(5.0, 300.0, 100.0, -60.0)),
        item("Mic gate −45 dB", Kind::Gate, gate(3.0, 200.0, 150.0, -45.0)),
        item("All zero", Kind::Delay, json!({"delays_ms": [0.0, 0.0, 0.0, 0.0]})),
    ]
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    items: Vec<Item>,
}

fn path(dir: &Path) -> std::path::PathBuf {
    dir.join("library.json")
}

/// The presets saved on this computer (no built-ins).
pub fn load(dir: &Path) -> Vec<Item> {
    std::fs::read_to_string(path(dir)).ok().and_then(|t| serde_json::from_str::<File>(&t).ok()).map(|f| f.items).unwrap_or_default()
}

fn store(dir: &Path, items: Vec<Item>) -> Result<(), String> {
    let t = serde_json::to_string_pretty(&File { items }).map_err(|e| e.to_string())?;
    crate::settings::write_file(&path(dir), t).map_err(|e| e.to_string())
}

/// Built-ins first, then the saved ones (newest first); only `kind` when given.
pub fn list(dir: &Path, kind: Option<Kind>) -> Vec<Item> {
    let mut saved = load(dir);
    saved.sort_by(|a, b| b.saved_unix.cmp(&a.saved_unix));
    builtins().into_iter().chain(saved).filter(|i| kind.is_none_or(|k| i.kind == k)).collect()
}

/// The preset with this name (case ignored), else the only one whose name starts with it
/// ("Limiter 0 dB" finds "Limiter 0 dB (speaker protection)").
pub fn find(dir: &Path, kind: Kind, name: &str) -> Option<Item> {
    let items = list(dir, Some(kind));
    let want = name.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    if let Some(i) = items.iter().find(|i| i.name.to_lowercase() == want) {
        return Some(i.clone());
    }
    let mut starts = items.into_iter().filter(|i| i.name.to_lowercase().starts_with(&want));
    match (starts.next(), starts.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

/// Save (or replace) a preset. Built-in names cannot be used.
pub fn save(dir: &Path, kind: Kind, name: &str, data: Value) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("give the preset a name".into());
    }
    if builtins().iter().any(|b| b.kind == kind && b.name.eq_ignore_ascii_case(name)) {
        return Err(format!("“{name}” is a built-in preset; choose another name"));
    }
    let mut items = load(dir);
    items.retain(|i| !(i.kind == kind && i.name.eq_ignore_ascii_case(name)));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    items.push(Item { name: name.into(), kind, saved_unix: now, data, builtin: false });
    store(dir, items)
}

pub fn delete(dir: &Path, kind: Kind, name: &str) -> Result<(), String> {
    let mut items = load(dir);
    let n = items.len();
    items.retain(|i| !(i.kind == kind && i.name.eq_ignore_ascii_case(name.trim())));
    if items.len() == n {
        return Err(if builtins().iter().any(|b| b.kind == kind && b.name.eq_ignore_ascii_case(name.trim())) {
            "built-in presets cannot be deleted".into()
        } else {
            "no such preset".into()
        });
    }
    store(dir, items)
}

/// Sections a partial session load can take over.
pub const PARTS: [(&str, &str); 9] = [
    ("eq", "EQ"),
    ("crossover", "Crossover"),
    ("dynamics", "Compressor / limiter"),
    ("gate", "Gates"),
    ("delay", "Delays"),
    ("levels", "Levels"),
    ("polarity", "Polarity"),
    ("routing", "Routing"),
    ("names", "Names"),
];

/// Copy the chosen sections (keys of `PARTS`) of every channel from `from` onto `to`.
pub fn copy_parts(from: &DspState, to: &mut DspState, parts: &[String]) -> Result<(), String> {
    let has = |k: &str| parts.iter().any(|p| p.eq_ignore_ascii_case(k));
    if let Some(bad) = parts.iter().find(|p| !PARTS.iter().any(|(k, _)| k.eq_ignore_ascii_case(p))) {
        return Err(format!("unknown part “{bad}” (use: {})", PARTS.iter().map(|x| x.0).collect::<Vec<_>>().join(", ")));
    }
    for (a, b) in from.inputs.iter().zip(to.inputs.iter_mut()) {
        if has("gate") {
            b.gate = a.gate.clone();
        }
        if has("levels") {
            b.gain_db = a.gain_db;
        }
        if has("polarity") {
            b.phase_invert = a.phase_invert;
        }
        if has("names") {
            b.name = a.name.clone();
        }
    }
    for (a, b) in from.outputs.iter().zip(to.outputs.iter_mut()) {
        if has("eq") {
            b.peq = a.peq.clone();
            b.eq_bypass = a.eq_bypass;
        }
        if has("crossover") {
            b.lowcut = a.lowcut.clone();
            b.highcut = a.highcut.clone();
        }
        if has("dynamics") {
            b.comp = a.comp.clone();
        }
        if has("delay") {
            b.delay_ms = a.delay_ms;
        }
        if has("levels") {
            b.gain_db = a.gain_db;
        }
        if has("polarity") {
            b.phase_invert = a.phase_invert;
        }
        if has("routing") {
            b.matrix = a.matrix;
        }
        if has("names") {
            b.name = a.name.clone();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_preset_moves_only_the_eq() {
        let mut s = DspState::default();
        s.outputs[0].peq[2].gain_db = -4.5;
        s.outputs[0].lowcut = XFilter { freq_hz: 80.0, slope: 10 };
        s.outputs[2].gain_db = -3.0;
        let d = extract(Kind::Eq, &s, 4).unwrap();
        apply(Kind::Eq, &mut s, 6, &d).unwrap();
        assert_eq!(s.outputs[2].peq[2].gain_db, -4.5);
        // crossover and level of the target stay
        assert_eq!(s.outputs[2].lowcut.slope, 0);
        assert_eq!(s.outputs[2].gain_db, -3.0);
        // gate presets do not fit outputs, EQ presets do not fit inputs
        assert!(apply(Kind::Gate, &mut s, 4, &json!({})).is_err());
        assert!(extract(Kind::Eq, &s, 0).is_err());
    }

    #[test]
    fn builtins_apply_and_store_round_trip() {
        let dir = std::env::temp_dir().join(format!("opentracksdsp-lib-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut s = DspState::default();
        for b in builtins() {
            let ch = if b.kind == Kind::Gate { 0 } else { 4 };
            apply(b.kind, &mut s, ch, &b.data).unwrap_or_else(|e| panic!("{}: {e}", b.name));
        }
        let lim = find(&dir, Kind::Dynamics, "limiter 0 dB (speaker protection)").unwrap();
        apply(Kind::Dynamics, &mut s, 5, &lim.data).unwrap();
        assert_eq!(s.outputs[1].comp.ratio, 15);
        save(&dir, Kind::Delay, "Stage", json!({"delays_ms": [1.0, 2.0, 0.0, 0.5]})).unwrap();
        assert!(save(&dir, Kind::Eq, "flat", json!({})).is_err());
        let st = find(&dir, Kind::Delay, "stage").unwrap();
        apply(Kind::Delay, &mut s, 4, &st.data).unwrap();
        assert_eq!(s.outputs[1].delay_ms, 2.0);
        delete(&dir, Kind::Delay, "Stage").unwrap();
        assert!(find(&dir, Kind::Delay, "Stage").is_none());
        assert!(delete(&dir, Kind::Eq, "Flat").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn partial_copy_takes_only_the_chosen_parts() {
        let mut a = DspState::default();
        a.outputs[1].comp.ratio = 9;
        a.outputs[1].gain_db = -6.0;
        a.inputs[2].gate.threshold_db = -50.0;
        let mut b = DspState::default();
        copy_parts(&a, &mut b, &["dynamics".into(), "gate".into()]).unwrap();
        assert_eq!(b.outputs[1].comp.ratio, 9);
        assert_eq!(b.inputs[2].gate.threshold_db, -50.0);
        assert_eq!(b.outputs[1].gain_db, 0.0);
        assert!(copy_parts(&a, &mut b, &["bogus".into()]).is_err());
    }
}
