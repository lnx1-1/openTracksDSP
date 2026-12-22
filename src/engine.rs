//! The engine owns the desired DSP state and the link. Every front end (desktop window,
//! web interface, REST API, MCP) changes the unit only through `Engine::update`.

use crate::link::{Link, LinkConfig, LinkEvent, LinkStatus};
use crate::links::{self, Links};
use crate::model::{self, DspState, PeqBand, INPUTS, OUTPUTS, PRESETS};
use crate::protocol::{self as p, cmd, Frame};
use crate::response;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

#[derive(Clone, Serialize)]
pub struct LogLine {
    pub t: f64,
    pub text: String,
}

pub struct Shared {
    pub dsp: DspState,
    /// names of the 30 presets (empty = slot not used)
    pub preset_names: Vec<String>,
    /// preset table from the unit (0x22): slot used
    pub preset_used: Vec<bool>,
    /// active preset as an index 0..29 (the unit counts 1..30)
    pub current_preset: Option<u8>,
    /// changes the unit has not confirmed yet (re-sent after a reconnect)
    pub dirty: bool,
    pub revision: u64,
    pub log: VecDeque<LogLine>,
    pub synced_once: bool,
}

pub struct Engine {
    pub shared: Mutex<Shared>,
    pub link: Arc<Link>,
    pub data_dir: PathBuf,
    /// bridge to REW (Room EQ Wizard), see rew.rs
    pub rew: crate::rew::RewState,
    /// room calibration wizard state
    pub cal: crate::wizard::CalState,
    /// program settings (settings.json in the data folder)
    pub settings: Mutex<crate::settings::Settings>,
    started: std::time::Instant,
}

pub fn demo_state() -> DspState {
    let mut s = DspState::default();
    s.preset_name = "Demo 2-way".into();
    let names = ["Left Hi", "Right Hi", "Left Lo", "Right Lo"];
    for (k, o) in s.outputs.iter_mut().enumerate() {
        o.name = names[k].into();
        o.matrix = if k % 2 == 0 { 0b0001 } else { 0b0010 };
        if k < 2 {
            o.lowcut = model::XFilter { freq_hz: 1600.0, slope: 10 };
            o.peq[5] = PeqBand { freq_hz: 4000.0, gain_db: -2.5, q: 2.0, kind: 0, bypass: false };
            o.peq[6] = PeqBand { freq_hz: 12000.0, gain_db: 1.5, q: 0.7, kind: 2, bypass: false };
            o.gain_db = -3.0;
            o.delay_ms = 0.25;
        } else {
            o.highcut = model::XFilter { freq_hz: 1600.0, slope: 10 };
            o.lowcut = model::XFilter { freq_hz: 35.0, slope: 8 };
            o.peq[1] = PeqBand { freq_hz: 100.0, gain_db: 3.0, q: 1.2, kind: 0, bypass: false };
            o.peq[2] = PeqBand { freq_hz: 250.0, gain_db: -4.0, q: 3.0, kind: 0, bypass: false };
        }
    }
    s.inputs[0].name = "Left".into();
    s.inputs[1].name = "Right".into();
    s
}

