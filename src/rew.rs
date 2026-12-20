//! Bridge to REW (Room EQ Wizard) through REW's own local REST API.
//!
//! Checked against REW 5.40 (API 0.9.9; REW serves its spec at http://127.0.0.1:4735/doc.json):
//! * arrays (magnitude, phase) come as Base64 of big-endian 32-bit floats,
//! * `POST /application/blocking true` makes actions answer only when finished,
//! * the "Generic / Configurable PEQ" equaliser takes the DSP's limits (7 bands, ±12 dB),
//! * a flat target is `target-settings {"shape":"None"}`, then "Calculate target level" and
//!   "Match target" produce `PK` filters read with `GET /measurements/{id}/filters`.
//!
//! Every REW setting this module changes for a job (blocking, naming, configurable equaliser,
//! match-target settings) is read first and put back afterwards.

use crate::engine::Engine;
use crate::model::{self, DspState, PeqBand, BANDS, OUTPUTS};
use crate::response;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// REW only starts measurements through its API with a Pro upgrade licence.
pub const PRO_ONLY: &str = "REW starts measurements through its API only with a REW Pro upgrade licence. Without it: press Measure in REW yourself, then take REW's newest measurement (the calibration wizard and 'Show on graph' do that).";
const KINDS: [&str; 3] = ["peak", "low shelf", "high shelf"];
pub const DEFAULT_ADDR: &str = "127.0.0.1:4735";
const MEASURE_TIMEOUT: Duration = Duration::from_secs(240);
const ACTION_TIMEOUT: Duration = Duration::from_secs(90);

/// A measured response kept for the EQ graph (measured, and predicted with the current EQ).
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct Curve {
    pub out: usize,
    pub title: String,
    pub uuid: String,
    pub freqs: Vec<f32>,
    pub db: Vec<f32>,
    /// level drawn at 0 dB on the graph (REW's target level, or the passband median)
    pub reference_db: f32,
    /// the output's EQ and level while it was measured (bypassed bands if "EQ off" was used)
    pub eq_then: Vec<PeqBand>,
    pub gain_then: f32,
}

impl Curve {
    /// Predicted response with the EQ and level the output has now, relative to the reference.
    pub fn predicted(&self, peq_now: &[PeqBand], gain_now: f32) -> Vec<f32> {
        self.freqs
            .iter()
            .zip(&self.db)
            .map(|(&f, &d)| {
                let f = f as f64;
                let now: f64 = peq_now.iter().filter(|b| !b.bypass).map(|b| response::band_response_db(b, f)).sum();
                let then: f64 = self.eq_then.iter().filter(|b| !b.bypass).map(|b| response::band_response_db(b, f)).sum();
                d - self.reference_db + (now - then) as f32 + (gain_now - self.gain_then)
            })
            .collect()
    }
    pub fn relative(&self) -> Vec<f32> {
        self.db.iter().map(|d| d - self.reference_db).collect()
    }
}

#[derive(Clone, Default, Serialize)]
pub struct Job {
    /// what is running now
    pub busy: Option<String>,
    pub started_ms_ago: Option<u64>,
    /// the last finished job
    pub last_name: String,
    pub last: Option<Value>,
    pub error: Option<String>,
    pub seq: u64,
}

pub struct RewState {
    addr: Mutex<String>,
    job: Mutex<(Job, Option<Instant>)>,
    curves: Mutex<Vec<Option<Curve>>>,
    curves_rev: AtomicU64,
    /// where the curves are kept between runs
    file: Option<std::path::PathBuf>,
}

