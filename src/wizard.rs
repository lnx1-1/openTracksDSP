//! Room calibration: the steps behind the "Calibrate room" wizard (desktop and web) and the
//! `calibration_*` tools. A speaker layout (2.0, 2.1, 2.2, …) sets names, routing and safe
//! starting crossovers; each speaker is then measured with its crossover opened and the real
//! crossover is chosen from those measurements;
//! REW measures each output; REW's EQ flattens each one; the levels are matched;
//! the sub (or the tweeter) polarity is checked; the result is stored as a preset.

use crate::engine::Engine;
use crate::model::{default_bands, DspState, XFilter, OUTPUTS};
use crate::protocol::tone;
use crate::rew;
use serde_json::{json, Value};
use std::sync::Mutex;

/// What one output does in a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// full range
    Full,
    /// main speaker above the sub (high-pass at the crossover)
    Main,
    /// subwoofer (low-pass at the crossover)
    Sub,
    /// woofer of a 2-way speaker (low-pass)
    Low,
    /// tweeter of a 2-way speaker (high-pass)
    High,
    /// kick bass between the sub and the mains (band-pass: high-pass at the lower crossover,
    /// low-pass at the upper one)
    Kick,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Full => "full range",
            Kind::Main => "main",
            Kind::Sub => "sub",
            Kind::Low => "woofer",
            Kind::High => "tweeter",
            Kind::Kick => "kick bass",
        }
    }
    fn is_sub(self) -> bool {
        self == Kind::Sub
    }
}

#[derive(Clone, Debug)]
pub struct Role {
    pub out: usize,
    pub name: String,
    pub kind: Kind,
    /// bit 0 = In A … bit 3 = In D
    pub matrix: u8,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub id: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    /// default crossover (mains ↔ the bass below them, or woofer ↔ tweeter), 0 = none
    pub xo_hz: f32,
    /// default lower crossover (sub ↔ kick bass), 0 = none
    pub xo2_hz: f32,
    roles: &'static [(&'static str, Kind, u8)],
}

const A: u8 = 1;
const B: u8 = 2;
const AB: u8 = 3;

pub const LAYOUTS: [Layout; 8] = [
    Layout { id: "2.0", label: "2.0 — stereo pair", about: "Left and right speakers, full range.", xo_hz: 0.0, xo2_hz: 0.0, roles: &[("Left", Kind::Full, A), ("Right", Kind::Full, B)] },
    Layout { id: "2.1", label: "2.1 — stereo + sub", about: "Left and right above the crossover, one sub below it (fed with left + right).", xo_hz: 80.0, xo2_hz: 0.0, roles: &[("Left", Kind::Main, A), ("Right", Kind::Main, B), ("Sub", Kind::Sub, AB)] },
    Layout { id: "2.2", label: "2.2 — stereo + two subs", about: "Left and right above the crossover, two subs below it (each fed with left + right).", xo_hz: 80.0, xo2_hz: 0.0, roles: &[("Left", Kind::Main, A), ("Right", Kind::Main, B), ("Sub 1", Kind::Sub, AB), ("Sub 2", Kind::Sub, AB)] },
    Layout { id: "2.1.1", label: "2.1 + kick — stereo, kick bass, sub", about: "Left and right above the upper crossover, a kick bass between the two crossovers, a sub below the lower one (both fed with left + right).", xo_hz: 160.0, xo2_hz: 80.0, roles: &[("Left", Kind::Main, A), ("Right", Kind::Main, B), ("Kick", Kind::Kick, AB), ("Sub", Kind::Sub, AB)] },
    Layout { id: "1.1", label: "1.1 — mono + sub", about: "One main speaker (left + right summed) and one sub.", xo_hz: 80.0, xo2_hz: 0.0, roles: &[("Main", Kind::Main, AB), ("Sub", Kind::Sub, AB)] },
    Layout { id: "2way", label: "Active 2-way stereo", about: "Each speaker's woofer and tweeter on their own amplifier channel.", xo_hz: 2000.0, xo2_hz: 0.0, roles: &[("L Low", Kind::Low, A), ("L High", Kind::High, A), ("R Low", Kind::Low, B), ("R High", Kind::High, B)] },
    Layout { id: "4.0", label: "4.0 — front + rear", about: "Front and rear pairs (or two rooms), full range.", xo_hz: 0.0, xo2_hz: 0.0, roles: &[("Front L", Kind::Full, A), ("Front R", Kind::Full, B), ("Rear L", Kind::Full, A), ("Rear R", Kind::Full, B)] },
    Layout { id: "custom", label: "Keep my routing", about: "Measure and correct the outputs that play now; names, routing and crossovers stay.", xo_hz: 0.0, xo2_hz: 0.0, roles: &[] },
];

pub const LR24: u8 = 10;

pub fn layout(id: &str) -> Option<&'static Layout> {
    LAYOUTS.iter().find(|l| l.id.eq_ignore_ascii_case(id.trim()))
}

/// The outputs a layout uses and what each one does. "custom" reads the current settings.
pub fn roles(l: &Layout, s: &DspState) -> Vec<Role> {
    if l.id != "custom" {
        return l.roles.iter().enumerate().map(|(o, (n, k, m))| Role { out: o, name: n.to_string(), kind: *k, matrix: *m }).collect();
    }
    (0..OUTPUTS)
        .filter(|&o| !s.outputs[o].mute && s.outputs[o].matrix != 0)
        .map(|o| {
            let x = &s.outputs[o];
            let lp = x.highcut.slope > 0 && x.highcut.freq_hz <= 300.0;
            let hp = x.lowcut.slope > 0 && x.lowcut.freq_hz >= 40.0;
            let kind = match (lp, hp) {
                (true, false) => Kind::Sub,
                (false, true) => Kind::Main,
                (true, true) if x.lowcut.freq_hz < x.highcut.freq_hz => Kind::Kick,
                _ => Kind::Full,
            };
            Role { out: o, name: if x.name.is_empty() { format!("Out {}", o + 1) } else { x.name.clone() }, kind, matrix: x.matrix }
        })
        .collect()
}

