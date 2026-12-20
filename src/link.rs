//! Device link: transports (USB HID, serial, TCP, built-in demo unit) and a worker thread that
//! keeps one packet in flight, coalesces queued changes, retries on timeout and reconnects.

use crate::model::{self, DspState, PRESETS};
use crate::protocol::{self as p, cmd, Frame, Parser};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum LinkConfig {
    /// USB HID (the normal way)
    Usb,
    Serial { port: String },
    Tcp { addr: String },
    /// built-in simulated unit, for trying things without hardware
    Demo,
    /// do not connect (offline editing)
    Off,
}

impl LinkConfig {
    pub fn parse(s: &str) -> LinkConfig {
        let s = s.trim();
        if let Some(port) = s.strip_prefix("serial:") {
            LinkConfig::Serial { port: port.into() }
        } else if let Some(addr) = s.strip_prefix("tcp:") {
            LinkConfig::Tcp { addr: addr.into() }
        } else {
            match s {
                "demo" => LinkConfig::Demo,
                "off" | "none" => LinkConfig::Off,
                _ => LinkConfig::Usb,
            }
        }
    }
    pub fn label(&self) -> String {
        match self {
            LinkConfig::Usb => "USB".into(),
            LinkConfig::Serial { port } => format!("Serial {port}"),
            LinkConfig::Tcp { addr } => format!("Network {addr}"),
            LinkConfig::Demo => "Demo unit".into(),
            LinkConfig::Off => "Offline".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    Offline,
    Searching,
    Syncing,
    Online,
}

#[derive(Clone, Debug, Serialize)]
pub struct LinkStatus {
    pub state: LinkState,
    pub transport: String,
    pub device_id: u8,
    pub detail: String,
    pub queued: usize,
    pub sent: u64,
    pub retries: u64,
    pub timeouts: u64,
    pub bad_checksums: u64,
    pub reconnects: u64,
    pub last_reply_ms_ago: Option<u64>,
    /// meter requests that got no answer in time (never break the link)
    pub meter_misses: u64,
    pub meter_interval_ms: u64,
    /// GET_STATUS answer (0x1e on the Mini)
    pub model_code: Option<u8>,
    /// GET_VERSION answer, e.g. "4x4MINI V010"
    pub version: String,
    /// GET_CONFIG byte 5: a password lock is set and the unit was not unlocked yet
    pub locked: bool,
}

pub enum LinkEvent {
    Online(#[allow(dead_code)] String),
    Offline(String),
    /// a read of the unit finished. `preset_names` only after a full read; `used` is the preset
    /// table (index 0..29); `current` is the active preset as an index 0..29 (None = none).
    Synced { program: Vec<u8>, preset_names: Option<Vec<String>>, used: Option<Vec<bool>>, current: Option<Option<u8>> },
    /// a queued change was confirmed by the unit (true) or failed after retries (false)
    Delivered(bool),
    Log(String),
}

/// Latest meter reading: In A–D then Out 1–4 on the original's meter scale (dB), and the
/// output limiter-active bits (bit k = Out k+1).
#[derive(Clone, Debug, Serialize)]
pub struct Levels {
    pub db: [f32; 8],
    pub limit: u8,
    /// increases with every reading (lets front ends tell fresh from stale)
    pub seq: u64,
    #[serde(skip)]
    pub at: Option<Instant>,
    /// true when the readings come from the built-in demo unit
    pub simulated: bool,
    /// the last 0x40 reply's data bytes, as hex (for checking the decoding against the wire)
    pub raw: String,
}

impl Default for Levels {
    fn default() -> Self {
        Self { db: [p::METER_FLOOR_DB; 8], limit: 0, seq: 0, at: None, simulated: false, raw: String::new() }
    }
}

impl Levels {
    /// Fresh enough to show (a reading in the last second).
    pub fn live(&self) -> bool {
        self.at.is_some_and(|t| t.elapsed() < Duration::from_millis(1000))
    }
}

/// How often the meters are asked for. The original asks every 300 ms (TTimer
/// tmInLevelDet); we ask more often for smoother meters but back off if the unit is slow.
pub const METER_INTERVAL: Duration = Duration::from_millis(100);
pub const METER_INTERVAL_SLOW: Duration = Duration::from_millis(300);
const METER_TIMEOUT: Duration = Duration::from_millis(150);

struct Job {
    frame: Frame,
    expect: Vec<u8>,
    timeout: Duration,
    retries: u32,
    /// read the unit again instead of sending `frame` (Some(true) = full read with names)
    reread: Option<bool>,
    /// hand the reply back to a waiting caller
    reply: Option<std::sync::mpsc::Sender<Result<Frame, String>>>,
}

impl Job {
    fn set(frame: Frame, expect: Vec<u8>, timeout: Duration, retries: u32) -> Job {
        Job { frame, expect, timeout, retries, reread: None, reply: None }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    None,
    Resync,
    Reconnect,
}

struct Inner {
    queue: VecDeque<Job>,
    config: LinkConfig,
    device_id: u8,
    status: LinkStatus,
    control: Control,
    last_reply: Option<Instant>,
    /// password that unlocked the unit in this session (sent again after a reconnect)
    password: Option<String>,
    /// a re-read of an already connected unit is running (commands keep queueing meanwhile)
    rereading: bool,
}

impl Inner {
    /// Commands may be queued: connected, or connected and being read again.
    fn accepts(&self) -> bool {
        self.status.state == LinkState::Online || (self.status.state == LinkState::Syncing && self.rereading)
    }
}

pub struct Link {
    inner: Mutex<Inner>,
    cv: Condvar,
    /// kept apart from `inner` so 30 fps meter reads never wait on the command queue
    levels: Mutex<Levels>,
    meters_on: std::sync::atomic::AtomicBool,
}

pub const SET_TIMEOUT: Duration = Duration::from_millis(400);
pub const SET_RETRIES: u32 = 3;

impl Link {
    pub fn start(config: LinkConfig, device_id: u8, events: Sender<LinkEvent>) -> Arc<Link> {
        let link = Arc::new(Link {
            inner: Mutex::new(Inner {
                queue: VecDeque::new(),
                config: config.clone(),
                device_id,
                status: LinkStatus {
                    state: LinkState::Offline,
                    transport: config.label(),
                    device_id,
                    detail: String::new(),
                    queued: 0,
                    sent: 0,
                    retries: 0,
                    timeouts: 0,
                    bad_checksums: 0,
                    reconnects: 0,
                    last_reply_ms_ago: None,
                    meter_misses: 0,
                    meter_interval_ms: METER_INTERVAL.as_millis() as u64,
                    model_code: None,
                    version: String::new(),
                    locked: false,
                },
                control: Control::None,
                last_reply: None,
                password: None,
                rereading: false,
            }),
            cv: Condvar::new(),
            levels: Mutex::new(Levels::default()),
            meters_on: std::sync::atomic::AtomicBool::new(true),
        });
        let l2 = link.clone();
        std::thread::Builder::new().name("dsp-link".into()).spawn(move || Worker::new(l2, events).run()).ok();
        link
    }

    pub fn status(&self) -> LinkStatus {
        let g = self.inner.lock().unwrap();
        let mut s = g.status.clone();
        s.queued = g.queue.len();
        s.last_reply_ms_ago = g.last_reply.map(|t| t.elapsed().as_millis() as u64);
        s
    }

    pub fn device_id(&self) -> u8 {
        self.inner.lock().unwrap().device_id
    }

    pub fn is_online(&self) -> bool {
        self.inner.lock().unwrap().accepts()
    }

    /// Queue a set command. A queued command for the same target is replaced (coalescing),
    /// so fast slider moves never build a backlog.
    pub fn send(&self, frame: Frame) {
        let mut g = self.inner.lock().unwrap();
        if !g.accepts() {
            return;
        }
        if let Some(key) = frame.coalesce_key() {
            if let Some(j) = g.queue.iter_mut().find(|j| j.frame.coalesce_key() == Some(key)) {
                j.frame = frame;
                return;
            }
        }
        g.queue.push_back(Job::set(frame, vec![], SET_TIMEOUT, SET_RETRIES));
        self.cv.notify_all();
    }

    /// Queue a read of the unit after everything already queued (full = also the preset names
    /// and device information, as when connecting).
    pub fn reread(&self, full: bool) {
        let mut g = self.inner.lock().unwrap();
        if !g.accepts() {
            return;
        }
        let mut j = Job::set(Frame::new(g.device_id, cmd::END_SYNC, vec![]), vec![], SET_TIMEOUT, 0);
        j.reread = Some(full);
        g.queue.push_back(j);
        self.cv.notify_all();
    }

    /// Send a request after everything already queued and wait for its reply.
    pub fn request(&self, frame: Frame, expect: Vec<u8>, timeout_ms: u64) -> Result<Frame, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let mut g = self.inner.lock().unwrap();
            if !g.accepts() {
                return Err("the unit is not connected".into());
            }
            let mut j = Job::set(frame, expect, Duration::from_millis(timeout_ms), 1);
            j.reply = Some(tx);
            g.queue.push_back(j);
            self.cv.notify_all();
        }
        rx.recv_timeout(Duration::from_millis(timeout_ms * 3 + 10_000)).map_err(|_| "no answer from the unit".to_string())?
    }

    /// Remember the password that unlocked the unit (used again after a reconnect).
    pub fn set_password(&self, pw: Option<String>, unlocked: bool) {
        let mut g = self.inner.lock().unwrap();
        g.password = pw;
        if unlocked {
            g.status.locked = false;
        }
    }

    /// Queue a request that needs a specific reply (store/recall steps).
    pub fn send_expect(&self, frame: Frame, expect: Vec<u8>, timeout_ms: u64) {
        let mut g = self.inner.lock().unwrap();
        if !g.accepts() {
            return;
        }
        g.queue.push_back(Job::set(frame, expect, Duration::from_millis(timeout_ms), 2));
        self.cv.notify_all();
    }

    pub fn resync(&self) {
        self.inner.lock().unwrap().control = Control::Resync;
        self.cv.notify_all();
    }

    pub fn reconfigure(&self, config: LinkConfig, device_id: u8) {
        let mut g = self.inner.lock().unwrap();
        g.config = config.clone();
        g.device_id = device_id.clamp(1, 250);
        g.status.transport = config.label();
        g.status.device_id = g.device_id;
        g.control = Control::Reconnect;
        g.queue.clear();
        self.cv.notify_all();
    }

    pub fn config(&self) -> LinkConfig {
        self.inner.lock().unwrap().config.clone()
    }

    /// Latest meter reading (cheap; safe to call every frame).
    pub fn levels(&self) -> Levels {
        self.levels.lock().unwrap().clone()
    }

    /// Turn meter polling on or off (on by default).
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub fn set_meters(&self, on: bool) {
        self.meters_on.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn meters_on(&self) -> bool {
        self.meters_on.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn store_levels(&self, payload: &[u8], simulated: bool) {
        let Some((db, limit)) = p::meter_levels(payload) else { return };
        let mut l = self.levels.lock().unwrap();
        l.db = db;
        l.limit = limit;
        l.seq += 1;
        l.at = Some(Instant::now());
        l.simulated = simulated;
        l.raw = payload.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
    }
}

// ------------------------------------------------------------------ transports

trait Transport: Send {
    fn send(&mut self, frame: &[u8]) -> io::Result<()>;
    /// Bytes received within `timeout` (empty on timeout).
    fn recv(&mut self, timeout: Duration) -> io::Result<Vec<u8>>;
}

struct HidTransport {
    dev: hidapi::HidDevice,
}

impl Transport for HidTransport {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        // report id 0, then the frame, zero-padded to the 64-byte output report
        for chunk in frame.chunks(p::HID_REPORT) {
            let mut buf = vec![0u8; p::HID_REPORT + 1];
            buf[1..1 + chunk.len()].copy_from_slice(chunk);
            self.dev.write(&buf).map_err(|e| io::Error::other(e.to_string()))?;
        }
        Ok(())
    }
    fn recv(&mut self, timeout: Duration) -> io::Result<Vec<u8>> {
        let mut buf = [0u8; 256];
        let n = self
            .dev
            .read_timeout(&mut buf, timeout.as_millis().max(1) as i32)
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(hid_frame(&buf[..n]).to_vec())
    }
}

/// One HID report carries one frame; the bytes after its checksum are left over from an
/// earlier report and must not reach the parser (a stale `10 02` there would make it wait
/// for bytes that never come).
fn hid_frame(r: &[u8]) -> &[u8] {
    let Some(start) = r.windows(2).take(4).position(|w| w == [0x10, 0x02]) else { return r };
    let Some(&n) = r.get(start + 4) else { return &r[start..] };
    let end = (start + n as usize + 8).min(r.len());
    &r[start..end]
}

struct SerialTransport {
    port: Box<dyn serialport::SerialPort>,
}

impl Transport for SerialTransport {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        self.port.write_all(frame)?;
        self.port.flush()
    }
    fn recv(&mut self, timeout: Duration) -> io::Result<Vec<u8>> {
        self.port.set_timeout(timeout.max(Duration::from_millis(1)))?;
        let mut buf = [0u8; 256];
        match self.port.read(&mut buf) {
            Ok(n) => Ok(buf[..n].to_vec()),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(vec![]),
            Err(e) => Err(e),
        }
    }
}

struct TcpTransport {
    s: std::net::TcpStream,
}

impl Transport for TcpTransport {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        self.s.write_all(frame)
    }
    fn recv(&mut self, timeout: Duration) -> io::Result<Vec<u8>> {
        self.s.set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        let mut buf = [0u8; 512];
        match self.s.read(&mut buf) {
            Ok(0) => Err(io::Error::new(io::ErrorKind::ConnectionAborted, "closed by unit")),
            Ok(n) => Ok(buf[..n].to_vec()),
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }
}

/// A simulated unit that answers like the real Mini (status, version, preset table, ACKs,
/// preset names, image pages, meters, link/copy/lock/reset).
pub struct DemoUnit {
    state: DspState,
    bank: Vec<Option<DspState>>,
    /// active preset, 1..30 (0 = none)
    current: u8,
    password: Option<String>,
    unlocked: bool,
    parser: Parser,
    out: VecDeque<u8>,
    t0: Instant,
    rng: u64,
    env: [f32; 2],
}

impl DemoUnit {
    /// Simulated meter reply: music-like signal on In A/B, silence on C/D, outputs follow
    /// routing, gains, mutes and (roughly) the crossover.
    fn levels_payload(&mut self) -> Vec<u8> {
        let t = self.t0.elapsed().as_secs_f32();
        let mut rnd = || {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 7;
            self.rng ^= self.rng << 17;
            (self.rng >> 40) as f32 / (1u64 << 24) as f32
        };
        // a beat every 0.5 s with a decaying envelope, plus phrase-length swells
        let beat = (t * 2.0).fract();
        let kick = (-beat * 7.0).exp();
        let swell = 0.5 + 0.5 * (t * 0.31).sin();
        let mut src = [p::METER_FLOOR_DB; 4];
        for (k, s) in src.iter_mut().take(2).enumerate() {
            let target = -24.0 + 14.0 * kick + 8.0 * swell + 3.0 * rnd() + if k == 1 { 1.5 * (t * 1.7).sin() } else { 0.0 };
            // simple attack/release so values move like a real detector
            let e = &mut self.env[k];
            *e = if target > *e { target } else { *e - (*e - target) * 0.35 };
            *s = *e;
        }
        if (t % 23.0) > 21.8 {
            // an occasional hot passage so peak hold and the clip light can be seen
            src[0] += 16.0;
        }
        let mut db = [p::METER_FLOOR_DB; 8];
        let mut lin_in = [0f32; 4];
        for i in 0..4 {
            let inp = &self.state.inputs[i];
            if !inp.mute && src[i] > p::METER_FLOOR_DB {
                db[i] = src[i] + inp.gain_db;
                lin_in[i] = 10f32.powf(db[i] / 10.0);
            }
        }
        let mut limit = 0u8;
        for (o, out) in self.state.outputs.iter().enumerate() {
            let pw: f32 = (0..4).filter(|i| out.matrix & (1 << i) != 0).map(|i| lin_in[i]).sum();
            if out.mute || pw <= 0.0 {
                continue;
            }
            let band_loss = if out.lowcut.slope > 0 && out.lowcut.freq_hz > 500.0 { 6.0 } else { 0.0 }
                + if out.highcut.slope > 0 && out.highcut.freq_hz < 500.0 { 3.0 } else { 0.0 };
            let mut v = 10.0 * pw.log10() + out.gain_db - band_loss;
            if out.comp.ratio > 0 && v > out.comp.threshold_db {
                let r = p::RATIOS[out.comp.ratio as usize].min(40.0);
                v = out.comp.threshold_db + (v - out.comp.threshold_db) / r;
                limit |= 1 << o;
            }
            db[4 + o] = v;
        }
        p::meter_reply(&db, limit)
    }

    pub fn new() -> Self {
        let mut state = crate::engine::demo_state();
        state.normalize();
        let mut bank = vec![None; PRESETS];
        bank[0] = Some(state.clone());
        let mut flat = DspState::default();
        flat.preset_name = "Flat".into();
        bank[1] = Some(flat);
        Self {
            state,
            bank,
            current: 1,
            password: None,
            unlocked: false,
            parser: Parser::default(),
            out: VecDeque::new(),
            t0: Instant::now(),
            rng: 0x9e37_79b9_7f4a_7c15,
            env: [-60.0; 2],
        }
    }

    fn reply(&mut self, c: u8, payload: Vec<u8>) {
        // replies carry address bytes 01 00
        let mut v = Frame::new(0, c, payload).encode();
        v[2] = 0x01;
        v[3] = 0x00;
        let n = v.len();
        v[n - 1] = v[..n - 1].iter().fold(0u8, |a, b| a ^ b);
        self.out.extend(v);
    }

    fn handle(&mut self, f: Frame) {
        let arg = f.payload.first().copied().unwrap_or(0);
        match f.cmd {
            cmd::HELLO => self.reply(cmd::HELLO, vec![0x1e]),
            cmd::INFO => self.reply(cmd::INFO, b"4x4MINI V010".to_vec()),
            cmd::INFO2 => {
                let locked = self.password.is_some() && !self.unlocked;
                self.reply(cmd::INFO2, vec![0x00, 0x27, 0x0f, 0x00, 0x00, locked as u8, 0x00])
            }
            cmd::STATUS => {
                let t = self.bank.iter().map(|b| if b.is_some() { 0xff } else { 0x00 }).collect();
                self.reply(cmd::STATUS, t)
            }
            cmd::CUR_PRESET => self.reply(cmd::CUR_PRESET, vec![self.current]),
            cmd::LEVELS => {
                let pl = self.levels_payload();
                self.reply(cmd::LEVELS, pl);
            }
            cmd::PRESET_NAME => {
                let n = arg as usize;
                let mut v = vec![arg];
                match self.bank.get(n).and_then(|b| b.as_ref()) {
                    Some(s) => v.extend(p::name_bytes(&s.preset_name, 14)),
                    None => v.extend(p::name_bytes("Default Preset", 14)),
                }
                self.reply(cmd::PRESET_NAME, v);
            }
            cmd::READ_PROGRAM => {
                let n = arg as usize;
                let prog = self.state.to_program();
                let start = (n * 50).min(prog.len());
                let end = (start + 50).min(prog.len());
                let mut v = vec![arg];
                v.extend_from_slice(&prog[start..end]);
                self.reply(cmd::PROGRAM_CHUNK, v);
            }
            cmd::RECALL => {
                if let Some(Some(s)) = arg.checked_sub(1).and_then(|i| self.bank.get(i as usize)) {
                    self.state = s.clone();
                    self.current = arg;
                }
                self.reply(cmd::ACK, vec![]);
            }
            cmd::STORE_NAME => {
                self.state.preset_name = p::name_from_bytes(&f.payload);
                // the ACK echoes the name
                self.reply(cmd::ACK, p::name_bytes(&self.state.preset_name, 14));
            }
            cmd::STORE_SLOT => {
                if let Some(i) = arg.checked_sub(1).filter(|&i| (i as usize) < PRESETS) {
                    self.bank[i as usize] = Some(self.state.clone());
                    self.current = arg;
                }
                self.reply(cmd::ACK, vec![]);
            }
            cmd::FACTORY_RESET => {
                self.bank = vec![None; PRESETS];
                self.state = DspState::default();
                self.state.preset_name = "Default Preset".into();
                self.current = 0;
                self.reply(cmd::ACK, vec![]);
            }
            cmd::SET_PASSWORD => {
                self.password = Some(p::name_from_bytes(&f.payload));
                self.reply(cmd::ACK, vec![]);
            }
            cmd::UNLOCK => {
                let pw = p::name_from_bytes(f.payload.get(1..).unwrap_or(&[]));
                let ok = self.password.as_deref().is_none_or(|x| x == pw);
                self.unlocked |= ok;
                self.reply(cmd::UNLOCK, vec![0x00, ok as u8]);
            }
            cmd::CHANNEL_COPY if f.payload.len() >= 2 => {
                copy_channel(&mut self.state, f.payload[0] as usize, f.payload[1] as usize);
                self.reply(cmd::ACK, vec![]);
            }
            _ => {
                apply_set(&mut self.state, &f);
                self.reply(cmd::ACK, vec![]);
            }
        }
    }
}

impl Default for DemoUnit {
    fn default() -> Self {
        Self::new()
    }
}

/// What CHANNEL_COPY does (as seen on the hardware: the copied values show up in the
/// destination). Name and link mask stay with the destination.
pub fn copy_channel(s: &mut DspState, src: usize, dst: usize) {
    if src == dst || (src < 4) != (dst < 4) || src >= 8 || dst >= 8 {
        return;
    }
    if src < 4 {
        let (name, mask) = (s.inputs[dst].name.clone(), s.inputs[dst].link_mask);
        s.inputs[dst] = s.inputs[src].clone();
        s.inputs[dst].name = name;
        s.inputs[dst].link_mask = mask;
    } else {
        let (a, b) = (src - 4, dst - 4);
        let (name, mask) = (s.outputs[b].name.clone(), s.outputs[b].link_mask);
        s.outputs[b] = s.outputs[a].clone();
        s.outputs[b].name = name;
        s.outputs[b].link_mask = mask;
    }
}

/// Apply a set frame to a state (used by the demo unit).
fn apply_set(s: &mut DspState, f: &Frame) {
    let pl = &f.payload;
    let ch = match pl.first() {
        Some(&c) => c as usize,
        None => return,
    };
    let u = |i: usize| pl.get(i).copied().unwrap_or(0) as u16 | (pl.get(i + 1).copied().unwrap_or(0) as u16) << 8;
    let out = ch.checked_sub(4).filter(|&o| o < 4);
    match (f.cmd, out) {
        (cmd::GAIN, None) if ch < 4 => s.inputs[ch].gain_db = p::gain_from_raw(u(1)),
        (cmd::GAIN, Some(o)) => s.outputs[o].gain_db = p::gain_from_raw(u(1)),
        (cmd::MUTE, None) if ch < 4 => s.inputs[ch].mute = pl.get(1) == Some(&1),
        (cmd::MUTE, Some(o)) => s.outputs[o].mute = pl.get(1) == Some(&1),
        (cmd::PHASE, None) if ch < 4 => s.inputs[ch].phase_invert = pl.get(1) == Some(&1),
        (cmd::PHASE, Some(o)) => s.outputs[o].phase_invert = pl.get(1) == Some(&1),
        (cmd::CH_NAME, None) if ch < 4 => s.inputs[ch].name = p::name_from_bytes(&pl[1..]),
        (cmd::CH_NAME, Some(o)) => s.outputs[o].name = p::name_from_bytes(&pl[1..]),
        (cmd::DELAY, Some(o)) => s.outputs[o].delay_ms = p::delay_ms_from_raw(u(1)),
        (cmd::MATRIX, Some(o)) => s.outputs[o].matrix = pl.get(1).copied().unwrap_or(0) & 15,
        (cmd::EQ_BYPASS, Some(o)) => s.outputs[o].eq_bypass = pl.get(1) == Some(&1),
        (cmd::LINK, None) if ch < 4 => s.inputs[ch].link_mask = pl.get(1).copied().unwrap_or(0) & 15,
        (cmd::LINK, Some(o)) => s.outputs[o].link_mask = pl.get(1).copied().unwrap_or(0) & 15,
        (cmd::LOWCUT, Some(o)) => {
            s.outputs[o].lowcut = model::XFilter { freq_hz: p::freq_from_idx(u(1)), slope: pl.get(3).copied().unwrap_or(0) }
        }
        (cmd::HIGHCUT, Some(o)) => {
            s.outputs[o].highcut = model::XFilter { freq_hz: p::freq_from_idx(u(1)), slope: pl.get(3).copied().unwrap_or(0) }
        }
        (cmd::PEQ, Some(o)) if pl.len() >= 9 => {
            if let Some(b) = s.outputs[o].peq.get_mut(pl[1] as usize) {
                *b = model::PeqBand {
                    gain_db: p::eq_gain_from_idx(u(2)),
                    freq_hz: p::freq_from_idx(u(4)),
                    q: p::q_from_idx(pl[6]),
                    kind: pl[7].min(6),
                    bypass: pl[8] != 0,
                };
            }
        }
        (cmd::COMP, Some(o)) if pl.len() >= 9 => {
            s.outputs[o].comp = model::Compressor {
                ratio: pl[1],
                knee_db: pl[2],
                attack_ms: u(3) as f32 + 1.0,
                release_ms: u(5) as f32 + 1.0,
                threshold_db: p::thr_from_raw(u(7)),
            }
        }
        (cmd::GATE, None) if ch < 4 && pl.len() >= 9 => {
            s.inputs[ch].gate = model::Gate {
                attack_ms: u(1) as f32 + 1.0,
                release_ms: u(3) as f32 + 1.0,
                hold_ms: u(5) as f32 + 1.0,
                threshold_db: p::thr_from_raw(u(7)),
            }
        }
        _ => {}
    }
}

struct DemoTransport(DemoUnit);

impl Transport for DemoTransport {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        self.0.parser.push(frame);
        while let Some(f) = self.0.parser.next_frame() {
            self.0.handle(f);
        }
        Ok(())
    }
    fn recv(&mut self, timeout: Duration) -> io::Result<Vec<u8>> {
        if self.0.out.is_empty() {
            std::thread::sleep(timeout.min(Duration::from_millis(20)));
            return Ok(vec![]);
        }
        std::thread::sleep(Duration::from_millis(2));
        Ok(self.0.out.drain(..).collect())
    }
}

// ------------------------------------------------------------------ worker

struct Worker {
    link: Arc<Link>,
    events: Sender<LinkEvent>,
    hid: Option<hidapi::HidApi>,
    t: Option<Box<dyn Transport>>,
    parser: Parser,
    demo: Option<DemoUnit>,
    ever_online: bool,
    simulated: bool,
    last_meter: Instant,
    meter_interval: Duration,
    meter_miss_run: u32,
}

impl Worker {
    fn new(link: Arc<Link>, events: Sender<LinkEvent>) -> Self {
        Self {
            link,
            events,
            hid: None,
            t: None,
            parser: Parser::default(),
            demo: None,
            ever_online: false,
            simulated: false,
            last_meter: Instant::now(),
            meter_interval: METER_INTERVAL,
            meter_miss_run: 0,
        }
    }