impl RewState {
    /// `data_dir`: measured curves are saved there (rew_curves.json) and loaded again at start.
    pub fn new(data_dir: Option<&std::path::Path>) -> Self {
        let file = data_dir.map(|d| d.join("rew_curves.json"));
        let mut curves: Vec<Option<Curve>> = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        curves.resize(OUTPUTS, None);
        RewState { addr: Mutex::new(DEFAULT_ADDR.into()), job: Mutex::new((Job::default(), None)), curves: Mutex::new(curves), curves_rev: AtomicU64::new(1), file }
    }
    fn save_curves(&self, c: &[Option<Curve>]) {
        if let Some(f) = &self.file {
            let _ = crate::settings::write_file(f, serde_json::to_string(c).unwrap_or_default());
        }
    }
    pub fn addr(&self) -> String {
        self.addr.lock().unwrap().clone()
    }
    pub fn set_addr(&self, a: &str) {
        let a = a.trim().trim_start_matches("http://").trim_end_matches('/');
        *self.addr.lock().unwrap() = if a.is_empty() { DEFAULT_ADDR.into() } else { a.to_string() };
    }
    pub fn job(&self) -> Job {
        let g = self.job.lock().unwrap();
        let mut j = g.0.clone();
        j.started_ms_ago = g.1.map(|t| t.elapsed().as_millis() as u64);
        j
    }
    pub fn curve(&self, out: usize) -> Option<Curve> {
        self.curves.lock().unwrap().get(out).cloned().flatten()
    }
    /// Every kept measurement (one per output), for saving a session.
    pub fn all_curves(&self) -> Vec<Option<Curve>> {
        self.curves.lock().unwrap().clone()
    }
    /// Replace the kept measurements (loading a session).
    pub fn set_all_curves(&self, mut v: Vec<Option<Curve>>) {
        v.resize(OUTPUTS, None);
        let mut g = self.curves.lock().unwrap();
        *g = v;
        self.save_curves(&g);
        drop(g);
        self.curves_rev.fetch_add(1, Ordering::Relaxed);
    }
    pub fn curves_rev(&self) -> u64 {
        self.curves_rev.load(Ordering::Relaxed)
    }
    pub fn clear_curve(&self, out: usize) {
        let mut g = self.curves.lock().unwrap();
        if let Some(c) = g.get_mut(out) {
            *c = None;
        }
        self.save_curves(&g);
        drop(g);
        self.curves_rev.fetch_add(1, Ordering::Relaxed);
    }
    fn set_curve(&self, c: Curve) {
        let o = c.out;
        let mut g = self.curves.lock().unwrap();
        g[o] = Some(c);
        self.save_curves(&g);
        drop(g);
        self.curves_rev.fetch_add(1, Ordering::Relaxed);
    }

    /// Run one REW job at a time (REW does one thing at a time too).
    pub fn exclusive<T>(&self, name: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String>
    where
        T: Serialize,
    {
        {
            let mut g = self.job.lock().unwrap();
            if let Some(b) = &g.0.busy {
                return Err(format!("REW is busy ({b}); try again when it has finished"));
            }
            g.0.busy = Some(name.into());
            g.1 = Some(Instant::now());
        }
        let r = f();
        let mut g = self.job.lock().unwrap();
        g.0.busy = None;
        g.1 = None;
        g.0.seq += 1;
        g.0.last_name = name.into();
        match &r {
            Ok(v) => {
                g.0.last = serde_json::to_value(v).ok();
                g.0.error = None;
            }
            Err(e) => {
                g.0.last = None;
                g.0.error = Some(e.clone());
            }
        }
        r
    }
}

/// Start a job in the background (for the windows); its result shows in `RewState::job`.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub fn spawn(e: &Arc<Engine>, name: &str, f: impl FnOnce(&Engine) -> Result<Value, String> + Send + 'static) -> Result<(), String> {
    if let Some(b) = e.rew.job().busy {
        return Err(format!("REW is busy ({b})"));
    }
    let e2 = e.clone();
    let n = name.to_string();
    std::thread::Builder::new()
        .name("rew-job".into())
        .spawn(move || {
            let _ = e2.rew.exclusive(&n, || f(&e2));
        })
        .map_err(|x| x.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------- tiny HTTP/1.1 client

fn http(addr: &str, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, String> {
    let sa = addr
        .to_socket_addrs()
        .map_err(|e| format!("bad REW address {addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("bad REW address {addr}"))?;
    let mut s = TcpStream::connect_timeout(&sa, Duration::from_secs(2))
        .map_err(|_| format!("REW is not reachable at {addr}. Start REW and turn on its API server (Preferences → API), then try again."))?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let b = body.map(|v| v.to_string()).unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
        b.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| format!("REW: {e}"))?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 16384];
    let mut head_end = None;
    loop {
        let n = match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if buf.is_empty() => return Err(format!("REW did not answer {method} {path} in time ({e})")),
            Err(_) => break,
        };
        buf.extend_from_slice(&chunk[..n]);
        if head_end.is_none() {
            head_end = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
        }
        if let Some(h) = head_end {
            let head = String::from_utf8_lossy(&buf[..h]).to_ascii_lowercase();
            if let Some(len) = head.lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())) {
                if buf.len() >= h + len {
                    break;
                }
            } else if head.contains("transfer-encoding: chunked") && buf.ends_with(b"0\r\n\r\n") {
                break;
            }
        }
    }
    let h = head_end.ok_or_else(|| format!("REW sent an incomplete answer to {method} {path}"))?;
    let head = String::from_utf8_lossy(&buf[..h]).to_string();
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut body = buf[h..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body = dechunk(&body);
    }
    let text = String::from_utf8_lossy(&body).to_string();
    let v = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text.trim().to_string()));
    if !(200..300).contains(&status) {
        let msg = v.get("message").and_then(|m| m.as_str()).map(str::to_string).unwrap_or_else(|| v.to_string().chars().take(200).collect());
        return Err(format!("REW refused {method} {path} ({status}): {msg}"));
    }
    Ok(v)
}