fn inputs_text(m: u8) -> String {
    let v: Vec<&str> = ["A", "B", "C", "D"].iter().enumerate().filter(|(i, _)| m & (1 << i) != 0).map(|(_, n)| *n).collect();
    if v.is_empty() {
        "no input".into()
    } else {
        format!("In {}", v.join("+"))
    }
}

/// The crossover filters of a role: (high-pass, low-pass) frequencies.
pub fn filters(kind: Kind, xo: f32, xo2: f32) -> (Option<f32>, Option<f32>) {
    match kind {
        Kind::Full => (None, None),
        Kind::Main | Kind::High => (Some(xo), None),
        Kind::Low => (None, Some(xo)),
        Kind::Kick => (Some(xo2), Some(xo)),
        Kind::Sub => (None, Some(if xo2 > 0.0 { xo2 } else { xo })),
    }
}

/// One line per output describing what the layout will set (for the wizard's preview).
pub fn preview(l: &Layout, s: &DspState, xo_hz: f32, xo2_hz: f32) -> Vec<String> {
    let rs = roles(l, s);
    (0..OUTPUTS)
        .map(|o| match rs.iter().find(|r| r.out == o) {
            None => format!("Out {} · not used (muted)", o + 1),
            Some(r) if l.id == "custom" => format!("Out {} · {} · {} · stays as it is", o + 1, r.name, inputs_text(r.matrix)),
            Some(r) => {
                let f = match filters(r.kind, xo_hz, xo2_hz) {
                    (None, None) => "full range".to_string(),
                    (Some(h), None) => format!("high-pass {} LR 24", hz(h)),
                    (None, Some(lp)) => format!("low-pass {} LR 24", hz(lp)),
                    (Some(h), Some(lp)) => format!("band-pass {} – {} LR 24", hz(h), hz(lp)),
                };
                format!("Out {} · {} · {} · {f}", o + 1, r.name, inputs_text(r.matrix))
            }
        })
        .collect()
}

pub fn hz(f: f32) -> String {
    if f >= 1000.0 {
        format!("{:.1} kHz", f / 1000.0).replace(".0 kHz", " kHz")
    } else {
        format!("{f:.0} Hz")
    }
}

/// One polarity check: the outputs kept, the outputs flipped, a label and the crossover
/// they meet at.
#[derive(Clone, Debug)]
pub struct Pair {
    pub keep: Vec<usize>,
    pub flip: Vec<usize>,
    pub label: String,
    pub xo: f32,
}

/// Polarity checks for a layout, in the order to do them (mains + kick before kick + sub).
pub fn polarity_pairs(l: &Layout, s: &DspState, xo: f32, xo2: f32) -> Vec<Pair> {
    let rs = roles(l, s);
    let mut v = Vec::new();
    let of = |k: &dyn Fn(Kind) -> bool| rs.iter().filter(|r| k(r.kind)).map(|r| r.out).collect::<Vec<usize>>();
    let subs = of(&|k| k == Kind::Sub);
    let kicks = of(&|k| k == Kind::Kick);
    let mains = of(&|k| matches!(k, Kind::Main | Kind::Full));
    let xo = if xo > 0.0 { xo } else { 80.0 };
    if !kicks.is_empty() {
        if !mains.is_empty() {
            v.push(Pair { keep: mains, flip: kicks.clone(), label: "mains + kick".into(), xo });
        }
        if !subs.is_empty() {
            v.push(Pair { keep: kicks, flip: subs, label: "kick + sub".into(), xo: if xo2 > 0.0 { xo2 } else { xo / 2.0 } });
        }
    } else if !subs.is_empty() && !mains.is_empty() {
        v.push(Pair { keep: mains, flip: subs, label: "mains + sub".into(), xo });
    }
    for lo in rs.iter().filter(|r| r.kind == Kind::Low) {
        if let Some(hi) = rs.iter().find(|r| r.kind == Kind::High && r.matrix == lo.matrix) {
            v.push(Pair { keep: vec![lo.out], flip: vec![hi.out], label: format!("{} + {}", lo.name, hi.name), xo });
        }
    }
    v
}

// ---------------------------------------------------------------- state kept by the engine

/// The layout applied last and its crossovers.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub id: String,
    /// upper crossover (mains ↔ bass, woofer ↔ tweeter)
    pub xo: f32,
    /// lower crossover (sub ↔ kick), 0 = none
    pub xo2: f32,
}

#[derive(Default)]
pub struct CalState {
    setup: Mutex<Option<Setup>>,
    /// what the outputs had before a measurement hold (see `listen`)
    held: Mutex<Option<Held>>,
    /// set to stop `wait_new`
    stop_wait: std::sync::atomic::AtomicBool,
    /// per output: (title, uuid) of its measurement with the crossover filters opened up
    wide: Mutex<[Option<(String, String)>; OUTPUTS]>,
}

#[derive(Clone)]
struct Held {
    mute: Vec<bool>,
    phase: Vec<bool>,
    bypass: Vec<Vec<bool>>,
    /// crossover filters before they were opened up (`listen_wide`)
    cuts: Vec<(XFilter, XFilter)>,
    opened: bool,
    /// outputs playing during the hold, and whether their EQ was off
    playing: Vec<usize>,
    eq_off: bool,
}

impl CalState {
    /// Remembers the layout chosen last (calibration.json in the data folder).
    pub fn load(data_dir: &std::path::Path) -> Self {
        let setup = std::fs::read_to_string(data_dir.join("calibration.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| {
                Some(Setup {
                    id: v["setup"].as_str()?.to_string(),
                    xo: v["crossover_hz"].as_f64().unwrap_or(0.0) as f32,
                    xo2: v["crossover_low_hz"].as_f64().unwrap_or(0.0) as f32,
                })
            })
            .filter(|x| layout(&x.id).is_some());
        CalState { setup: Mutex::new(setup), ..Default::default() }
    }
    pub fn setup(&self) -> Option<Setup> {
        self.setup.lock().unwrap().clone()
    }
    /// Outputs measured with their crossover filters opened up: (title, uuid).
    pub fn wide(&self) -> [Option<(String, String)>; OUTPUTS] {
        self.wide.lock().unwrap().clone()
    }
}