    fn log(&self, s: impl Into<String>) {
        let _ = self.events.send(LinkEvent::Log(s.into()));
    }

    fn set_state(&self, st: LinkState, detail: &str) {
        let mut g = self.link.inner.lock().unwrap();
        g.status.state = st;
        g.status.detail = detail.into();
    }

    fn open(&mut self, cfg: &LinkConfig) -> io::Result<Box<dyn Transport>> {
        self.simulated = *cfg == LinkConfig::Demo;
        match cfg {
            LinkConfig::Usb => {
                if self.hid.is_none() {
                    self.hid = Some(hidapi::HidApi::new().map_err(|e| io::Error::other(e.to_string()))?);
                }
                let api = self.hid.as_mut().unwrap();
                let _ = api.refresh_devices();
                let dev = api.open(p::VID, p::PID).map_err(|_| io::Error::new(io::ErrorKind::NotFound, "no unit on USB"))?;
                Ok(Box::new(HidTransport { dev }))
            }
            LinkConfig::Serial { port } => {
                let port = serialport::new(port, 115_200).timeout(Duration::from_millis(50)).open()?;
                Ok(Box::new(SerialTransport { port }))
            }
            LinkConfig::Tcp { addr } => {
                use std::net::ToSocketAddrs;
                let sa = addr
                    .to_socket_addrs()?
                    .next()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "bad address"))?;
                let s = std::net::TcpStream::connect_timeout(&sa, Duration::from_secs(3))?;
                s.set_nodelay(true).ok();
                Ok(Box::new(TcpTransport { s }))
            }
            LinkConfig::Demo => Ok(Box::new(DemoTransport(self.demo.take().unwrap_or_default()))),
            LinkConfig::Off => Err(io::Error::new(io::ErrorKind::NotConnected, "offline")),
        }
    }

    /// Send `f` and wait for a reply whose command is in `expect` (any reply if empty).
    fn transact(&mut self, f: &Frame, expect: &[u8], timeout: Duration, retries: u32) -> io::Result<Frame> {
        let bytes = f.encode();
        for attempt in 0..=retries {
            if attempt > 0 {
                self.link.inner.lock().unwrap().status.retries += 1;
            }
            let t = self.t.as_mut().ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "closed"))?;
            t.send(&bytes)?;
            self.link.inner.lock().unwrap().status.sent += 1;
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                let left = deadline.saturating_duration_since(Instant::now());
                let data = self.t.as_mut().unwrap().recv(left.min(Duration::from_millis(50)))?;
                if data.is_empty() {
                    continue;
                }
                self.parser.push(&data);
                while let Some(r) = self.parser.next_frame() {
                    {
                        let mut g = self.link.inner.lock().unwrap();
                        g.last_reply = Some(Instant::now());
                        g.status.bad_checksums = self.parser.bad_checksums;
                    }
                    if r.cmd == cmd::LEVELS {
                        self.link.store_levels(&r.payload, self.simulated);
                        if f.cmd != cmd::LEVELS {
                            // a late meter reply is never taken as the answer to a set command
                            continue;
                        }
                    }
                    if expect.is_empty() || expect.contains(&r.cmd) {
                        return Ok(r);
                    }
                }
            }
            self.link.inner.lock().unwrap().status.timeouts += 1;
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, format!("no reply to command 0x{:02x}", f.cmd)))
    }

    /// Read the unit. Full (when connecting): 0x10 status, 0x13 version, 0x2c config (lock),
    /// 0x22 preset table, 0x14 active preset, 30× 0x29 names, 9× 0x27 image pages, 0x12.
    /// Partial (after a recall, link, copy): 0x22, 0x14, 9× 0x27, 0x12.
    fn sync(&mut self, id: u8, full: bool) -> io::Result<()> {
        self.set_state(LinkState::Syncing, "reading the unit");
        if full {
            let r = self.transact(&Frame::new(id, cmd::HELLO, vec![]), &[cmd::HELLO], Duration::from_millis(300), 3)?;
            let model = r.payload.first().copied();
            // informational steps: tolerated if the unit doesn't answer
            let version = self
                .transact(&Frame::new(id, cmd::INFO, vec![]), &[cmd::INFO], Duration::from_millis(500), 1)
                .map(|r| p::name_from_bytes(&r.payload))
                .unwrap_or_default();
            let locked = self
                .transact(&Frame::new(id, cmd::INFO2, vec![]), &[cmd::INFO2], Duration::from_millis(500), 1)
                .ok()
                .and_then(|r| r.payload.get(5).copied())
                .is_some_and(|b| b != 0);
            let pw = {
                let mut g = self.link.inner.lock().unwrap();
                g.status.model_code = model;
                g.status.version = version;
                g.status.locked = locked;
                g.password.clone()
            };
            if locked {
                match pw {
                    Some(pw) => {
                        // as the editor does: INIT_DONE twice, then UNLOCK [00, password]
                        for _ in 0..2 {
                            let _ = self.transact(&Frame::new(id, cmd::END_SYNC, vec![]), &[], Duration::from_millis(500), 1);
                        }
                        let mut v = vec![0u8];
                        v.extend(p::name_bytes(&pw, 4));
                        let ok = self
                            .transact(&Frame::new(id, cmd::UNLOCK, v), &[cmd::UNLOCK], Duration::from_millis(1000), 1)
                            .ok()
                            .is_some_and(|r| r.payload.get(1) == Some(&1));
                        self.link.inner.lock().unwrap().status.locked = !ok;
                        self.log(if ok { "unit unlocked with the saved password" } else { "the saved password was refused" });
                    }
                    None => self.log("the unit is locked with a password: enter it to unlock"),
                }
            }
        }
        let used: Option<Vec<bool>> = self
            .transact(&Frame::new(id, cmd::STATUS, vec![]), &[cmd::STATUS], Duration::from_millis(800), 2)
            .ok()
            .filter(|r| r.payload.len() >= PRESETS)
            .map(|r| r.payload[..PRESETS].iter().map(|&b| b != 0).collect());
        // active preset: 1..30, 0 = none
        let current = self
            .transact(&Frame::new(id, cmd::CUR_PRESET, vec![]), &[cmd::CUR_PRESET], Duration::from_millis(800), 2)
            .ok()
            .and_then(|r| r.payload.first().copied())
            .map(|v| v.checked_sub(1).filter(|&i| (i as usize) < PRESETS));
        let mut names = None;
        if full {
            let mut v = Vec::with_capacity(PRESETS);
            for n in 0..PRESETS as u8 {
                self.set_state(LinkState::Syncing, &format!("reading preset names {}/{}", n + 1, PRESETS));
                let r = self.transact(&Frame::new(id, cmd::PRESET_NAME, vec![n]), &[cmd::PRESET_NAME], Duration::from_millis(800), 2)?;
                let raw = r.payload.get(1..).unwrap_or(&[]);
                v.push(if raw.first() == Some(&0xff) || raw.is_empty() { String::new() } else { p::name_from_bytes(raw) });
            }
            names = Some(v);
        }
        let mut program = vec![0u8; model::PROGRAM_LEN];
        for n in 0..9u8 {
            self.set_state(LinkState::Syncing, &format!("reading settings {}/9", n + 1));
            let r = self.transact(&Frame::new(id, cmd::READ_PROGRAM, vec![n]), &[cmd::PROGRAM_CHUNK], Duration::from_millis(1000), 2)?;
            let data = r.payload.get(1..).unwrap_or(&[]);
            let start = n as usize * 50;
            for (k, b) in data.iter().take(50).enumerate() {
                if let Some(slot) = program.get_mut(start + k) {
                    *slot = *b;
                }
            }
        }
        let _ = self.transact(&Frame::new(id, cmd::END_SYNC, vec![]), &[], Duration::from_millis(500), 1);
        let _ = self.events.send(LinkEvent::Synced { program, preset_names: names, used, current });
        Ok(())
    }

    fn drop_link(&mut self, why: &str) {
        self.t = None;
        self.parser.clear();
        {
            let mut g = self.link.inner.lock().unwrap();
            g.status.state = LinkState::Searching;
            g.status.detail = why.into();
            g.queue.clear();
        }
        let _ = self.events.send(LinkEvent::Offline(why.into()));
    }

    fn run(mut self) {
        let mut last_fail = String::new();
        loop {
            let (cfg, id) = {
                let mut g = self.link.inner.lock().unwrap();
                if g.control == Control::Reconnect {
                    g.control = Control::None;
                    drop(g);
                    if self.t.is_some() {
                        self.drop_link("settings changed");
                    }
                    self.demo = None;
                    continue;
                }
                (g.config.clone(), g.device_id)
            };

            if self.t.is_none() {
                if cfg == LinkConfig::Off {
                    self.set_state(LinkState::Offline, "offline editing");
                    let g = self.link.inner.lock().unwrap();
                    let _ = self.link.cv.wait_timeout(g, Duration::from_millis(500));
                    continue;
                }
                self.set_state(LinkState::Searching, &format!("looking for the unit ({})", cfg.label()));
                match self.open(&cfg) {
                    Ok(t) => {
                        self.t = Some(t);
                        self.parser.clear();
                        match self.sync(id, true) {
                            Ok(()) => {
                                last_fail.clear();
                                if self.ever_online {
                                    self.link.inner.lock().unwrap().status.reconnects += 1;
                                }
                                self.ever_online = true;
                                self.set_state(LinkState::Online, "connected");
                                let _ = self.events.send(LinkEvent::Online(cfg.label()));
                                self.log(format!("connected via {}", cfg.label()));
                            }
                            Err(e) => {
                                let msg = format!("unit did not answer: {e}");
                                if msg != last_fail {
                                    self.log(msg.clone());
                                    last_fail = msg.clone();
                                }
                                self.drop_link(&msg);
                                self.sleep_or_control(Duration::from_millis(1500));
                            }
                        }
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if msg != last_fail {
                            self.log(format!("not connected: {msg}"));
                            last_fail = msg.clone();
                        }
                        self.set_state(LinkState::Searching, &msg);
                        self.sleep_or_control(Duration::from_millis(1500));
                    }
                }
                continue;
            }

            // online: take the next job, poll the meters when due, or idle-poll / keepalive
            let meters = self.link.meters_on();
            let job = {
                let mut g = self.link.inner.lock().unwrap();
                if g.queue.is_empty() && g.control == Control::None {
                    let wait = if meters {
                        self.meter_interval.saturating_sub(self.last_meter.elapsed()).min(Duration::from_millis(100))
                    } else {
                        Duration::from_millis(100)
                    };
                    if !wait.is_zero() {
                        g = self.link.cv.wait_timeout(g, wait).unwrap().0;
                    }
                }
                if g.control == Control::Resync {
                    g.control = Control::None;
                    g.rereading = true;
                    drop(g);
                    let r = self.sync(id, true);
                    self.link.inner.lock().unwrap().rereading = false;
                    if let Err(e) = r {
                        self.drop_link(&format!("read failed: {e}"));
                    } else {
                        self.set_state(LinkState::Online, "connected");
                    }
                    continue;
                }
                // settings go first; the meters only cut in when a long stream of changes
                // (a drag) has kept them waiting for three intervals
                let starved = meters && self.last_meter.elapsed() >= self.meter_interval * 3;
                if starved {
                    None
                } else {
                    g.queue.pop_front()
                }
            };
            match job {
                Some(j) if j.reread.is_some() => {
                    self.link.inner.lock().unwrap().rereading = true;
                    let r = self.sync(id, j.reread == Some(true));
                    self.link.inner.lock().unwrap().rereading = false;
                    if let Err(e) = r {
                        self.drop_link(&format!("read failed: {e}"));
                    } else {
                        self.set_state(LinkState::Online, "connected");
                    }
                }
                Some(j) => match self.transact(&j.frame, &j.expect, j.timeout, j.retries) {
                    Ok(r) => {
                        if let Some(tx) = j.reply {
                            let _ = tx.send(Ok(r));
                        }
                        let _ = self.events.send(LinkEvent::Delivered(true));
                    }
                    Err(e) => {
                        if let Some(tx) = j.reply {
                            let _ = tx.send(Err(e.to_string()));
                        }
                        let _ = self.events.send(LinkEvent::Delivered(false));
                        self.log(format!("link broken: {e}"));
                        self.drop_link("link broken, reconnecting");
                    }
                },
                None if meters && self.last_meter.elapsed() >= self.meter_interval => self.poll_meters(id),
                None => {
                    // keepalive every ~3 s of silence so a pulled cable is noticed quickly
                    let idle = self.link.inner.lock().unwrap().last_reply.map(|t| t.elapsed()).unwrap_or_default();
                    if idle > Duration::from_secs(3) {
                        if let Err(e) = self.transact(&Frame::new(id, cmd::CUR_PRESET, vec![]), &[], Duration::from_millis(500), 2) {
                            self.log(format!("unit stopped answering: {e}"));
                            self.drop_link("unit stopped answering, reconnecting");
                        }
                    } else if let Some(t) = self.t.as_mut() {
                        if let Ok(d) = t.recv(Duration::from_millis(1)) {
                            self.parser.push(&d);
                            while let Some(r) = self.parser.next_frame() {
                                if r.cmd == cmd::LEVELS {
                                    self.link.store_levels(&r.payload, self.simulated);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// One meter request. A missed answer is counted but never breaks the link (the
    /// keepalive does that); after three misses in a row we ask less often.
    fn poll_meters(&mut self, id: u8) {
        self.last_meter = Instant::now();
        let before = self.link.inner.lock().unwrap().status.timeouts;
        match self.transact(&Frame::new(id, cmd::LEVELS, vec![]), &[cmd::LEVELS], METER_TIMEOUT, 0) {
            Ok(_) => {
                self.meter_miss_run = 0;
                self.meter_interval = METER_INTERVAL;
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                self.meter_miss_run += 1;
                if self.meter_miss_run >= 3 {
                    self.meter_interval = METER_INTERVAL_SLOW;
                }
                let mut g = self.link.inner.lock().unwrap();
                g.status.timeouts = before;
                g.status.meter_misses += 1;
            }
            Err(e) => {
                self.log(format!("link broken: {e}"));
                self.drop_link("link broken, reconnecting");
            }
        }
        self.link.inner.lock().unwrap().status.meter_interval_ms = self.meter_interval.as_millis() as u64;
    }

    fn sleep_or_control(&self, d: Duration) {
        let g = self.link.inner.lock().unwrap();
        if g.control == Control::None {
            let _ = self.link.cv.wait_timeout(g, d);
        }
    }
}