fn dechunk(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let Some(le) = b[i..].windows(2).position(|w| w == b"\r\n") else { break };
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[i..i + le]).trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
        i += le + 2;
        if size == 0 || i + size > b.len() {
            break;
        }
        out.extend_from_slice(&b[i..i + size]);
        i += size + 2;
    }
    out
}

fn b64_floats(s: &str) -> Vec<f32> {
    let mut bits = 0u32;
    let mut n = 0;
    let mut bytes = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        } as u32;
        bits = bits << 6 | v;
        n += 6;
        if n >= 8 {
            n -= 8;
            bytes.push((bits >> n) as u8);
        }
    }
    bytes.chunks_exact(4).map(|c| f32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect()
}

struct Rew {
    addr: String,
}

impl Rew {
    fn of(e: &Engine) -> Self {
        Rew { addr: e.rew.addr() }
    }
    fn get(&self, p: &str) -> Result<Value, String> {
        http(&self.addr, "GET", p, None, ACTION_TIMEOUT)
    }
    fn post(&self, p: &str, b: Value) -> Result<Value, String> {
        http(&self.addr, "POST", p, Some(&b), ACTION_TIMEOUT)
    }
    fn put(&self, p: &str, b: Value) -> Result<Value, String> {
        http(&self.addr, "PUT", p, Some(&b), ACTION_TIMEOUT)
    }
    /// Run `f` with REW's blocking mode on, then put the old mode back.
    fn blocking<T>(&self, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let before = self.get("/application/blocking").ok().and_then(|v| v.as_bool()).unwrap_or(false);
        self.post("/application/blocking", json!(true))?;
        let r = f();
        let _ = self.post("/application/blocking", json!(before));
        r
    }
    /// Measurements, oldest first: (index, title, uuid, date).
    fn list(&self) -> Result<Vec<(u32, String, String, String)>, String> {
        let v = self.get("/measurements")?;
        let mut out: Vec<_> = v
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, x)| {
                        Some((k.parse::<u32>().ok()?, x["title"].as_str().unwrap_or("").to_string(), x["uuid"].as_str()?.to_string(), x["date"].as_str().unwrap_or("").to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|m| m.0);
        Ok(out)
    }
    /// A measurement by index, UUID or title; the newest when none is given.
    fn resolve(&self, id: Option<&str>) -> Result<(String, String), String> {
        let l = self.list()?;
        let pick = match id.map(str::trim).filter(|s| !s.is_empty()) {
            None => l.last(),
            Some(s) => l.iter().find(|m| m.2 == s || m.0.to_string() == s).or_else(|| l.iter().rev().find(|m| m.1.eq_ignore_ascii_case(s))),
        };
        pick.map(|m| (m.2.clone(), m.1.clone())).ok_or_else(|| if l.is_empty() { "REW has no measurements yet".into() } else { format!("no REW measurement '{}'", id.unwrap_or("")) })
    }
    fn response(&self, uuid: &str, ppo: u32, smoothing: &str) -> Result<(Vec<f32>, Vec<f32>), String> {
        let url = |q: String| format!("/measurements/{uuid}/frequency-response{q}");
        // A measurement imported as frequency-response data (no impulse response) can only be
        // read at its own resolution: REW answers 500 to other ppo values. Then fall back to
        // the smoothing alone, then to the data as stored.
        let v = self
            .get(&url(format!("?ppo={ppo}&smoothing={}", smoothing.replace('/', "%2F"))))
            .or_else(|e| self.get(&url(format!("?smoothing={}", smoothing.replace('/', "%2F")))).map_err(|_| e.clone()))
            .or_else(|e| self.get(&url(String::new())).map_err(|_| e))?;
        let db = b64_floats(v["magnitude"].as_str().unwrap_or(""));
        let start = v["startFreq"].as_f64().unwrap_or(20.0);
        let freqs: Vec<f32> = match v["ppo"].as_f64().filter(|p| *p > 0.0) {
            Some(p) => (0..db.len()).map(|i| (start * 2f64.powf(i as f64 / p)) as f32).collect(),
            None => {
                let step = v["freqStep"].as_f64().unwrap_or(1.0);
                (0..db.len()).map(|i| (start + i as f64 * step) as f32).collect()
            }
        };
        if db.is_empty() {
            return Err("REW returned no response data for that measurement".into());
        }
        // keep the audible range only
        let (f, d): (Vec<f32>, Vec<f32>) = freqs.into_iter().zip(db).filter(|(f, _)| (15.0..=24000.0).contains(f)).unzip();
        Ok((f, d))
    }
}

// ---------------------------------------------------------------- jobs

fn out_label(s: &DspState, o: usize) -> String {
    let n = &s.outputs[o].name;
    if n.is_empty() {
        format!("Out {}", o + 1)
    } else {
        format!("Out {} {n}", o + 1)
    }
}

/// The frequency range an output plays (between its high-pass and low-pass), for auto-EQ.
pub fn passband(s: &DspState, o: usize) -> (f32, f32) {
    let x = &s.outputs[o];
    let lo = if x.lowcut.slope > 0 { x.lowcut.freq_hz.max(20.0) } else { 20.0 };
    let hi = if x.highcut.slope > 0 { x.highcut.freq_hz.min(20000.0) } else { 20000.0 };
    (lo.round(), hi.round().max(lo + 10.0))
}

/// REW's target level of a measurement (dB SPL), if it has one.
fn read_level(r: &Rew, uuid: &str) -> Option<f64> {
    r.get(&format!("/measurements/{uuid}/target-level")).ok().and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).or_else(|| v["level"].as_f64()))
}