/// The layout to use: the one given, else the one applied last, else "custom". Returns the
/// layout and its crossovers (upper, lower).
pub fn pick(e: &Engine, id: Option<&str>) -> Result<(&'static Layout, f32, f32), String> {
    let last = e.cal.setup();
    let id = id.map(str::to_string).or_else(|| last.as_ref().map(|x| x.id.clone())).unwrap_or_else(|| "custom".into());
    let l = layout(&id).ok_or_else(|| format!("unknown setup '{id}'; use one of {}", LAYOUTS.iter().map(|l| l.id).collect::<Vec<_>>().join(", ")))?;
    if l.id == "custom" {
        // read the crossovers from the current filters
        let s = e.snapshot();
        let rs = roles(l, &s);
        let f = |k: Kind, hp: bool| rs.iter().find(|r| r.kind == k).map(|r| if hp { s.outputs[r.out].lowcut.freq_hz } else { s.outputs[r.out].highcut.freq_hz });
        let up = f(Kind::Main, true).or(f(Kind::Kick, false)).or(f(Kind::Sub, false)).unwrap_or(0.0);
        let low = f(Kind::Kick, true).unwrap_or(0.0);
        return Ok((l, up, low));
    }
    let (xo, xo2) = match last.filter(|x| x.id == l.id) {
        Some(x) => (x.xo, x.xo2),
        None => (l.xo_hz, l.xo2_hz),
    };
    Ok((l, xo, xo2))
}

pub fn layouts_json() -> Value {
    let s = DspState::default();
    json!(LAYOUTS
        .iter()
        .map(|l| json!({"setup": l.id, "label": l.label, "about": l.about, "crossover_hz": l.xo_hz, "crossover_low_hz": l.xo2_hz,
            "outputs": roles(l, &s).iter().map(|r| json!({"output": r.out + 1, "name": r.name, "role": r.kind.word(), "inputs": inputs_text(r.matrix)})).collect::<Vec<_>>()}))
        .collect::<Vec<_>>())
}

/// Snap to the unit's frequency steps.
fn snap(f: f32) -> f32 {
    crate::protocol::freq_from_idx(crate::protocol::freq_to_idx(f))
}

/// Check and snap a layout's crossovers. The lower one must sit at least half an octave below
/// the upper one, so the kick bass has a band of its own.
fn check_xo(l: &Layout, xo: Option<f32>, xo2: Option<f32>) -> Result<(f32, f32), String> {
    let xo = if l.xo_hz > 0.0 { snap(xo.unwrap_or(l.xo_hz).clamp(40.0, 8000.0)) } else { 0.0 };
    let xo2 = if l.xo2_hz > 0.0 { snap(xo2.unwrap_or(l.xo2_hz).clamp(30.0, 200.0)) } else { 0.0 };
    if l.id == "2way" && xo < 800.0 {
        return Err("a 2-way crossover below 800 Hz would overload most tweeters; choose 800 Hz or more".into());
    }
    if xo2 > 0.0 && xo2 > xo / 1.41 {
        return Err(format!("the sub/kick crossover ({}) must be at least half an octave below the kick/mains crossover ({})", hz(xo2), hz(xo)));
    }
    Ok((xo, xo2))
}

fn set_cut(x: &mut crate::model::Output, kind: Kind, xo: f32, xo2: f32) {
    let (hp, lp) = filters(kind, xo, xo2);
    x.lowcut = XFilter { freq_hz: hp.unwrap_or(20.0), slope: if hp.is_some() { LR24 } else { 0 } };
    x.highcut = XFilter { freq_hz: lp.unwrap_or(20000.0), slope: if lp.is_some() { LR24 } else { 0 } };
}

fn remember(e: &Engine, l: &Layout, xo: f32, xo2: f32) {
    *e.cal.setup.lock().unwrap() = Some(Setup { id: l.id.to_string(), xo, xo2 });
    let _ = crate::settings::write_file(&e.data_dir.join("calibration.json"), json!({"setup": l.id, "crossover_hz": xo, "crossover_low_hz": xo2}).to_string());
}