impl Engine {
    pub fn start(config: LinkConfig, device_id: u8, data_dir: PathBuf) -> Arc<Engine> {
        let (tx, rx) = channel();
        let link = Link::start(config, device_id, tx);
        let _ = std::fs::create_dir_all(data_dir.join("snapshots"));
        let mut dsp = load_json(&data_dir.join("last_state.json")).unwrap_or_else(demo_state);
        dsp.normalize();
        // links used to be kept only in links.json; carry them over into the link masks
        let saved_links: Links = std::fs::read_to_string(data_dir.join("links.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or([0; 8]);
        if links::from_masks(&dsp) == [0; 8] && saved_links != [0; 8] {
            for ch in 0..8 {
                let first = (0..8).find(|&c| saved_links[c] != 0 && saved_links[c] == saved_links[ch]);
                if let Some(a) = first.filter(|&a| a != ch && (a < 4) == (ch < 4)) {
                    let base = if ch < 4 { 0 } else { 4 };
                    let mut m = masks_of(&dsp, base);
                    links::mask_join(&mut m, a - base, ch - base);
                    set_masks(&mut dsp, base, &m);
                }
            }
        }
        let rew = crate::rew::RewState::new(Some(&data_dir));
        let cal = crate::wizard::CalState::load(&data_dir);
        let settings = crate::settings::Settings::load(&data_dir);
        link.set_meters(settings.meters);
        let engine = Arc::new(Engine {
            shared: Mutex::new(Shared {
                dsp,
                preset_names: vec![String::new(); PRESETS],
                preset_used: vec![false; PRESETS],
                current_preset: None,
                dirty: false,
                revision: 1,
                log: VecDeque::new(),
                synced_once: false,
            }),
            link,
            data_dir,
            rew,
            cal,
            settings: Mutex::new(settings),
            started: std::time::Instant::now(),
        });
        let e2 = engine.clone();
        std::thread::Builder::new()
            .name("dsp-events".into())
            .spawn(move || {
                for ev in rx {
                    e2.on_link_event(ev);
                }
            })
            .ok();
        engine
    }

    pub fn settings(&self) -> crate::settings::Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Store a new access token and nothing else (the other settings are not applied again: a
    /// start option such as --rew may be in force over the saved one).
    pub fn set_token(&self, token: &str) -> Result<(), String> {
        let mut g = self.settings.lock().unwrap();
        let mut s = g.clone();
        s.token = token.to_string();
        s.save(&self.data_dir)?;
        *g = s;
        Ok(())
    }

    /// Store new settings (applies the parts that need no restart: meters, REW address).
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub fn set_settings(&self, s: crate::settings::Settings) -> Result<(), String> {
        self.link.set_meters(s.meters);
        if !s.rew.trim().is_empty() {
            self.rew.set_addr(&s.rew);
        }
        s.save(&self.data_dir)?;
        *self.settings.lock().unwrap() = s;
        Ok(())
    }

    pub fn log(&self, text: impl Into<String>) {
        let mut g = self.shared.lock().unwrap();
        let t = self.started.elapsed().as_secs_f64();
        g.log.push_back(LogLine { t, text: text.into() });
        while g.log.len() > 200 {
            g.log.pop_front();
        }
        g.revision += 1;
    }

    fn on_link_event(&self, ev: LinkEvent) {
        match ev {
            LinkEvent::Log(s) => self.log(s),
            LinkEvent::Online(_) => self.bump(),
            LinkEvent::Offline(why) => {
                self.log(format!("offline: {why}"));
            }
            LinkEvent::Delivered(ok) => {
                if !ok {
                    self.shared.lock().unwrap().dirty = true;
                } else {
                    let mut g = self.shared.lock().unwrap();
                    if self.link.status().queued == 0 {
                        g.dirty = false;
                    }
                }
            }
            LinkEvent::Synced { program, preset_names, used, current } => {
                // changes queued while this read ran (not the ones re-sent below)
                let pending = self.link.status().queued > 0;
                let mut device = DspState::from_program(&program);
                device.normalize();
                let id = self.link.device_id();
                let mut g = self.shared.lock().unwrap();
                if let Some(n) = preset_names {
                    g.preset_names = n;
                }
                if let Some(u) = used {
                    g.preset_used = u;
                }
                if let Some(c) = current {
                    g.current_preset = c;
                }
                // the unit names every slot ("Default Preset"); show unused ones as empty
                let used = g.preset_used.clone();
                for (n, u) in g.preset_names.iter_mut().zip(used) {
                    if !u {
                        n.clear();
                    }
                }
                if g.dirty && g.synced_once {
                    // reconnect with unconfirmed changes: push our desired state again
                    let frames = g.dsp.diff_frames(Some(&device), id);
                    let n = frames.len();
                    drop(g);
                    for f in frames {
                        self.link.send(f);
                    }
                    self.log(format!("reconnected; re-sent {n} unconfirmed change(s)"));
                    g = self.shared.lock().unwrap();
                } else {
                    // The unit never reports mute, PEQ band bypass or EQ bypass: keep what we
                    // set and set it again, so the screen and the unit agree after a read.
                    let mut again = Vec::new();
                    if g.synced_once {
                        for (i, inp) in device.inputs.iter_mut().enumerate() {
                            inp.mute = g.dsp.inputs[i].mute;
                            if inp.mute {
                                again.push(Frame::new(id, cmd::MUTE, vec![i as u8, 1]));
                            }
                        }
                        for (k, out) in device.outputs.iter_mut().enumerate() {
                            let ch = (k + crate::model::INPUTS) as u8;
                            out.mute = g.dsp.outputs[k].mute;
                            if out.mute {
                                again.push(Frame::new(id, cmd::MUTE, vec![ch, 1]));
                            }
                            out.eq_bypass = g.dsp.outputs[k].eq_bypass;
                            if out.eq_bypass {
                                again.push(Frame::new(id, cmd::EQ_BYPASS, vec![ch, 1]));
                            }
                            for (b, band) in out.peq.iter_mut().enumerate() {
                                band.bypass = g.dsp.outputs[k].peq.get(b).is_some_and(|x| x.bypass);
                                if band.bypass {
                                    again.push(crate::model::peq_frame(id, ch, b as u8, band));
                                }
                            }
                        }
                    }
                    g.dsp = device;
                    g.synced_once = true;
                    if !again.is_empty() {
                        drop(g);
                        for f in again {
                            self.link.send(f);
                        }
                        g = self.shared.lock().unwrap();
                    }
                }
                g.dirty = false;
                g.revision += 1;
                drop(g);
                // changes made while this read ran are still queued: read once more after them,
                // so the screen ends up equal to the unit
                if pending {
                    self.link.reread(false);
                }
                self.log("settings read from the unit");
            }
        }
    }

    fn bump(&self) {
        self.shared.lock().unwrap().revision += 1;
    }

    pub fn snapshot(&self) -> DspState {
        self.shared.lock().unwrap().dsp.clone()
    }

    pub fn revision(&self) -> u64 {
        self.shared.lock().unwrap().revision
    }

    /// Change the desired state with `f`, then send only what changed.
    pub fn update<F: FnOnce(&mut DspState)>(&self, f: F) -> usize {
        self.update_with(f, true)
    }

    /// Like `update`, but linked channels do not follow (e.g. muting one side to measure it).
    pub fn update_unlinked<F: FnOnce(&mut DspState)>(&self, f: F) -> usize {
        self.update_with(f, false)
    }

    fn update_with<F: FnOnce(&mut DspState)>(&self, f: F, follow_links: bool) -> usize {
        let id = self.link.device_id();
        let frames = {
            let mut g = self.shared.lock().unwrap();
            let old = g.dsp.clone();
            f(&mut g.dsp);
            // as the editor does: a new filter type starts from its default Q
            for (o, out) in g.dsp.outputs.iter_mut().enumerate() {
                for (b, band) in out.peq.iter_mut().enumerate() {
                    if let Some(was) = old.outputs.get(o).and_then(|x| x.peq.get(b)) {
                        if was.kind != band.kind && was.q == band.q {
                            band.q = p::q_default(band.kind);
                        }
                    }
                }
            }
            g.dsp.normalize();
            let lk = links::from_masks(&old);
            if follow_links && links::sync(&old, &mut g.dsp, &lk) {
                g.dsp.normalize();
            }
            // the unit copies delay writes to linked outputs whatever we do; show it that way
            links::mirror_delay(&old, &mut g.dsp, &lk);
            let frames = g.dsp.diff_frames(Some(&old), id);
            if !frames.is_empty() {
                g.revision += 1;
                if !self.link.is_online() {
                    g.dirty = true;
                }
            }
            frames
        };
        let n = frames.len();
        for fr in frames {
            self.link.send(fr);
        }
        n
    }

    /// Linked channel groups (0..3 = In A..D, 4..7 = Out 1..4; 0 = not linked), from the
    /// unit's link masks.
    pub fn links(&self) -> Links {
        links::from_masks(&self.shared.lock().unwrap().dsp)
    }

    /// Link `other` with `ch` (it takes over `ch`'s settings) or unlink `other`. On the unit:
    /// CHANNEL_COPY [main, other], then LINK with the new masks, then a read of the unit.
    /// `other` keeps its own routing and delay (sent again right after the copy).
    pub fn set_link(&self, ch: usize, other: usize, on: bool) -> Result<usize, String> {
        if ch >= 8 || other >= 8 {
            return Err("channel must be In A..D or Out 1..4".into());
        }
        if on && (ch == other || (ch < 4) != (other < 4)) {
            return Err(if ch == other {
                "pick two different channels".into()
            } else {
                "only inputs with inputs, or outputs with outputs, can be linked".into()
            });
        }
        let base = if other < 4 { 0 } else { 4 };
        let id = self.link.device_id();
        let online = self.link.is_online();
        let mut frames = Vec::new();
        {
            let mut g = self.shared.lock().unwrap();
            let old = masks_of(&g.dsp, base);
            let mut m = old;
            if on {
                links::mask_join(&mut m, ch - base, other - base);
            } else {
                links::mask_leave(&mut m, other - base);
            }
            if m == old {
                return Ok(0);
            }
            set_masks(&mut g.dsp, base, &m);
            if on {
                let main = links::main_of(&m, ch - base) + base;
                frames.push(Frame::new(id, cmd::CHANNEL_COPY, vec![main as u8, other as u8]));
                // the follower keeps its own name, whatever the unit's copy did with it
                frames.push(own_name_frame(&g.dsp, id, other));
                if other >= 4 {
                    let o = &g.dsp.outputs[other - 4];
                    let r = p::delay_ms_to_raw(o.delay_ms);
                    frames.push(Frame::new(id, cmd::MATRIX, vec![other as u8, o.matrix]));
                    frames.push(Frame::new(id, cmd::DELAY, vec![other as u8, r as u8, (r >> 8) as u8]));
                }
                let lk = links::from_masks(&g.dsp);
                if online {
                    links::copy_from(&mut g.dsp, &lk, main);
                } else {
                    let before = g.dsp.clone();
                    links::copy_from(&mut g.dsp, &lk, main);
                    g.dirty |= before != g.dsp;
                }
            }
            // main channels first, then the members
            let mut order: Vec<usize> = (0..4).filter(|&c| m[c] != old[c]).collect();
            order.sort_by_key(|&c| std::cmp::Reverse(m[c].count_ones()));
            for c in order {
                frames.push(Frame::new(id, cmd::LINK, vec![(base + c) as u8, m[c]]));
            }
            g.revision += 1;
        }
        let n = frames.len();
        if online {
            for f in frames {
                self.link.send(f);
            }
            self.link.reread(false);
        }
        self.log(if on {
            format!("{} linked with {}", links::label(other), links::label(ch))
        } else {
            format!("{} unlinked", links::label(other))
        });
        Ok(n)
    }

    /// Copy every setting of `src` to `dst` (same kind; name and links stay). On the unit this
    /// is CHANNEL_COPY followed by a read.
    pub fn copy_channel(&self, src: usize, dst: usize) -> Result<(), String> {
        if src >= 8 || dst >= 8 || src == dst || (src < 4) != (dst < 4) {
            return Err("copy an input to another input, or an output to another output".into());
        }
        if self.link.is_online() {
            {
                let mut g = self.shared.lock().unwrap();
                crate::link::copy_channel(&mut g.dsp, src, dst);
                g.revision += 1;
            }
            let id = self.link.device_id();
            self.link.send(Frame::new(id, cmd::CHANNEL_COPY, vec![src as u8, dst as u8]));
            let nf = own_name_frame(&self.shared.lock().unwrap().dsp, id, dst);
            self.link.send(nf);
            self.link.reread(false);
        } else {
            self.update_unlinked(|d| crate::link::copy_channel(d, src, dst));
        }
        self.log(format!("copied {} to {}", links::label(src), links::label(dst)));
        Ok(())
    }

    pub fn links_json(&self) -> Value {
        let lk = self.links();
        let mut groups = Vec::new();
        let mut seen = [false; 9];
        for ch in 0..8 {
            let g = lk[ch] as usize;
            if g > 0 && !seen[g] {
                seen[g] = true;
                groups.push(links::members(&lk, ch).into_iter().map(links::label).collect::<Vec<_>>());
            }
        }
        json!({"groups": groups, "by_channel": lk,
            "synced": {"inputs": links::IN_KEYS, "outputs": links::OUT_KEYS},
            "note": "Links are kept by the unit (link masks). A change to one channel of a group is sent to every member. Name and routing stay per channel; the unit itself copies a delay change to the other members (linking keeps each one's delay)."})
    }

    /// Replace everything (load a file / snapshot) and push it.
    pub fn replace(&self, mut s: DspState) -> usize {
        s.normalize();
        // links live on the unit and change only through set_link
        self.update(move |d| {
            for (n, o) in s.inputs.iter_mut().zip(&d.inputs) {
                n.link_mask = o.link_mask;
            }
            for (n, o) in s.outputs.iter_mut().zip(&d.outputs) {
                n.link_mask = o.link_mask;
            }
            *d = s
        })
    }

    /// Send every value, e.g. after editing offline.
    pub fn push_all(&self) -> usize {
        let id = self.link.device_id();
        let frames = self.shared.lock().unwrap().dsp.diff_frames(None, id);
        let n = frames.len();
        for f in frames {
            self.link.send(f);
        }
        self.log(format!("sent all settings ({n} commands)"));
        n
    }

    /// Load preset `slot` (index 0..29; the unit counts 1..30): RECALL_PRESET, then a read.
    pub fn recall_preset(&self, slot: u8) -> Result<(), String> {
        if slot as usize >= PRESETS {
            return Err("preset slot must be 1..30".into());
        }
        if !self.link.is_online() {
            return Err("the unit is not connected".into());
        }
        {
            let g = self.shared.lock().unwrap();
            if g.synced_once && !g.preset_used.get(slot as usize).copied().unwrap_or(true) {
                return Err(format!("preset {} is empty", slot + 1));
            }
        }
        let id = self.link.device_id();
        self.link.send_expect(Frame::new(id, cmd::RECALL, vec![slot + 1]), vec![cmd::ACK], 5000);
        self.shared.lock().unwrap().current_preset = Some(slot);
        self.link.reread(false);
        self.log(format!("recalled preset {}", slot + 1));
        Ok(())
    }

    /// Store the current settings as preset `slot` (index 0..29): SET_NAME, then STORE_PRESET.
    pub fn store_preset(&self, slot: u8, name: &str) -> Result<(), String> {
        if slot as usize >= PRESETS {
            return Err("preset slot must be 1..30".into());
        }
        if !self.link.is_online() {
            return Err("the unit is not connected".into());
        }
        let id = self.link.device_id();
        let name = if name.trim().is_empty() { format!("Preset {}", slot + 1) } else { name.trim().to_string() };
        self.link.send_expect(Frame::new(id, cmd::STORE_NAME, p::name_bytes(&name, 14)), vec![cmd::ACK], 3000);
        self.link.send_expect(Frame::new(id, cmd::STORE_SLOT, vec![slot + 1]), vec![cmd::ACK], 10000);
        {
            let mut g = self.shared.lock().unwrap();
            g.dsp.preset_name = name.chars().take(14).collect();
            let pn = g.dsp.preset_name.clone();
            if let Some(n) = g.preset_names.get_mut(slot as usize) {
                *n = pn;
            }
            if let Some(u) = g.preset_used.get_mut(slot as usize) {
                *u = true;
            }
            g.current_preset = Some(slot);
            g.revision += 1;
        }
        self.log(format!("stored preset {} \"{}\"", slot + 1, name));
        Ok(())
    }

    /// Factory reset: wipes all 30 presets and sets the current values to the factory ones,
    /// then reads everything again.
    pub fn factory_reset(&self) -> Result<(), String> {
        if !self.link.is_online() {
            return Err("the unit is not connected".into());
        }
        let id = self.link.device_id();
        self.link.send_expect(Frame::new(id, cmd::FACTORY_RESET, vec![]), vec![cmd::ACK], 6000);
        {
            let mut g = self.shared.lock().unwrap();
            g.preset_used = vec![false; PRESETS];
            g.preset_names = vec![String::new(); PRESETS];
            g.current_preset = None;
            g.dirty = false;
            g.revision += 1;
        }
        self.link.reread(true);
        self.log("factory reset: all presets deleted, settings back to factory values");
        Ok(())
    }

    /// Unlock a password-locked unit: INIT_DONE twice, then UNLOCK [00, password].
    /// Blocks until the unit answers. Ok(true) = right password.
    pub fn unlock(&self, password: &str) -> Result<bool, String> {
        let pw = check_password(password)?;
        let id = self.link.device_id();
        for _ in 0..2 {
            self.link.request(Frame::new(id, cmd::END_SYNC, vec![]), vec![], 1000)?;
        }
        let mut v = vec![0u8];
        v.extend(p::name_bytes(&pw, 4));
        let r = self.link.request(Frame::new(id, cmd::UNLOCK, v), vec![cmd::UNLOCK], 2000)?;
        let ok = r.payload.get(1) == Some(&1);
        if ok {
            self.link.set_password(Some(pw), true);
            self.log("unit unlocked");
            self.link.reread(true);
        } else {
            self.log("wrong password: the unit stays locked");
        }
        self.bump();
        Ok(ok)
    }

    /// Set the unit's 4-character password. From the next connection on it asks for it.
    pub fn set_password(&self, password: &str) -> Result<(), String> {
        let pw = check_password(password)?;
        if !self.link.is_online() {
            return Err("the unit is not connected".into());
        }
        let id = self.link.device_id();
        self.link.send_expect(Frame::new(id, cmd::SET_PASSWORD, p::name_bytes(&pw, 4)), vec![cmd::ACK], 3000);
        // remembered for this session, so a reconnect unlocks by itself
        self.link.set_password(Some(pw), false);
        self.log("password set: the unit will ask for it when it is connected next time");
        Ok(())
    }

    /// The editor's EQ reset: seven flat peaks, Q 1.70, at 40 Hz … 10 kHz.
    pub fn reset_eq(&self, out: usize) -> usize {
        self.update(|d| {
            if let Some(o) = d.outputs.get_mut(out) {
                o.peq = model::default_bands();
            }
        })
    }

    pub fn test_tone(&self, mode: u8, freq_sel: u8) {
        let id = self.link.device_id();
        self.link.send(Frame::new(id, cmd::TEST_TONE, vec![mode, freq_sel]));
    }

    // ------------------------------------------------------------ files & snapshots

    pub fn save_last(&self) {
        let s = self.snapshot();
        if let Ok(t) = serde_json::to_string_pretty(&s) {
            let _ = crate::settings::write_file(&self.data_dir.join("last_state.json"), t);
        }
    }

    fn snap_path(&self, name: &str) -> Result<PathBuf, String> {
        let clean: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || " -_.".contains(*c)).collect();
        let clean = clean.trim().trim_matches('.').to_string();
        if clean.is_empty() {
            return Err("give the snapshot a name".into());
        }
        Ok(self.data_dir.join("snapshots").join(format!("{clean}.json")))
    }

    /// Save a session: every setting, the REW measurements and the calibration choices.
    pub fn save_snapshot(&self, name: &str) -> Result<String, String> {
        let path = self.snap_path(name)?;
        let cal = std::fs::read_to_string(self.data_dir.join("calibration.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let doc = json!({
            "format": "opendsp-session-1",
            "saved_unix": secs,
            "state": self.snapshot(),
            "measurements": self.rew.all_curves(),
            "calibration": cal,
        });
        let t = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
        crate::settings::write_file(&path, t).map_err(|e| e.to_string())?;
        self.log(format!("saved session \"{name}\""));
        Ok(path.display().to_string())
    }

    /// Whether a session or snapshot of that name exists.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub fn snapshot_exists(&self, name: &str) -> bool {
        self.snap_path(name).is_ok_and(|p| p.exists())
    }

    pub fn delete_snapshot(&self, name: &str) -> Result<(), String> {
        let path = self.snap_path(name)?;
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        self.log(format!("deleted session \"{name}\""));
        Ok(())
    }

    /// Load a session (or an older settings-only snapshot) and send what differs.
    pub fn load_snapshot(&self, name: &str) -> Result<usize, String> {
        let path = self.snap_path(name)?;
        let text = std::fs::read_to_string(&path).map_err(|_| "no session with that name".to_string())?;
        let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let state_v = if v.get("format").is_some() { v.get("state").cloned().unwrap_or(Value::Null) } else { v.clone() };
        let s: DspState = serde_json::from_value(state_v).map_err(|e| format!("not a session file: {e}"))?;
        if let Some(m) = v.get("measurements").cloned().filter(|m| m.is_array()) {
            if let Ok(c) = serde_json::from_value(m) {
                self.rew.set_all_curves(c);
            }
        }
        if let Some(c) = v.get("calibration").filter(|c| c.is_object()) {
            let _ = crate::settings::write_file(&self.data_dir.join("calibration.json"), c.to_string());
        }
        let n = self.replace(s);
        self.log(format!("loaded session \"{name}\" ({n} changes sent)"));
        Ok(n)
    }

    /// Load only some sections (see `library::PARTS`) of a saved session; the rest stays.
    pub fn load_snapshot_parts(&self, name: &str, parts: &[String]) -> Result<usize, String> {
        if parts.is_empty() {
            return Err("choose at least one part to load".into());
        }
        let path = self.snap_path(name)?;
        let text = std::fs::read_to_string(&path).map_err(|_| "no session with that name".to_string())?;
        let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let state_v = if v.get("format").is_some() { v.get("state").cloned().unwrap_or(Value::Null) } else { v.clone() };
        let from: DspState = serde_json::from_value(state_v).map_err(|e| format!("not a session file: {e}"))?;
        let mut err = None;
        // linked channels are copied as stored, so the session's values are taken as they are
        let n = self.update_unlinked(|d| {
            if let Err(e) = crate::library::copy_parts(&from, d, parts) {
                err = Some(e);
            }
        });
        if let Some(e) = err {
            return Err(e);
        }
        self.log(format!("loaded {} from session \"{name}\" ({n} changes sent)", parts.join(", ")));
        Ok(n)
    }

    /// Save section `kind` of channel `ch` (0..3 inputs, 4..7 outputs) to the library.
    pub fn library_save(&self, kind: crate::library::Kind, name: &str, ch: usize) -> Result<(), String> {
        let data = crate::library::extract(kind, &self.snapshot(), ch)?;
        crate::library::save(&self.data_dir, kind, name, data)?;
        self.log(format!("saved {} preset \"{}\"", kind.key(), name.trim()));
        Ok(())
    }

    /// Apply a library preset to the given channels (linked channels follow).
    pub fn library_apply(&self, kind: crate::library::Kind, name: &str, channels: &[usize]) -> Result<usize, String> {
        let item = crate::library::find(&self.data_dir, kind, name).ok_or_else(|| format!("no {} preset named “{}”", kind.key(), name.trim()))?;
        let chans: Vec<usize> = if kind.per_channel() { channels.to_vec() } else { vec![INPUTS] };
        if chans.is_empty() {
            return Err("choose a channel".into());
        }
        if let Some(c) = chans.iter().find(|c| !kind.fits(**c)) {
            return Err(format!("a {} preset does not fit channel {}", kind.key(), c));
        }
        let mut err = None;
        let n = self.update(|d| {
            for c in &chans {
                if let Err(e) = crate::library::apply(kind, d, *c, &item.data) {
                    err = Some(e);
                }
            }
        });
        if let Some(e) = err {
            return Err(e);
        }
        self.log(format!("applied {} preset \"{}\" ({n} changes sent)", kind.key(), item.name));
        Ok(n)
    }

    /// Saved sessions with their time (unix seconds) and whether they hold measurements.
    pub fn list_sessions(&self) -> Vec<(String, u64, usize)> {
        let mut v: Vec<(String, u64, usize)> = self
            .list_snapshots()
            .into_iter()
            .map(|n| {
                let p = self.snap_path(&n).ok();
                let meta = p.as_ref().and_then(|p| std::fs::metadata(p).ok());
                let t = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                let m = p
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .and_then(|v| v.get("measurements").and_then(|m| m.as_array()).map(|a| a.iter().filter(|x| !x.is_null()).count()))
                    .unwrap_or(0);
                (n, t, m)
            })
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v
    }

    pub fn list_snapshots(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.data_dir.join("snapshots"))
            .map(|r| {
                r.filter_map(|e| e.ok())
                    .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    // ------------------------------------------------------------ JSON views

    pub fn status_json(&self) -> Value {
        let st: LinkStatus = self.link.status();
        let g = self.shared.lock().unwrap();
        json!({
            "link": st,
            "config": self.link.config(),
            "revision": g.revision,
            "dirty": g.dirty,
            "current_preset": g.current_preset.map(|p| p + 1),
            "preset_name": g.dsp.preset_name,
            "unit": {"version": st.version, "model_code": st.model_code, "locked": st.locked},
        })
    }

    pub fn levels_json(&self) -> Value {
        let l = self.link.levels();
        let names = ["In A", "In B", "In C", "In D", "Out 1", "Out 2", "Out 3", "Out 4"];
        let ch: Vec<Value> = (0..8)
            .map(|k| {
                let db = l.db[k];
                json!({
                    "channel": names[k],
                    "level_db": if db <= p::METER_FLOOR_DB { Value::Null } else { json!((db * 10.0).round() / 10.0) },
                    "clip": db >= p::METER_CLIP_DB,
                    "limiting": k >= 4 && l.limit & (1 << (k - 4)) != 0,
                })
            })
            .collect();
        json!({
            "live": l.live() && self.link.is_online(),
            "simulated": l.simulated,
            "seq": l.seq,
            "scale": "dB on the original editor's meter scale (its LED ladder -40..+10, top LED +11 = clip); null = silence",
            "channels": ch,
            "raw": l.raw,
        })
    }

    pub fn full_json(&self) -> Value {
        let g = self.shared.lock().unwrap();
        let presets: Vec<Value> = g
            .preset_names
            .iter()
            .enumerate()
            .map(|(i, n)| json!({"slot": i + 1, "name": n, "used": g.preset_used.get(i).copied().unwrap_or(!n.is_empty())}))
            .collect();
        drop(g);
        let mut v = json!({
            "status": self.status_json(),
            "state": self.snapshot(),
            "presets": presets,
            "snapshots": self.list_snapshots(),
            "sessions": self.list_sessions().into_iter().map(|(n, t, m)| json!({"name": n, "saved_unix": t, "measurements": m})).collect::<Vec<_>>(),
            "links": self.links(),
        });
        let g = self.shared.lock().unwrap();
        v["log"] = json!(g.log.iter().rev().take(40).collect::<Vec<_>>());
        v
    }

    pub fn response_json(&self, out: usize, points: usize) -> Result<Value, String> {
        let s = self.snapshot();
        let o = s.outputs.get(out).ok_or("output must be 1..4")?;
        let r = response::output_response(o, points, true);
        Ok(json!({
            "output": out + 1,
            "name": o.name,
            "freq_hz": r.iter().map(|x| (x.0 * 10.0).round() / 10.0).collect::<Vec<_>>(),
            "magnitude_db": r.iter().map(|x| (x.1 * 100.0).round() / 100.0).collect::<Vec<_>>(),
            "phase_deg": r.iter().map(|x| x.2.round()).collect::<Vec<_>>(),
            "note": "Predicted from the settings (PEQ, crossover, gain) with standard filter formulas at 48 kHz; delay is not included.",
        }))
    }
}

/// CH_NAME frame that sets channel `ch` back to the name it has in `s`.
fn own_name_frame(s: &DspState, id: u8, ch: usize) -> Frame {
    if ch < INPUTS {
        model::name_frame(id, ch as u8, &s.inputs[ch].name, model::INPUT_NAME_LEN)
    } else {
        model::name_frame(id, ch as u8, &s.outputs[ch - INPUTS].name, model::OUTPUT_NAME_LEN)
    }
}

/// Link masks of one kind (base 0 = inputs, 4 = outputs).
pub fn masks_of(s: &DspState, base: usize) -> [u8; 4] {
    let mut m = [0u8; 4];
    for (c, x) in m.iter_mut().enumerate() {
        *x = if base == 0 { s.inputs[c].link_mask } else { s.outputs[c].link_mask };
    }
    m
}

pub fn set_masks(s: &mut DspState, base: usize, m: &[u8; 4]) {
    for (c, &x) in m.iter().enumerate() {
        if base == 0 {
            s.inputs[c].link_mask = x;
        } else {
            s.outputs[c].link_mask = x;
        }
    }
}

/// A unit password: exactly 4 printable ASCII characters.
pub fn check_password(pw: &str) -> Result<String, String> {
    let pw = pw.trim();
    if pw.len() != 4 || !pw.bytes().all(|b| (0x21..0x7f).contains(&b)) {
        return Err("the password must be exactly 4 letters, digits or signs".into());
    }
    Ok(pw.to_string())
}

pub fn load_json(path: &std::path::Path) -> Option<DspState> {
    let t = std::fs::read_to_string(path).ok()?;
    let mut s: DspState = serde_json::from_str(&t).ok()?;
    s.normalize();
    Some(s)
}

/// Channel number as people say it: "in a".."in d" → 0..3, "out 1".."out 4" → 4..7.
pub fn parse_channel(v: &Value) -> Option<usize> {
    if let Some(n) = v.as_u64() {
        return (n < 8).then_some(n as usize);
    }
    let s = v.as_str()?.to_ascii_lowercase().replace([' ', '_', '-'], "");
    if let Some(r) = s.strip_prefix("in").or_else(|| s.strip_prefix("input")) {
        let r = r.trim_start_matches("put");
        let c = r.chars().next()?;
        let i = if c.is_ascii_digit() { c as usize - '1' as usize } else { c as usize - 'a' as usize };
        return (i < INPUTS).then_some(i);
    }
    if let Some(r) = s.strip_prefix("out").or_else(|| s.strip_prefix("output")) {
        let r = r.trim_start_matches("put");
        let n: usize = r.parse().ok()?;
        return (1..=OUTPUTS).contains(&n).then_some(INPUTS + n - 1);
    }
    None
}

/// Parse REW "filter settings" text export lines like
/// `Filter  1: ON  PK       Fc   63.5 Hz  Gain  -4.20 dB  Q  4.30`.
pub fn parse_rew_filters(text: &str) -> Vec<PeqBand> {
    let mut v = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if !l.to_ascii_lowercase().starts_with("filter") {
            continue;
        }
        let toks: Vec<&str> = l.split_whitespace().collect();
        let on = toks.iter().any(|t| t.eq_ignore_ascii_case("ON"));
        let kind_tok = toks.iter().position(|t| t.eq_ignore_ascii_case("ON") || t.eq_ignore_ascii_case("OFF"));
        let kind = kind_tok.and_then(|i| toks.get(i + 1)).map(|t| t.to_ascii_uppercase()).unwrap_or_default();
        let num_after = |key: &str| -> Option<f32> {
            let i = toks.iter().position(|t| t.eq_ignore_ascii_case(key))?;
            toks.get(i + 1)?.replace(',', ".").parse().ok()
        };
        let (Some(fc), k) = (num_after("Fc"), kind.as_str()) else { continue };
        if k == "NONE" || k.is_empty() {
            continue;
        }
        let gain = num_after("Gain").unwrap_or(0.0);
        let q = num_after("Q").unwrap_or(0.707);
        let kind = match k {
            "PK" | "PEQ" | "MODAL" => 0,
            "LS" | "LSC" | "LSQ" | "LS6" | "LS12" => 1,
            "HS" | "HSC" | "HSQ" | "HS6" | "HS12" => 2,
            "HP" | "HPQ" => 4,
            "LP" | "LPQ" => 3,
            "AP" => 6,
            _ => continue,
        };
        v.push(PeqBand { freq_hz: fc, gain_db: gain, q, kind, bypass: !on });
    }
    v
}