fn median_in(freqs: &[f32], db: &[f32], lo: f32, hi: f32) -> f32 {
    let mut v: Vec<f32> = freqs.iter().zip(db).filter(|(f, _)| **f >= lo && **f <= hi).map(|(_, d)| *d).collect();
    if v.is_empty() {
        v = db.to_vec();
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

pub fn wait_sent(e: &Engine) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        if e.link.status().queued == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    std::thread::sleep(Duration::from_millis(250));
}

/// A REW measurement's UUID from its index, UUID or title (None = newest).
pub fn resolve_id(e: &Engine, id: &str) -> Result<String, String> {
    Rew::of(e).resolve(Some(id)).map(|x| x.0)
}

/// The title REW shows for a measurement (by uuid), if REW has it.
pub fn title_of(e: &Engine, uuid: &str) -> Option<String> {
    Rew::of(e).list().ok()?.into_iter().find(|m| m.2 == uuid).map(|m| m.1).filter(|t| !t.is_empty())
}

/// The newest REW measurement (title, uuid), if any.
pub fn newest(e: &Engine) -> Result<Option<(String, String)>, String> {
    Ok(Rew::of(e).list()?.last().map(|m| (m.1.clone(), m.2.clone())))
}

/// A REW measurement's response (frequencies, dB SPL), 24 points per octave, smoothed.
pub fn response(e: &Engine, uuid: &str, smoothing: &str) -> Result<(Vec<f32>, Vec<f32>), String> {
    Rew::of(e).response(uuid, 24, smoothing)
}

/// Average level (power average, dB SPL) of a REW measurement between `lo` and `hi`.
pub fn band_level(e: &Engine, uuid: &str, lo: f32, hi: f32) -> Result<f32, String> {
    let r = Rew::of(e);
    let (f, d) = r.response(uuid, 24, "1/6")?;
    let w: Vec<f32> = f.iter().zip(&d).filter(|(f, _)| **f >= lo && **f <= hi).map(|(_, d)| *d).collect();
    if w.is_empty() {
        return Err("the measurement has no points in that range".into());
    }
    let p = w.iter().map(|d| 10f32.powf(d / 10.0)).sum::<f32>() / w.len() as f32;
    Ok(10.0 * p.log10())
}

/// Stop a running REW sweep (REW's own "Cancel" measurement command).
pub fn cancel(e: &Engine) -> Result<Value, String> {
    http(&e.rew.addr(), "POST", "/measure/command", Some(&json!({"command": "Cancel"})), Duration::from_secs(5))
}

pub fn status(e: &Engine) -> Result<Value, String> {
    let r = Rew::of(e);
    let version = r.get("/version")?;
    let audio = r.get("/audio/status").unwrap_or(Value::Null);
    let list = r.list().unwrap_or_default();
    Ok(json!({
        "address": r.addr,
        "version": version["message"],
        "audio": audio,
        "measurements": list.iter().map(|m| json!({"id": m.0, "title": m.1, "uuid": m.2, "date": m.3})).collect::<Vec<_>>(),
    }))
}

/// Measure with REW's own sweep ("SPL" measurement, REW's current audio and level settings).
/// With `out`: optionally mute the other outputs and bypass this output's EQ while measuring,
/// then restore exactly those settings. The result is kept for the EQ graph.
pub fn measure(e: &Engine, out: Option<usize>, name: Option<String>, solo: bool, eq_off: bool) -> Result<Value, String> {
    let r = Rew::of(e);
    r.get("/version")?;
    let saved = e.snapshot();
    let title = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| out.map(|o| out_label(&saved, o)).unwrap_or_else(|| "openTracksDSP".into()));
    if let Some(o) = out {
        e.update_unlinked(|d| {
            if solo {
                for k in 0..OUTPUTS {
                    d.outputs[k].mute = k != o;
                }
            } else {
                d.outputs[o].mute = false;
            }
            if eq_off {
                for b in &mut d.outputs[o].peq {
                    b.bypass = true;
                }
            }
        });
        wait_sent(e);
    }
    let before_n = r.list().map(|l| l.last().map(|m| m.0).unwrap_or(0)).unwrap_or(0);
    let result = r.blocking(|| {
        let naming = r.get("/measure/naming").ok();
        let _ = r.put("/measure/naming", json!({"title": title, "namingOption": "Use as entered", "prefixMeasNameWithOutput": false}));
        let m = http(&r.addr, "POST", "/measure/command", Some(&json!({"command": "SPL"})), MEASURE_TIMEOUT);
        if let Some(n) = naming {
            let _ = r.post("/measure/naming", n);
        }
        m
    });
    if let Some(o) = out {
        e.update_unlinked(|d| {
            for k in 0..OUTPUTS {
                d.outputs[k].mute = saved.outputs[k].mute;
            }
            for (b, s) in d.outputs[o].peq.iter_mut().zip(&saved.outputs[o].peq) {
                b.bypass = s.bypass;
            }
        });
    }
    result.map_err(|x| if x.contains("Pro upgrade") { PRO_ONLY.to_string() } else { x })?;
    // REW normally answers when the sweep is done; if it answered early, wait for the result
    let t = Instant::now();
    let mut list = r.list()?;
    while list.last().map(|m| m.0).unwrap_or(0) <= before_n && t.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(1000));
        list = r.list()?;
    }
    let newest = list.last().filter(|m| m.0 > before_n).ok_or_else(|| {
        let err = r.get("/application/last-error").ok().and_then(|v| v["message"].as_str().map(str::to_string)).unwrap_or_default();
        format!("REW did not make a new measurement{}", if err.is_empty() { ". Check REW's audio settings and levels.".to_string() } else { format!(": {err}") })
    })?;
    let mut info = json!({"measurement": {"id": newest.0, "title": newest.1, "uuid": newest.2}, "muted_others": solo && out.is_some(), "eq_was_off": eq_off && out.is_some()});
    if let Some(o) = out {
        let (freqs, db) = r.response(&newest.2, 48, "1/12")?;
        let (lo, hi) = passband(&saved, o);
        let reference_db = median_in(&freqs, &db, lo.max(40.0), hi.min(12000.0));
        let mut eq_then = saved.outputs[o].peq.clone();
        // the whole-EQ bypass (0x3c) switches every band off as well
        if eq_off || saved.outputs[o].eq_bypass {
            eq_then.iter_mut().for_each(|b| b.bypass = true);
        }
        let c = Curve { out: o, title: newest.1.clone(), uuid: newest.2.clone(), freqs, db, reference_db, eq_then, gain_then: saved.outputs[o].gain_db };
        info["summary"] = summarize(&c, lo, hi, None);
        e.rew.set_curve(c);
        e.log(format!("REW measured {}", newest.1));
    }
    Ok(info)
}