fn xo_text(xo: f32, xo2: f32) -> String {
    match (xo > 0.0, xo2 > 0.0) {
        (true, true) => format!(", crossovers {} and {}", hz(xo2), hz(xo)),
        (true, false) => format!(", crossover {}", hz(xo)),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------- steps

/// Step 1: apply a layout. Saves a snapshot first and unlinks the outputs (each one gets its
/// own correction). `fresh` also flattens the EQ and resets level, delay and polarity.
pub fn apply_setup(e: &Engine, id: &str, xo_hz: Option<f32>, xo2_hz: Option<f32>, fresh: bool) -> Result<Value, String> {
    let l = layout(id).ok_or_else(|| format!("unknown setup '{id}'"))?;
    let (xo, xo2) = check_xo(l, xo_hz, xo2_hz)?;
    release(e);
    let snap = e.save_snapshot("before calibration")?;
    for ch in 4..8 {
        if e.links()[ch] != 0 {
            let _ = e.set_link(ch, ch, false);
        }
    }
    let s = e.snapshot();
    let rs = roles(l, &s);
    let custom = l.id == "custom";
    e.update_unlinked(|d| {
        for o in 0..OUTPUTS {
            let x = &mut d.outputs[o];
            match rs.iter().find(|r| r.out == o) {
                None => {
                    if !custom {
                        x.mute = true;
                    }
                }
                Some(r) => {
                    x.mute = false;
                    if !custom {
                        x.name = r.name.clone();
                        x.matrix = r.matrix;
                        set_cut(x, r.kind, xo, xo2);
                    }
                    if fresh {
                        x.peq = default_bands();
                        x.gain_db = 0.0;
                        x.delay_ms = 0.0;
                        x.phase_invert = false;
                    }
                }
            }
        }
    });
    remember(e, l, xo, xo2);
    for o in 0..OUTPUTS {
        e.rew.clear_curve(o);
    }
    *e.cal.wide.lock().unwrap() = Default::default();
    e.log(format!("calibration: set up as {}{}", l.label, xo_text(xo, xo2)));
    Ok(json!({"setup": l.id, "crossover_hz": xo, "crossover_low_hz": xo2, "snapshot_before": "before calibration", "snapshot_file": snap,
        "outputs": preview(l, &e.snapshot(), xo, xo2), "measure": rs.iter().map(|r| r.out + 1).collect::<Vec<_>>(),
        "note": "Outputs were unlinked so each one gets its own correction."}))
}

/// Change only the crossovers of the applied layout (e.g. to the ones `find_crossovers`
/// suggests). Measurements made with the old filters are dropped.
pub fn set_crossovers(e: &Engine, xo_hz: Option<f32>, xo2_hz: Option<f32>) -> Result<Value, String> {
    let (l, old, old2) = pick(e, None)?;
    if l.id == "custom" || l.xo_hz <= 0.0 {
        return Err("set up a layout with a crossover first (calibration_setup)".into());
    }
    let (xo, xo2) = check_xo(l, xo_hz.or(Some(old)), xo2_hz.or(Some(old2)))?;
    release(e);
    let s = e.snapshot();
    let rs = roles(l, &s);
    e.update_unlinked(|d| {
        for r in &rs {
            set_cut(&mut d.outputs[r.out], r.kind, xo, xo2);
        }
    });
    remember(e, l, xo, xo2);
    let changed = (xo - old).abs() > 0.5 || (xo2 - old2).abs() > 0.5;
    if changed {
        for o in 0..OUTPUTS {
            e.rew.clear_curve(o);
        }
    }
    e.log(format!("calibration: crossovers set{}", xo_text(xo, xo2)));
    Ok(json!({"crossover_hz": xo, "crossover_low_hz": xo2, "outputs": preview(l, &e.snapshot(), xo, xo2),
        "note": if changed { "Earlier EQ measurements were dropped: measure every output again with the new filters." } else { "unchanged" }}))
}

fn hold_base(e: &Engine, held: &Option<Held>) -> Held {
    let s = e.snapshot();
    held.clone().unwrap_or(Held {
        mute: s.outputs.iter().map(|x| x.mute).collect(),
        phase: s.outputs.iter().map(|x| x.phase_invert).collect(),
        bypass: s.outputs.iter().map(|x| x.peq.iter().map(|b| b.bypass).collect()).collect(),
        cuts: s.outputs.iter().map(|x| (x.lowcut.clone(), x.highcut.clone())).collect(),
        opened: false,
        playing: vec![],
        eq_off: false,
    })
}

/// Hold the outputs for a measurement: only `play` sounds (the others muted), their EQ
/// bypassed when `eq_off`, and the polarity of `flip` inverted. `release` puts it all back.
/// This is how a measurement started in REW itself (free REW) gets the right conditions.
pub fn listen(e: &Engine, play: &[usize], eq_off: bool, flip: &[usize]) -> Value {
    let mut held = e.cal.held.lock().unwrap();
    let base = hold_base(e, &held);
    *held = Some(Held { playing: play.to_vec(), eq_off, opened: false, ..base.clone() });
    drop(held);
    e.update_unlinked(|d| {
        for k in 0..OUTPUTS {
            let x = &mut d.outputs[k];
            x.mute = !play.contains(&k);
            x.phase_invert = base.phase[k] ^ flip.contains(&k);
            for (b, by) in x.peq.iter_mut().zip(&base.bypass[k]) {
                b.bypass = *by || (eq_off && play.contains(&k));
            }
            if base.opened {
                x.lowcut = base.cuts[k].0.clone();
                x.highcut = base.cuts[k].1.clone();
            }
        }
    });
    json!({"ok": true, "playing": play.iter().map(|k| k + 1).collect::<Vec<_>>(), "eq_off": eq_off,
        "flipped": flip.iter().map(|k| k + 1).collect::<Vec<_>>(), "note": "call calibration_release when the measurement is done"})
}

/// The filters an output gets while it is measured to find the crossover: the filters at the
/// crossover are opened up, but a protective high-pass stays where a driver could be hurt
/// (kick bass 30 Hz, mains 45 Hz, tweeter half the crossover and never below 800 Hz).
pub fn wide_cuts(kind: Kind, xo: f32, now: &(XFilter, XFilter)) -> (XFilter, XFilter) {
    let off_hi = XFilter { freq_hz: 20000.0, slope: 0 };
    let hp = |f: f32| XFilter { freq_hz: snap(f), slope: LR24 };
    match kind {
        Kind::Full => now.clone(),
        Kind::Sub | Kind::Low => (now.0.clone(), off_hi),
        Kind::Kick => (hp(30.0), off_hi),
        Kind::Main => (hp(45.0), now.1.clone()),
        Kind::High => (hp((xo * 0.5).max(800.0)), now.1.clone()),
    }
}

/// Like `listen` for one output, with its crossover filters opened up (see `wide_cuts`) and its
/// EQ off: the measurement shows how far the speaker itself reaches, to choose the crossover.
pub fn listen_wide(e: &Engine, o: usize) -> Result<Value, String> {
    let (l, xo, _) = pick(e, None)?;
    let s = e.snapshot();
    let r = roles(l, &s).into_iter().find(|r| r.out == o).ok_or_else(|| format!("Out {} is not part of the {} layout", o + 1, l.id))?;
    listen(e, &[o], true, &[]);
    let mut held = e.cal.held.lock().unwrap();
    let Some(h) = held.as_mut() else { return Err("could not hold the outputs".into()) };
    h.opened = true;
    let (lo, hi) = wide_cuts(r.kind, xo, &h.cuts[o]);
    drop(held);
    e.update_unlinked(|d| {
        d.outputs[o].lowcut = lo.clone();
        d.outputs[o].highcut = hi.clone();
    });
    let f = |x: &XFilter| if x.slope > 0 { hz(x.freq_hz) } else { "off".into() };
    Ok(json!({"ok": true, "playing": [o + 1], "eq_off": true, "high_pass": f(&lo), "low_pass": f(&hi),
        "note": "crossover filters opened up for this measurement; keep the level moderate. Then call calibration_take (or calibration_release)."}))
}

/// Undo `listen` (mutes, polarity, EQ bypass and opened filters as before). Also stops the
/// test noise.
pub fn release(e: &Engine) -> Value {
    e.test_tone(tone::OFF, 0);
    let Some(h) = e.cal.held.lock().unwrap().take() else { return json!({"ok": true, "was_holding": false}) };
    e.update_unlinked(|d| {
        for k in 0..OUTPUTS {
            let x = &mut d.outputs[k];
            x.mute = h.mute[k];
            x.phase_invert = h.phase[k];
            for (b, by) in x.peq.iter_mut().zip(&h.bypass[k]) {
                b.bypass = *by;
            }
            if h.opened {
                x.lowcut = h.cuts[k].0.clone();
                x.highcut = h.cuts[k].1.clone();
            }
        }
    });
    json!({"ok": true, "was_holding": true})
}

/// Which outputs are held for a measurement right now, with the EQ off, and with the
/// crossover filters opened up.
pub fn holding(e: &Engine) -> Option<(Vec<usize>, bool, bool)> {
    e.cal.held.lock().unwrap().as_ref().map(|h| (h.playing.clone(), h.eq_off, h.opened))
}

/// Pink noise from the unit's own generator on one output (the others muted), or stop it.
pub fn noise(e: &Engine, out: Option<usize>) -> Value {
    match out {
        Some(o) => {
            listen(e, &[o], false, &[]);
            e.test_tone(tone::PINK, 0);
            json!({"ok": true, "playing": "pink noise", "output": o + 1})
        }
        None => {
            release(e);
            json!({"ok": true, "playing": "nothing"})
        }
    }
}

/// Wait (up to 10 minutes) until REW holds a measurement newer than the newest one now,
/// e.g. after the person pressed Measure in REW. Returns its (title, uuid).
pub fn wait_new(e: &Engine) -> Result<(String, String), String> {
    use std::sync::atomic::Ordering;
    e.cal.stop_wait.store(false, Ordering::Relaxed);
    let before = rew::newest(e)?.map(|x| x.1);
    let t = std::time::Instant::now();
    while t.elapsed() < std::time::Duration::from_secs(600) {
        std::thread::sleep(std::time::Duration::from_millis(700));
        if e.cal.stop_wait.load(Ordering::Relaxed) {
            return Err("stopped waiting for REW".into());
        }
        if let Ok(Some(n)) = rew::newest(e) {
            if Some(&n.1) != before.as_ref() {
                // let REW finish writing it
                std::thread::sleep(std::time::Duration::from_millis(600));
                return Ok(n);
            }
        }
    }
    Err("no new REW measurement within 10 minutes".into())
}

pub fn stop_waiting(e: &Engine) {
    e.cal.stop_wait.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Take REW's newest (or a named) measurement as the one of output `o`, made while held with
/// `listen`; then release the hold. A measurement made with the filters opened up
/// (`listen_wide`) is kept for finding the crossovers instead of for the EQ.
pub fn take(e: &Engine, o: usize, id: Option<&str>) -> Result<Value, String> {
    let (eq_was_off, opened) = holding(e).map(|h| (h.1, h.2)).unwrap_or((true, false));
    release(e);
    rew::wait_sent(e);
    if opened {
        return take_wide(e, o, id);
    }
    rew::show_on_graph(e, o, id, !eq_was_off)
}

fn take_wide(e: &Engine, o: usize, id: Option<&str>) -> Result<Value, String> {
    let (title, uuid) = match id {
        Some(i) => {
            let u = rew::resolve_id(e, i)?;
            (rew::title_of(e, &u).unwrap_or_else(|| format!("Out {} open", o + 1)), u)
        }
        None => rew::newest(e)?.ok_or("REW has no measurements yet")?,
    };
    e.cal.wide.lock().unwrap()[o] = Some((title.clone(), uuid.clone()));
    e.log(format!("calibration: Out {} measured with its crossover opened", o + 1));
    Ok(json!({"output": o + 1, "measurement": {"title": title, "uuid": uuid}, "kept_for": "finding the crossover"}))
}

/// REW Pro: measure output `o` with its crossover filters opened up (REW starts the sweep).
pub fn measure_wide(e: &Engine, o: usize, name: String) -> Result<Value, String> {
    listen_wide(e, o)?;
    rew::wait_sent(e);
    let m = rew::measure(e, None, Some(name), false, false);
    release(e);
    let m = m?;
    let u = m.pointer("/measurement/uuid").and_then(|v| v.as_str()).unwrap_or("").to_string();
    take_wide(e, o, Some(&u))
}

// ---------------------------------------------------------------- finding the crossovers

/// Where a speaker plays at full strength, to judge its measurement from.
fn core_band(k: Kind) -> (f32, f32) {
    match k {
        Kind::Sub => (25.0, 70.0),
        Kind::Kick => (70.0, 200.0),
        Kind::Main | Kind::Full => (200.0, 3000.0),
        Kind::Low => (100.0, 800.0),
        Kind::High => (3000.0, 12000.0),
    }
}

/// Where a crossover between these two kinds may go.
fn xo_range(lower: Kind, upper: Kind) -> (f32, f32) {
    match (lower, upper) {
        (Kind::Sub, Kind::Kick) => (40.0, 140.0),
        (Kind::Low, Kind::High) => (800.0, 5000.0),
        (Kind::Kick, _) => (80.0, 300.0),
        _ => (50.0, 200.0),
    }
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(|a, b| a.total_cmp(b));
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// The level a speaker plays at (median over its core band) and its −6 dB point going up
/// (`up`) or down from that band. The level must stay below for a quarter octave, so one room
/// dip is not taken for the end of the speaker. Returns (reference dB, −6 dB frequency).
pub fn edge(freqs: &[f32], db: &[f32], core: (f32, f32), up: bool) -> Option<(f32, f32)> {
    let core_v: Vec<f32> = freqs.iter().zip(db).filter(|(f, _)| **f >= core.0 && **f <= core.1).map(|(_, d)| *d).collect();
    if core_v.len() < 3 {
        return None;
    }
    let reference = median(core_v);
    let limit = reference - 6.0;
    let centre = (core.0 * core.1).sqrt();
    let idx: Vec<usize> = if up {
        (0..freqs.len()).filter(|&i| freqs[i] >= centre).collect()
    } else {
        (0..freqs.len()).filter(|&i| freqs[i] <= centre).rev().collect()
    };
    for (n, &i) in idx.iter().enumerate() {
        if db[i] < limit && idx[n..].iter().take(6).all(|&j| db[j] < limit) {
            return Some((reference, freqs[i]));
        }
    }
    Some((reference, idx.last().map(|&i| freqs[i]).unwrap_or(centre)))
}

/// A crossover between a lower speaker that fades out at `a_hi` and an upper one that fades in
/// at `b_lo` (their −6 dB points): the middle of their overlap (geometric), kept in `range`.
/// Returns (crossover, overlap in octaves; negative = a gap).
pub fn suggest(a_hi: f32, b_lo: f32, range: (f32, f32)) -> (f32, f32) {
    let x = (a_hi * b_lo).sqrt().clamp(range.0, range.1);
    (x, (a_hi / b_lo).log2())
}

/// Read the open-filter measurements of the layout's speakers and suggest the crossovers. The
/// speakers on each side of a crossover are compared (several on one side: the weakest one
/// decides). With `apply`, the suggestion is set right away.
pub fn find_crossovers(e: &Engine, apply: bool) -> Result<Value, String> {
    let (l, xo, xo2) = pick(e, None)?;
    if l.xo_hz <= 0.0 {
        return Err("this layout has no crossover".into());
    }
    let s = e.snapshot();
    let rs = roles(l, &s);
    let wide = e.cal.wide();
    let present = |k: Kind| rs.iter().any(|r| r.kind == k);
    // (lower kind, upper kind, the upper crossover?)
    let mut bounds: Vec<(Kind, Kind, bool)> = Vec::new();
    if present(Kind::Kick) {
        bounds.push((Kind::Kick, Kind::Main, true));
        if present(Kind::Sub) {
            bounds.push((Kind::Sub, Kind::Kick, false));
        }
    } else if present(Kind::Sub) {
        bounds.push((Kind::Sub, Kind::Main, true));
    } else if present(Kind::Low) {
        bounds.push((Kind::Low, Kind::High, true));
    }
    let mut cache: Vec<Option<(Vec<f32>, Vec<f32>)>> = vec![None; OUTPUTS];
    let mut out = Vec::new();
    let (mut new_xo, mut new_xo2) = (xo, xo2);
    for (lk, uk, upper) in bounds {
        let mut lows = Vec::new();
        let mut highs = Vec::new();
        for r in rs.iter().filter(|r| r.kind == lk || r.kind == uk) {
            let (_, uuid) = wide[r.out].clone().ok_or_else(|| format!("Out {} {} has not been measured with its crossover opened yet", r.out + 1, r.name))?;
            if cache[r.out].is_none() {
                cache[r.out] = Some(rew::response(e, &uuid, "1/3")?);
            }
            let (f, d) = cache[r.out].as_ref().unwrap();
            let (reference, at) = edge(f, d, core_band(r.kind), r.kind == lk).ok_or_else(|| format!("Out {}: the measurement does not cover its range", r.out + 1))?;
            let key = if r.kind == lk { "fades_out_above_hz" } else { "fades_in_from_hz" };
            let mut row = json!({"output": r.out + 1, "name": r.name, "role": r.kind.word(), "level_db": (reference * 10.0).round() / 10.0});
            row[key] = json!(at.round());
            if r.kind == lk {
                lows.push((at, row));
            } else {
                highs.push((at, row));
            }
        }
        // the weakest speaker on each side decides
        let a_hi = lows.iter().map(|x| x.0).fold(f32::MAX, f32::min);
        let b_lo = highs.iter().map(|x| x.0).fold(0.0, f32::max);
        let (mut x, overlap) = suggest(a_hi, b_lo, xo_range(lk, uk));
        if l.id == "2way" {
            x = x.max(800.0);
        }
        let x = snap(x);
        if upper {
            new_xo = x;
        } else {
            new_xo2 = x;
        }
        let advice = if overlap < 0.0 {
            format!("gap of {:.1} octave: neither speaker plays fully at {}; expect a dip there. Move them closer together or nearer a wall, or accept the dip.", -overlap, hz(x))
        } else if overlap < 1.0 {
            format!("they overlap by only {overlap:.1} octave: {} is the best compromise; check the result carefully.", hz(x))
        } else {
            format!("they overlap by {overlap:.1} octaves: {} sits safely inside both.", hz(x))
        };
        out.push(json!({"between": format!("{} and {}", lk.word(), uk.word()), "lower": lows.into_iter().map(|x| x.1).collect::<Vec<_>>(),
            "upper": highs.into_iter().map(|x| x.1).collect::<Vec<_>>(), "overlap_octaves": (overlap * 10.0).round() / 10.0,
            "suggested_hz": x, "now_hz": if upper { xo } else { xo2 }, "advice": advice}));
    }
    // keep the kick's own band at least half an octave wide
    if new_xo2 > 0.0 && new_xo2 > new_xo / 1.41 {
        new_xo2 = snap(new_xo / 1.45);
    }
    // the measured curves (thinned to 1/12 octave) so the wizard can show them
    let curves: Vec<Value> = rs
        .iter()
        .filter_map(|r| {
            let (f, d) = cache[r.out].as_ref()?;
            let (f, d) = thin(f, d);
            Some(json!({"output": r.out + 1, "name": r.name, "role": r.kind.word(), "freqs": f, "db": d}))
        })
        .collect();
    let mut res = json!({"setup": l.id, "crossover_hz": new_xo, "crossover_low_hz": new_xo2, "crossovers": out, "curves": curves,
        "method": "each speaker's −6 dB point (1/3-octave smoothed, measured with its crossover opened); the crossover goes in the middle of the overlap"});
    if apply {
        res["applied"] = set_crossovers(e, Some(new_xo), Some(new_xo2))?;
    }
    Ok(res)
}

/// A response thinned to about 1/12 octave between 15 Hz and 22 kHz (values rounded to 0.1 dB).
pub fn thin(f: &[f32], d: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let (mut of, mut od) = (Vec::new(), Vec::new());
    let mut next = 15.0f32;
    for (x, y) in f.iter().zip(d) {
        if *x >= next && *x <= 22000.0 && y.is_finite() {
            of.push(x.round());
            od.push((y * 10.0).round() / 10.0);
            next = x * 2f32.powf(1.0 / 12.0);
        }
    }
    (of, od)
}

/// Match the levels of the measured outputs: everything is turned down to the quietest one
/// (never up), subs end `sub_boost_db` above the mains. Uses the kept REW measurements.
pub fn balance(e: &Engine, id: Option<&str>, sub_boost_db: f32) -> Result<Value, String> {
    let (l, _, _) = pick(e, id)?;
    let s = e.snapshot();
    let rs = roles(l, &s);
    let mut lv = Vec::new();
    for r in &rs {
        let c = e.rew.curve(r.out).ok_or_else(|| format!("Out {} has not been measured yet", r.out + 1))?;
        lv.push((r, c.reference_db + (s.outputs[r.out].gain_db - c.gain_then)));
    }
    if lv.is_empty() {
        return Err("no outputs to balance".into());
    }
    let mains: Vec<f32> = lv.iter().filter(|(r, _)| !r.kind.is_sub()).map(|x| x.1).collect();
    let target = if mains.is_empty() { lv.iter().map(|x| x.1).fold(f32::MAX, f32::min) } else { mains.iter().copied().fold(f32::MAX, f32::min) };
    let boost = sub_boost_db.clamp(0.0, 10.0);
    let mut changes = Vec::new();
    let mut new = s.clone();
    for (r, level) in &lv {
        let want = if r.kind.is_sub() && !mains.is_empty() { target + boost } else { target };
        let g = (s.outputs[r.out].gain_db + want - level).clamp(-60.0, 12.0);
        new.outputs[r.out].gain_db = g;
        changes.push((r, *level, g));
    }
    // more than 20 dB apart is not a level difference between speakers but a bad measurement
    // (wrong output measured, mic moved, or a target level from where the speaker does not play)
    if let Some((r, level, _)) = changes.iter().find(|(r, _, g)| (g - s.outputs[r.out].gain_db).abs() > 20.0) {
        return Err(format!(
            "Out {} {} would change by more than 20 dB (measured {:.1} dB, the others around {:.1} dB). That points to a bad measurement – measure it again (right output, mic in place) before matching levels.",
            r.out + 1, r.name, level, target
        ));
    }
    new.normalize();
    e.update_unlinked(|d| {
        for (r, _, _) in &changes {
            d.outputs[r.out].gain_db = new.outputs[r.out].gain_db;
        }
    });
    e.log("calibration: levels matched");
    Ok(json!({"target_db_spl": (target * 10.0).round() / 10.0, "sub_boost_db": boost,
        "outputs": changes.iter().map(|(r, level, _)| json!({"output": r.out + 1, "name": r.name, "measured_db_spl": (level * 10.0).round() / 10.0,
            "gain_before_db": s.outputs[r.out].gain_db, "gain_db": new.outputs[r.out].gain_db})).collect::<Vec<_>>()}))
}

/// Which polarity wins: the measurement with more level around the crossover.
/// Returns (as set dB, flipped dB, keep flipped).
fn compare(e: &Engine, a: &str, b: &str, xo: f32) -> Result<(f32, f32, bool), String> {
    let la = rew::band_level(e, a, xo / 2.0, xo * 2.0)?;
    let lb = rew::band_level(e, b, xo / 2.0, xo * 2.0)?;
    Ok((la, lb, lb > la + 0.5))
}

fn set_flip(e: &Engine, flip: &[usize], on: bool, base: &DspState) {
    e.update_unlinked(|d| {
        for &k in flip {
            d.outputs[k].phase_invert = base.outputs[k].phase_invert ^ on;
        }
    });
}

fn pair_json(p: &Pair, a: f32, b: f32, flipped: bool) -> Value {
    json!({"pair": p.label, "crossover_hz": p.xo, "outputs_flipped": p.flip.iter().map(|k| k + 1).collect::<Vec<_>>(),
        "as_set_db": (a * 10.0).round() / 10.0, "flipped_db": (b * 10.0).round() / 10.0,
        "kept": if flipped { "flipped" } else { "as set" }, "difference_db": ((a - b).abs() * 10.0).round() / 10.0})
}

/// Sub (kick, tweeter) polarity. With `measured` = (as set, flipped) REW measurements made by
/// the user (free REW: `listen` with `flip` for the second one), it only compares them.
/// Without, REW (Pro) measures each pair twice itself. The louder result around that pair's
/// crossover is kept.
pub fn polarity(e: &Engine, id: Option<&str>, pair: usize, measured: Option<(String, String)>) -> Result<Value, String> {
    let (l, xo, xo2) = pick(e, id)?;
    release(e);
    let saved = e.snapshot();
    let pairs = polarity_pairs(l, &saved, xo, xo2);
    if pairs.is_empty() {
        return Err("this setup has no sub, kick bass or tweeter to align".into());
    }
    if let Some((a, b)) = measured {
        let p = pairs.get(pair).ok_or("no such pair")?;
        let (la, lb, flipped) = compare(e, &a, &b, p.xo)?;
        set_flip(e, &p.flip, flipped, &saved);
        e.log(format!("calibration: {} polarity {}", p.label, if flipped { "flipped" } else { "kept" }));
        return Ok(json!({"checks": [pair_json(p, la, lb, flipped)]}));
    }
    let mut out = Vec::new();
    let res = (|| -> Result<(), String> {
        for p in &pairs {
            let base = e.snapshot();
            let play: Vec<usize> = p.keep.iter().chain(p.flip.iter()).copied().collect();
            listen(e, &play, false, &[]);
            rew::wait_sent(e);
            let m1 = rew::measure(e, None, Some(format!("{} as set", p.label)), false, false)?;
            listen(e, &play, false, &p.flip);
            rew::wait_sent(e);
            let m2 = rew::measure(e, None, Some(format!("{} flipped", p.label)), false, false)?;
            release(e);
            let u = |m: &Value| m.pointer("/measurement/uuid").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let (la, lb, flipped) = compare(e, &u(&m1), &u(&m2), p.xo)?;
            set_flip(e, &p.flip, flipped, &base);
            out.push(pair_json(p, la, lb, flipped));
        }
        Ok(())
    })();
    release(e);
    res?;
    e.log("calibration: polarity checked");
    Ok(json!({"checks": out}))
}

/// Where a calibration stands (for the wizards and the agent).
pub fn status_json(e: &Engine) -> Value {
    let s = e.snapshot();
    let (l, xo, xo2) = pick(e, None).unwrap_or((&LAYOUTS[LAYOUTS.len() - 1], 0.0, 0.0));
    let rs = roles(l, &s);
    let wide = e.cal.wide();
    let outs: Vec<Value> = rs
        .iter()
        .map(|r| json!({"output": r.out + 1, "name": r.name, "role": r.kind.word(), "gain_db": s.outputs[r.out].gain_db,
            "polarity_inverted": s.outputs[r.out].phase_invert, "measurement": rew::curve_summary(e, r.out),
            "crossover_measurement": wide[r.out].as_ref().map(|w| json!({"title": w.0, "uuid": w.1}))}))
        .collect();
    json!({"setup": l.id, "label": l.label, "crossover_hz": xo, "crossover_low_hz": xo2, "set_up": e.cal.setup().is_some(), "outputs": outs,
        "polarity_pairs": polarity_pairs(l, &s, xo, xo2).iter().map(|p| json!({"label": p.label, "crossover_hz": p.xo, "outputs": p.keep.iter().map(|k| k + 1).collect::<Vec<_>>(), "flip": p.flip.iter().map(|k| k + 1).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "connected": e.link.is_online(), "suggested_slot": free_slot(e) + 1})
}

/// First unused preset slot (from the unit's preset table), else the current one.
pub fn free_slot(e: &Engine) -> usize {
    let g = e.shared.lock().unwrap();
    let used = |i: usize| g.preset_used.get(i).copied().unwrap_or(false) || !g.preset_names[i].trim().is_empty();
    (0..g.preset_names.len()).find(|&i| !used(i)).or(g.current_preset.map(|c| c as usize)).unwrap_or(0)
}

/// Last step: keep the result as a snapshot (always) and store it in a preset slot of the unit.
pub fn save(e: &Engine, slot: usize, name: &str) -> Result<Value, String> {
    let name = name.trim();
    let name = if name.is_empty() { "Calibrated".to_string() } else { name.chars().take(14).collect() };
    release(e);
    e.update_unlinked(|d| d.preset_name = name.clone());
    let snap = e.save_snapshot(&name)?;
    let stored = if e.link.is_online() {
        e.store_preset(slot as u8, &name)?;
        true
    } else {
        false
    };
    Ok(json!({"name": name, "snapshot": snap, "preset": if stored { json!(slot + 1) } else { Value::Null },
        "note": if stored { format!("stored in preset {} on the unit", slot + 1) } else { "the unit is not connected: kept as a snapshot only (load it and store it later)".to_string() }}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layouts_fit_the_unit() {
        for l in &LAYOUTS {
            assert!(l.roles.len() <= OUTPUTS);
            for (n, _, m) in l.roles {
                assert!(n.len() <= 8 && *m != 0 && *m < 16, "{}", l.id);
            }
            if l.xo2_hz > 0.0 {
                assert!(l.xo2_hz <= l.xo_hz / 1.41, "{}", l.id);
            }
        }
        let s = DspState::default();
        let l = layout("2.2").unwrap();
        assert_eq!(polarity_pairs(l, &s, 80.0, 0.0).len(), 1);
        assert_eq!(polarity_pairs(layout("2way").unwrap(), &s, 2000.0, 0.0).len(), 2);
        assert!(preview(l, &s, 80.0, 0.0)[2].contains("low-pass 80 Hz"));
        let k = layout("2.1.1").unwrap();
        let p = preview(k, &s, 160.0, 80.0);
        assert!(p[0].contains("high-pass 160 Hz") && p[2].contains("band-pass 80 Hz – 160 Hz") && p[3].contains("low-pass 80 Hz"), "{p:?}");
        let pp = polarity_pairs(k, &s, 160.0, 80.0);
        assert_eq!((pp.len(), pp[0].xo, pp[1].xo, pp[1].flip.clone()), (2, 160.0, 80.0, vec![3]));
    }

    /// A synthetic sub that fades out above 100 Hz (with a narrow room dip at 50 Hz) and a kick
    /// that fades in below 70 Hz: the −6 dB points are found past the dip, and the crossover
    /// lands between them.
    #[test]
    fn crossover_from_open_measurements() {
        let freqs: Vec<f32> = (0..200).map(|i| 15.0 * 2f32.powf(i as f32 / 24.0)).collect();
        let sub: Vec<f32> = freqs.iter().map(|f| 90.0 - 24.0 * (f / 100.0).log2().max(0.0) - if (49.0..53.0).contains(f) { 9.0 } else { 0.0 }).collect();
        let kick: Vec<f32> = freqs.iter().map(|f| 88.0 - 24.0 * (70.0 / f).log2().max(0.0) - 24.0 * (f / 400.0).log2().max(0.0)).collect();
        let (ref_s, s_hi) = edge(&freqs, &sub, core_band(Kind::Sub), true).unwrap();
        let (ref_k, k_lo) = edge(&freqs, &kick, core_band(Kind::Kick), false).unwrap();
        assert!((ref_s - 90.0).abs() < 0.5 && (ref_k - 88.0).abs() < 0.5, "{ref_s} {ref_k}");
        assert!((110.0..125.0).contains(&s_hi), "{s_hi}");
        assert!((55.0..65.0).contains(&k_lo), "{k_lo}");
        let (x, overlap) = suggest(s_hi, k_lo, xo_range(Kind::Sub, Kind::Kick));
        assert!((80.0..90.0).contains(&x) && overlap > 0.8, "{x} {overlap}");
        // a gap is reported as a negative overlap
        assert!(suggest(60.0, 120.0, (40.0, 140.0)).1 < 0.0);
    }
}