/// Pull a REW measurement onto an output's EQ graph (for one measured outside this app).
pub fn show_on_graph(e: &Engine, out: usize, id: Option<&str>, measured_with_eq: bool) -> Result<Value, String> {
    let r = Rew::of(e);
    let (uuid, title) = r.resolve(id)?;
    let s = e.snapshot();
    let (freqs, db) = r.response(&uuid, 48, "1/12")?;
    let (lo, hi) = passband(&s, out);
    let reference_db = median_in(&freqs, &db, lo.max(40.0), hi.min(12000.0));
    let mut eq_then = s.outputs[out].peq.clone();
    if !measured_with_eq || s.outputs[out].eq_bypass {
        eq_then.iter_mut().for_each(|b| b.bypass = true);
    }
    let c = Curve { out, title: title.clone(), uuid: uuid.clone(), freqs, db, reference_db, eq_then, gain_then: s.outputs[out].gain_db };
    let sum = summarize(&c, lo, hi, None);
    e.rew.set_curve(c);
    Ok(json!({"measurement": {"title": title, "uuid": uuid}, "summary": sum}))
}

pub fn get_response(e: &Engine, id: Option<&str>, ppo: u32, smoothing: &str) -> Result<Value, String> {
    let r = Rew::of(e);
    let (uuid, title) = r.resolve(id)?;
    let (f, d) = r.response(&uuid, ppo.clamp(1, 96), smoothing)?;
    Ok(json!({"measurement": {"title": title, "uuid": uuid}, "unit": "dB SPL",
        "points": f.iter().zip(&d).map(|(f, d)| json!([(f * 10.0).round() / 10.0, (d * 100.0).round() / 100.0])).collect::<Vec<_>>()}))
}

#[derive(Clone, Debug)]
pub struct AutoEq {
    pub start_hz: Option<f32>,
    pub end_hz: Option<f32>,
    pub max_boost_db: f32,
    pub max_q: f32,
    pub flatness_db: f32,
    pub target_level_db: Option<f32>,
    pub apply: bool,
}

impl Default for AutoEq {
    fn default() -> Self {
        AutoEq { start_hz: None, end_hz: None, max_boost_db: 6.0, max_q: 10.0, flatness_db: 1.0, target_level_db: None, apply: true }
    }
}

fn to_bands(filters: &Value) -> Result<(Vec<PeqBand>, usize), String> {
    let mut v = Vec::new();
    for f in filters.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let t = f["type"].as_str().unwrap_or("None").to_ascii_uppercase();
        if !f["enabled"].as_bool().unwrap_or(true) || t == "NONE" {
            continue;
        }
        let kind = if t.starts_with("PK") || t.starts_with("PEAK") || t == "PEQ" {
            0
        } else if t.starts_with("LS") {
            1
        } else if t.starts_with("HS") {
            2
        } else {
            continue;
        };
        let freq = f["frequency"].as_f64().unwrap_or(0.0) as f32;
        let gain = f["gaindB"].as_f64().unwrap_or(0.0) as f32;
        if freq <= 0.0 || gain.abs() < 0.05 {
            continue;
        }
        let q = f["q"].as_f64().filter(|q| *q > 0.0).unwrap_or(if kind == 0 { 1.0 } else { 0.707 }) as f32;
        v.push(PeqBand { freq_hz: freq, gain_db: gain.clamp(-12.0, 12.0), q, kind, bypass: false });
    }
    let total = v.len();
    v.sort_by(|a, b| b.gain_db.abs().total_cmp(&a.gain_db.abs()));
    v.truncate(BANDS);
    v.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
    Ok((v, total))
}

fn fill_bands(found: &[PeqBand]) -> Vec<PeqBand> {
    let mut v = model::default_bands();
    for (i, b) in found.iter().take(BANDS).enumerate() {
        v[i] = b.clone();
    }
    v
}

/// Deviation from the reference inside [lo, hi]: measured, and predicted with `new_eq`.
fn summarize(c: &Curve, lo: f32, hi: f32, new_eq: Option<&[PeqBand]>) -> Value {
    let stats = |v: &[f32]| {
        let w: Vec<f32> = c.freqs.iter().zip(v).filter(|(f, _)| **f >= lo && **f <= hi).map(|(_, d)| *d).collect();
        if w.is_empty() {
            return json!(null);
        }
        let max = w.iter().fold(0f32, |m, d| m.max(d.abs()));
        let rms = (w.iter().map(|d| d * d).sum::<f32>() / w.len() as f32).sqrt();
        json!({"max_db": (max as f64 * 10.0).round() / 10.0, "rms_db": (rms as f64 * 10.0).round() / 10.0})
    };
    let mut v = json!({"range_hz": [lo, hi], "measured_deviation": stats(&c.relative())});
    if let Some(eq) = new_eq {
        v["predicted_deviation"] = stats(&c.predicted(eq, c.gain_then));
    }
    v
}

/// Deviation of an output's kept curve: as measured, and predicted with its EQ now.
pub fn curve_summary(e: &Engine, o: usize) -> Option<Value> {
    let c = e.rew.curve(o)?;
    let s = e.snapshot();
    let (lo, hi) = passband(&s, o);
    let mut v = summarize(&c, lo, hi, Some(&s.outputs[o].peq));
    v["title"] = json!(c.title);
    v["uuid"] = json!(c.uuid);
    v["eq_active_while_measured"] = json!(c.eq_then.iter().any(|b| !b.bypass && b.gain_db.abs() > 0.05));
    Some(v)
}

fn apply_bands(e: &Engine, out: usize, bands: Vec<PeqBand>, why: &str) -> Result<String, String> {
    let snap = format!("before {why} Out {}", out + 1);
    e.save_snapshot(&snap)?;
    e.update(|d| d.outputs[out].peq = bands);
    e.log(format!("{why}: new EQ on Out {} (snapshot '{snap}')", out + 1));
    Ok(snap)
}

/// Let REW calculate the EQ for a measurement (flat target, this DSP's limits) and apply it.
pub fn auto_eq(e: &Engine, out: usize, id: Option<&str>, opt: AutoEq) -> Result<Value, String> {
    let r = Rew::of(e);
    let (uuid, title) = r.resolve(id)?;
    let s = e.snapshot();
    let (plo, phi) = passband(&s, out);
    let lo = opt.start_hz.unwrap_or(plo).clamp(20.0, 19000.0);
    let hi = opt.end_hz.unwrap_or(phi).clamp(lo + 10.0, 20000.0);
    // the curve the filters will be added to
    let curve = match e.rew.curve(out).filter(|c| c.uuid == uuid) {
        Some(c) => c,
        None => {
            show_on_graph(e, out, Some(&uuid), false)?;
            e.rew.curve(out).ok_or("could not read the measurement")?
        }
    };
    // the measured level in the range being corrected (the target level's sanity check)
    let median = median_in(&curve.freqs, &curve.db, lo, hi);
    if curve.eq_then.iter().any(|b| !b.bypass && (b.gain_db.abs() > 0.05 || b.kind > 2)) {
        return Err("This measurement was made with the output's EQ on, so REW's filters would correct on top of it. Measure again with 'EQ off while measuring' so the new filters can replace the EQ.".into());
    }
    let filters = r.blocking(|| {
        let old_cfg = r.get("/eq/configurable-equaliser")?;
        let old_match = r.get("/eq/match-target-settings")?;
        let res = (|| {
            r.post("/eq/configurable-equaliser", json!({"filters": BANDS, "minFreq": 20.0, "maxFreq": 20000.0, "freqStep": 1.0,
                "minGain": -12.0, "maxGain": 12.0, "gainStep": 0.1, "minQ": 0.4, "maxQ": opt.max_q.clamp(0.5, 128.0), "qStep": 0.01, "qFormat": "RBJ"}))?;
            r.post(&format!("/measurements/{uuid}/equaliser"), json!({"manufacturer": "Generic", "model": "Configurable PEQ"}))?;
            r.put(&format!("/measurements/{uuid}/target-settings"), json!({"shape": "None"}))?;
            // the range first: REW calculates the target level over the match range
            r.post("/eq/match-target-settings", json!({"startFrequency": lo.round() as i32, "endFrequency": hi.round() as i32,
                "individualMaxBoostdB": opt.max_boost_db.clamp(0.0, 12.0).round() as i32, "overallMaxBoostdB": opt.max_boost_db.clamp(0.0, 12.0).round().min(3.0) as i32,
                "flatnessTargetdB": opt.flatness_db.clamp(0.5, 6.0).round().max(1.0) as i32, "allowNarrowFiltersBelow200Hz": true, "varyQAbove200Hz": true,
                "allowLowShelf": false, "allowHighShelf": false}))?;
            match opt.target_level_db {
                Some(l) => r.post(&format!("/measurements/{uuid}/target-level"), json!(l))?,
                None => {
                    r.post(&format!("/measurements/{uuid}/eq/command"), json!({"command": "Calculate target level"}))?;
                    // sanity check against the measured passband: a level far off (e.g. from a
                    // range where this speaker does not play) would make REW boost or cut wildly
                    let got = read_level(&r, &uuid);
                    match got {
                        Some(l) if (l - median as f64).abs() <= 12.0 => Value::Null,
                        _ => r.post(&format!("/measurements/{uuid}/target-level"), json!(median as f64))?,
                    }
                }
            };
            r.post(&format!("/measurements/{uuid}/eq/command"), json!({"command": "Match target"}))?;
            let level = read_level(&r, &uuid);
            Ok((r.get(&format!("/measurements/{uuid}/filters"))?, level))
        })();
        let _ = r.post("/eq/configurable-equaliser", old_cfg);
        let _ = r.post("/eq/match-target-settings", old_match);
        res
    })?;
    let (raw, level) = filters;
    let (bands, total) = to_bands(&raw)?;
    if bands.is_empty() {
        return Err("REW found nothing to correct in that range (no filters).".into());
    }
    // compare against REW's target level when we have it
    let mut c = curve.clone();
    if let Some(l) = level {
        c.reference_db = l as f32;
        e.rew.set_curve(c.clone());
    }
    let new_eq = fill_bands(&bands);
    let mut snapped = s.clone();
    snapped.outputs[out].peq = new_eq.clone();
    snapped.normalize();
    let summary = summarize(&c, lo, hi, Some(&snapped.outputs[out].peq));
    let snap = if opt.apply { Some(apply_bands(e, out, new_eq, "REW auto-EQ")?) } else { None };
    Ok(json!({"measurement": {"title": title, "uuid": uuid}, "output": out + 1, "range_hz": [lo, hi], "target_level_db": level,
        "filters": snapped.outputs[out].peq.iter().take(bands.len()).map(|b| json!({"type": KINDS[b.kind.min(2) as usize], "freq_hz": (b.freq_hz as f64 * 10.0).round() / 10.0, "gain_db": (b.gain_db as f64 * 10.0).round() / 10.0, "q": (b.q as f64 * 100.0).round() / 100.0})).collect::<Vec<_>>(),
        "filters_rew_made": total, "applied": opt.apply, "snapshot_before": snap, "summary": summary}))
}

/// Take the filters REW has for a measurement (e.g. set by hand in REW's EQ window) into an output.
pub fn apply_filters(e: &Engine, out: usize, id: Option<&str>) -> Result<Value, String> {
    let r = Rew::of(e);
    let (uuid, title) = r.resolve(id)?;
    let (bands, total) = to_bands(&r.get(&format!("/measurements/{uuid}/filters"))?)?;
    if bands.is_empty() {
        return Err(format!("REW has no active peak or shelf filters on '{title}'"));
    }
    let snap = apply_bands(e, out, fill_bands(&bands), "REW filters")?;
    Ok(json!({"measurement": {"title": title, "uuid": uuid}, "output": out + 1, "filters_used": bands.len(), "filters_in_rew": total,
        "note": if total > BANDS { format!("REW had {total} filters; the {BANDS} strongest were used") } else { String::new() }, "snapshot_before": snap}))
}

// ---------------------------------------------------------------- views for the windows

pub fn state_json(e: &Engine) -> Value {
    json!({"address": e.rew.addr(), "job": e.rew.job(), "curves_rev": e.rew.curves_rev()})
}

/// The kept curves (one per output), relative to their reference level, with the EQ and level
/// the output had while measured, so a window can draw "predicted with the current EQ" live.
pub fn curves_json(e: &Engine) -> Value {
    let v: Vec<Value> = (0..OUTPUTS)
        .map(|o| match e.rew.curve(o) {
            None => Value::Null,
            Some(c) => json!({"out": o, "title": c.title, "uuid": c.uuid, "reference_db": c.reference_db,
                "freqs": c.freqs.iter().map(|f| (f * 10.0).round() / 10.0).collect::<Vec<_>>(),
                "db": c.relative().iter().map(|d| (d * 100.0).round() / 100.0).collect::<Vec<_>>(),
                "eq_then": c.eq_then, "gain_then": c.gain_then}),
        })
        .collect();
    json!({"curves_rev": e.rew.curves_rev(), "curves": v})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_be_floats() {
        // 1.0 and -2.5 as big-endian f32: 3F800000 C0200000
        assert_eq!(b64_floats("P4AAAMAgAAA="), vec![1.0, -2.5]);
    }

    #[test]
    fn chunked() {
        assert_eq!(dechunk(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), b"Wikipedia");
    }

    #[test]
    fn filters_to_bands() {
        let f = json!([{"index":1,"type":"PK","enabled":true,"frequency":60.0,"gaindB":-6.1,"q":2.86},
                       {"index":2,"type":"None","enabled":true,"frequency":100.0,"gaindB":0.0,"q":1.0},
                       {"index":3,"type":"PK","enabled":true,"frequency":180.0,"gaindB":3.1,"q":2.24}]);
        let (b, n) = to_bands(&f).unwrap();
        assert_eq!(n, 2);
        assert_eq!((b[0].freq_hz, b[1].gain_db), (60.0, 3.1));
    }
}
