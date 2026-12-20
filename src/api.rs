//! Tools shared by the REST API and the MCP server. Each tool takes JSON arguments and returns
//! JSON, so an AI agent and the web interface use exactly the same operations.

use crate::engine::{parse_channel, parse_rew_filters, Engine};
use crate::link::LinkConfig;
use crate::model::{PeqBand, BANDS, INPUTS};
use crate::protocol::{EQ_TYPES, RATIOS, SLOPES};
use crate::rew;
use crate::wizard;
use serde_json::{json, Value};

fn ch_schema() -> Value {
    json!({"description": "Channel: 'In A'..'In D' or 'Out 1'..'Out 4' (or 0..7)", "type": ["string", "integer"]})
}

pub fn tools() -> Value {
    json!([
        {"name": "describe_device", "description": "What the DSP can do: channels, value ranges, filter types and slopes. Call this first.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "get_status", "description": "Connection state, link statistics, current preset, and the unit's version and password lock state.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "get_levels", "description": "Live signal levels of In A-D and Out 1-4 (dB on the unit's meter scale; clip at +11), output limiter activity, and whether the reading is live. Use it to check a change did not overload anything.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "get_links", "description": "Which channels are linked on the unit (e.g. a stereo pair). A change to one linked channel is copied to the others: level, mute, polarity, gate (inputs) or EQ, crossover, dynamics (outputs); a delay change on a linked output is copied by the unit itself. Name and routing stay per channel.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "link_channels", "description": "Link `with` to `channel` on the unit (it takes over channel's settings and follows from then on; its name, routing and delay stay until a delay is changed on either, which the unit copies to both), or unlink `with` (linked=false). Inputs link with inputs, outputs with outputs.", "inputSchema": {"type": "object", "required": ["channel", "with"], "properties": {"channel": ch_schema(), "with": ch_schema(), "linked": {"type": "boolean", "default": true}}}},
        {"name": "get_state", "description": "All current DSP settings (inputs, outputs, EQ, crossovers, dynamics, routing) in physical units.", "inputSchema": {"type": "object", "properties": {"channel": ch_schema()}}},
        {"name": "set_channel", "description": "Set basic values of one channel. Only given fields change.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {
            "channel": ch_schema(),
            "gain_db": {"type": "number", "description": "-60..+12 dB"},
            "mute": {"type": "boolean"},
            "phase_invert": {"type": "boolean"},
            "name": {"type": "string", "description": "inputs up to 10 characters, outputs up to 8"},
            "delay_ms": {"type": "number", "description": "outputs only, 0..680 ms"},
            "inputs": {"type": "array", "items": {"type": "string"}, "description": "outputs only: which inputs feed it, e.g. [\"A\",\"B\"]"}}}},
        {"name": "set_peq_band", "description": "Set one parametric EQ band of an output (bands 1..7). Only given fields change.", "inputSchema": {"type": "object", "required": ["channel", "band"], "properties": {
            "channel": ch_schema(), "band": {"type": "integer", "minimum": 1, "maximum": 7},
            "freq_hz": {"type": "number", "description": "19.7..20160 Hz (1/30-octave steps)"},
            "gain_db": {"type": "number", "description": "-12..+12 dB, 0.1 dB steps"},
            "q": {"type": "number", "description": "0.40..128 for peak and all-pass, 0.40..3.0 for shelves, low-pass and high-pass (snapped to the unit's Q table; changing the type alone resets Q to 1.70 or 0.71)"},
            "type": {"type": "string", "enum": ["peak", "low_shelf", "high_shelf", "low_pass", "high_pass", "allpass1", "allpass2"]},
            "bypass": {"type": "boolean"}}}},
        {"name": "reset_peq", "description": "Flatten all 7 EQ bands of an output (the editor's EQ reset: peaks at 40 Hz … 10 kHz, Q 1.70).", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema()}}},
        {"name": "set_eq_bypass", "description": "Bypass an output's whole EQ (all 7 bands) or switch it back on. The bands keep their settings.", "inputSchema": {"type": "object", "required": ["channel", "bypass"], "properties": {"channel": ch_schema(), "bypass": {"type": "boolean"}}}},
        {"name": "copy_channel", "description": "Copy every setting of one channel to another of the same kind (input to input, output to output). Names and links stay.", "inputSchema": {"type": "object", "required": ["from", "to"], "properties": {"from": ch_schema(), "to": ch_schema()}}},
        {"name": "set_crossover", "description": "Set the low-cut (high-pass) and/or high-cut (low-pass) filter of an output. Slopes: off, BW6, BL6, BW12, BL12, LR12, BW18, BL18, BW24, BL24, LR24.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {
            "channel": ch_schema(), "lowcut_hz": {"type": "number"}, "lowcut_slope": {"type": "string"}, "highcut_hz": {"type": "number"}, "highcut_slope": {"type": "string"}}}},
        {"name": "set_compressor", "description": "Output compressor/limiter. ratio_index 0..15 (0 = off).", "inputSchema": {"type": "object", "required": ["channel"], "properties": {
            "channel": ch_schema(), "ratio_index": {"type": "integer"}, "knee_db": {"type": "integer"}, "attack_ms": {"type": "number"}, "release_ms": {"type": "number"}, "threshold_db": {"type": "number"}}}},
        {"name": "set_gate", "description": "Input noise gate.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {
            "channel": ch_schema(), "attack_ms": {"type": "number"}, "release_ms": {"type": "number"}, "hold_ms": {"type": "number"}, "threshold_db": {"type": "number"}}}},
        {"name": "rew_status", "description": "Is REW (Room EQ Wizard) reachable through its API (REW: Preferences → API → start server), its version, audio status and the measurements it holds. Call this before the other rew_ tools.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "rew_set_address", "description": "Where REW's API listens (default 127.0.0.1:4735).", "inputSchema": {"type": "object", "required": ["address"], "properties": {"address": {"type": "string"}}}},
        {"name": "rew_measure", "description": "Run a REW sweep measurement (REW's 'SPL' measurement with REW's current soundcard, mic calibration and level settings; takes 10-60 s). With channel: mutes the other outputs (solo, default true) and bypasses that output's EQ (eq_off, default true) while measuring, then restores them, and keeps the curve on that output's EQ graph. Check REW's level settings first and keep the volume safe.", "inputSchema": {"type": "object", "properties": {"channel": ch_schema(), "name": {"type": "string"}, "solo": {"type": "boolean", "default": true}, "eq_off": {"type": "boolean", "default": true}}}},
        {"name": "rew_get_response", "description": "Frequency response of a REW measurement as [Hz, dB SPL] points. measurement: index, UUID or title (default: newest).", "inputSchema": {"type": "object", "properties": {"measurement": {"type": ["string", "integer"]}, "ppo": {"type": "integer", "default": 12, "description": "points per octave"}, "smoothing": {"type": "string", "default": "1/6", "description": "1/1, 1/2, 1/3, 1/6, 1/12, 1/24, 1/48, Var or Psy"}}}},
        {"name": "rew_auto_eq", "description": "Let REW calculate correction filters for a measurement of an output (flat target at REW's calculated level, inside this DSP's limits: 7 bands, -12..+12 dB) and apply them to the output's EQ (a snapshot is saved first). The range defaults to the output's crossover passband. The measurement must be made with the output's EQ off (rew_measure does that). Returns the filters and the deviation before and predicted after.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema(), "measurement": {"type": ["string", "integer"]}, "start_hz": {"type": "number"}, "end_hz": {"type": "number"}, "max_boost_db": {"type": "number", "default": 6}, "max_q": {"type": "number", "default": 10}, "flatness_db": {"type": "number", "default": 1}, "target_level_db": {"type": "number"}, "apply": {"type": "boolean", "default": true}}}},
        {"name": "rew_apply_filters", "description": "Copy the filters REW currently has for a measurement (e.g. ones set by hand in REW's EQ window) into an output's 7 EQ bands (a snapshot is saved first).", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema(), "measurement": {"type": ["string", "integer"]}}}},
        {"name": "rew_show_measurement", "description": "Draw a REW measurement on an output's EQ graph (with the curve predicted for the current EQ). measured_with_eq: whether the output's current EQ was on during that measurement.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema(), "measurement": {"type": ["string", "integer"]}, "measured_with_eq": {"type": "boolean", "default": false}}}},
        {"name": "rew_cancel", "description": "Stop a running REW sweep.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "rew_clear_curve", "description": "Remove the REW measurement drawn on an output's EQ graph.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema()}}},
        {"name": "calibration_setups", "description": "Speaker layouts the room-calibration wizard knows (2.0, 2.1, 2.2, 2.1.1 = stereo + kick bass + sub, 1.1, active 2-way, 4.0, or keep the current routing), with the role, name and inputs of each output.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "calibration_setup", "description": "Calibration step 1: set the outputs up for a layout (names, routing, starting crossovers with LR 24 — leave crossover_hz out to start at the layout's safe default and find the real one later with calibration_listen open_crossover + calibration_find_crossovers; or give crossover_hz — and for 2.1.1 the sub/kick crossover at crossover_low_hz, the kick bass playing between the two — unused outputs muted). Saves the snapshot 'before calibration' first and unlinks the outputs so each gets its own correction. fresh (default true) also flattens the EQ and resets level, delay and polarity of the used outputs.", "inputSchema": {"type": "object", "required": ["setup"], "properties": {"setup": {"type": "string", "description": "2.0, 2.1, 2.2, 2.1.1, 1.1, 2way, 4.0 or custom"}, "crossover_hz": {"type": "number"}, "crossover_low_hz": {"type": "number", "description": "2.1.1 only: sub/kick crossover"}, "fresh": {"type": "boolean", "default": true}}}},
        {"name": "calibration_status", "description": "Where a calibration stands: the layout, each output's role, whether it has a REW measurement and its deviation from flat (as measured and predicted with the current EQ), and the suggested preset slot.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "calibration_noise", "description": "Pink noise from the unit's own generator on one output (the others muted) to set the volume with REW's SPL meter (aim for about 75 dB at the mic). Without channel: stop the noise and restore the mutes.", "inputSchema": {"type": "object", "properties": {"channel": ch_schema()}}},
        {"name": "calibration_balance", "description": "Match the levels of the layout's outputs from their REW measurements: louder outputs are turned down to the quietest one (never up); subs end sub_boost_db above the mains. Run after rew_auto_eq on every output.", "inputSchema": {"type": "object", "properties": {"sub_boost_db": {"type": "number", "default": 0}}}},
        {"name": "calibration_listen", "description": "Prepare a measurement made in REW itself (free REW cannot be started through its API): only the given outputs play (the others muted), their EQ is bypassed when eq_off (default true), and the polarity of 'flip' outputs is inverted. Then the user presses Measure in REW, and you call calibration_take (or calibration_release). open_crossover=true (one output only) also opens that output's crossover filters (keeping a protective high-pass) to see how far the speaker reaches: the measurement taken then is kept for calibration_find_crossovers, not for the EQ.", "inputSchema": {"type": "object", "required": ["channels"], "properties": {"channels": {"type": "array", "items": ch_schema()}, "eq_off": {"type": "boolean", "default": true}, "flip": {"type": "array", "items": ch_schema()}, "open_crossover": {"type": "boolean", "default": false}}}},
        {"name": "calibration_measure_open", "description": "REW Pro: measure one output alone with its crossover filters opened up (protective high-pass kept) and EQ off, for calibration_find_crossovers. With free REW use calibration_listen with open_crossover=true and calibration_take.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema(), "name": {"type": "string"}}}},
        {"name": "calibration_find_crossovers", "description": "Calibration step 3: suggest the crossover frequencies from the open-crossover measurements of each speaker (also returns the measured curves, thinned to 1/12 octave): finds where the lower speaker fades out and the upper one fades in (-6 dB, 1/3-octave smoothed) and puts the crossover in the middle of their overlap; warns about gaps. apply=true sets them (then measure every output again for the EQ).", "inputSchema": {"type": "object", "properties": {"apply": {"type": "boolean", "default": false}}}},
        {"name": "calibration_set_crossovers", "description": "Change the crossover(s) of the applied layout (crossover_hz = mains side / woofer-tweeter, crossover_low_hz = sub/kick). Drops EQ measurements made with the old filters.", "inputSchema": {"type": "object", "properties": {"crossover_hz": {"type": "number"}, "crossover_low_hz": {"type": "number"}}}},
        {"name": "calibration_take", "description": "After calibration_listen and a measurement in REW: take REW's newest measurement (or the one named) as this output's measurement (drawn on its EQ graph, ready for rew_auto_eq) and put the outputs back as they were. wait=true first waits (up to 10 min) for a new measurement to appear in REW, so you can call it right after asking the person to press Measure.", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema(), "measurement": {"type": ["string", "integer"]}, "wait": {"type": "boolean", "default": false}}}},
        {"name": "calibration_wait_measurement", "description": "Wait (up to 10 min) until a new measurement appears in REW (the person pressed Measure there) and return its title and UUID. calibration_stop_waiting ends the wait.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "calibration_stop_waiting", "description": "End a running calibration_wait_measurement or calibration_take with wait=true.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "calibration_release", "description": "Undo calibration_listen / calibration_noise: mutes, polarity and EQ bypass as before, test noise off.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "calibration_polarity", "description": "Sub, kick bass or tweeter alignment around each pair's crossover (2.1.1: mains + kick, then kick + sub): keeps the polarity that gives more level there. Give measurement_as_set and measurement_flipped (two REW measurements of the pair playing together, made after calibration_listen without and with flip) and pair (index from calibration_status, default 0) to compare them. Without them REW measures every pair twice itself (needs REW Pro).", "inputSchema": {"type": "object", "properties": {"pair": {"type": "integer", "default": 0}, "measurement_as_set": {"type": ["string", "integer"]}, "measurement_flipped": {"type": ["string", "integer"]}}}},
        {"name": "calibration_save", "description": "Last calibration step: stop any test noise, keep the settings as a snapshot named name and store them in the unit as preset slot 1..30 (needs the unit connected).", "inputSchema": {"type": "object", "required": ["name"], "properties": {"slot": {"type": "integer"}, "name": {"type": "string"}}}},
        {"name": "apply_rew_filters", "description": "Load EQ filters exported from REW (Room EQ Wizard 'Export filter settings as text') into an output's 7 bands. Unused bands are flattened.", "inputSchema": {"type": "object", "required": ["channel", "text"], "properties": {"channel": ch_schema(), "text": {"type": "string"}}}},
        {"name": "get_predicted_response", "description": "Predicted magnitude/phase of an output from its EQ, crossover and gain (to compare with a REW measurement).", "inputSchema": {"type": "object", "required": ["channel"], "properties": {"channel": ch_schema(), "points": {"type": "integer", "default": 96}}}},
        {"name": "list_presets", "description": "The 30 preset slots of the unit: which are used, their names, and the active one.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "recall_preset", "description": "Load a used preset slot 1..30 from the unit's memory.", "inputSchema": {"type": "object", "required": ["slot"], "properties": {"slot": {"type": "integer"}}}},
        {"name": "store_preset", "description": "Store the current settings in the unit as preset slot 1..30.", "inputSchema": {"type": "object", "required": ["slot"], "properties": {"slot": {"type": "integer"}, "name": {"type": "string"}}}},
        {"name": "factory_reset", "description": "Factory reset of the unit: deletes ALL 30 presets and sets every value to factory defaults. Only when the person clearly asked for it; needs confirm=true.", "inputSchema": {"type": "object", "required": ["confirm"], "properties": {"confirm": {"type": "boolean"}}}},
        {"name": "unlock_unit", "description": "Unlock a unit that is locked with a password (get_status shows unit.locked).", "inputSchema": {"type": "object", "required": ["password"], "properties": {"password": {"type": "string", "description": "4 characters"}}}},
        {"name": "set_unit_password", "description": "Lock the unit with a 4-character password: from the next connection on it must be unlocked with it (also in the original editor). How to remove a password is not known yet, so only when the person asked for it; needs confirm=true.", "inputSchema": {"type": "object", "required": ["password", "confirm"], "properties": {"password": {"type": "string"}, "confirm": {"type": "boolean"}}}},
        {"name": "save_snapshot", "description": "Save a session on this computer: all settings plus the REW measurements and calibration choices (for A/B tests and going back). Replaces a session of the same name.", "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}},
        {"name": "load_snapshot", "description": "Load a saved session: sends its settings to the unit and restores its measurements.", "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}},
        {"name": "delete_snapshot", "description": "Delete a saved session from this computer.", "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}},
        {"name": "load_snapshot_parts", "description": "Load only some sections of a saved session for every channel and keep the rest, e.g. only the delays, or EQ + crossover. Parts: eq, crossover, dynamics, gate, delay, levels, polarity, routing, names.", "inputSchema": {"type": "object", "required": ["name", "parts"], "properties": {"name": {"type": "string"}, "parts": {"type": "array", "items": {"type": "string", "enum": ["eq", "crossover", "dynamics", "gate", "delay", "levels", "polarity", "routing", "names"]}}}}},
        {"name": "library_list", "description": "Part presets on this computer: one section of a channel that can be applied to any channel without touching the rest. Kinds: eq (7 bands), crossover (high/low-pass), dynamics (compressor/limiter), gate (inputs), delay (all four outputs at once), output (everything an output does: EQ, crossover, dynamics, delay, level, polarity). Built-ins (Flat EQ, limiters, gates, common crossovers) come first.", "inputSchema": {"type": "object", "properties": {"kind": {"type": "string", "enum": ["eq", "crossover", "dynamics", "gate", "delay", "output"]}}}},
        {"name": "library_save", "description": "Save one section of a channel as a named part preset (replaces one with the same name). For kind delay the channel is ignored: all four output delays are saved.", "inputSchema": {"type": "object", "required": ["kind", "name"], "properties": {"kind": {"type": "string", "enum": ["eq", "crossover", "dynamics", "gate", "delay", "output"]}, "name": {"type": "string"}, "channel": ch_schema()}}},
        {"name": "library_apply", "description": "Apply a part preset to one or more channels; only that section changes (linked channels follow). Gate presets fit inputs, the others outputs; delay presets set all outputs.", "inputSchema": {"type": "object", "required": ["kind", "name"], "properties": {"kind": {"type": "string", "enum": ["eq", "crossover", "dynamics", "gate", "delay", "output"]}, "name": {"type": "string"}, "channels": {"type": "array", "items": ch_schema()}, "channel": ch_schema()}}},
        {"name": "library_delete", "description": "Delete a saved part preset (built-ins cannot be deleted).", "inputSchema": {"type": "object", "required": ["kind", "name"], "properties": {"kind": {"type": "string"}, "name": {"type": "string"}}}},
        {"name": "list_snapshots", "description": "Saved sessions: name, when saved (unix time) and number of measurements, newest first.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "push_all", "description": "Send every setting to the unit again.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "read_from_unit", "description": "Read all settings back from the unit.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "test_tone", "description": "Built-in test signal generator, played on the outputs routed from the inputs. mode 0 = off (normal analog input), 1 = pink noise, 2 = white noise, 3 = sine. For a sine give sine_hz (snapped to the unit's 1/3-octave list, 20 Hz to 20 kHz) or sine_index 0..30. Start quietly: noise is loud.", "inputSchema": {"type": "object", "properties": {"mode": {"type": "integer"}, "sine_hz": {"type": "number"}, "sine_index": {"type": "integer"}}}},
        {"name": "set_connection", "description": "Choose how to reach the unit: usb, demo, off, serial:COM3, tcp:host:port; device_id 1..250.", "inputSchema": {"type": "object", "properties": {"transport": {"type": "string"}, "device_id": {"type": "integer"}}}}
    ])
}

fn slope_from(v: &Value) -> Option<u8> {
    if let Some(n) = v.as_u64() {
        return Some(n.min(10) as u8);
    }
    let s = v.as_str()?.to_ascii_uppercase().replace([' ', '-', '_'], "");
    if s == "OFF" || s.is_empty() {
        return Some(0);
    }
    SLOPES.iter().position(|x| x.replace(' ', "") == s).map(|i| i as u8)
}

fn eq_type_from(v: &Value) -> Option<u8> {
    if let Some(n) = v.as_u64() {
        return Some(n.min(6) as u8);
    }
    let s = v.as_str()?.to_ascii_lowercase().replace([' ', '-'], "_");
    let names = ["peak", "low_shelf", "high_shelf", "low_pass", "high_pass", "allpass1", "allpass2"];
    // older names: low_cut was the type-3 slot, high_cut type 4
    let s = match s.as_str() {
        "lp" | "lowpass" => "low_pass".to_string(),
        "hp" | "highpass" => "high_pass".to_string(),
        _ => s,
    };
    names.iter().position(|n| *n == s || n.replace('_', "") == s.replace('_', "")).map(|i| i as u8)
}

fn f(v: &Value, k: &str) -> Option<f32> {
    v.get(k)?.as_f64().map(|x| x as f32)
}
fn b(v: &Value, k: &str) -> Option<bool> {
    v.get(k)?.as_bool()
}

fn channel(args: &Value) -> Result<usize, String> {
    parse_channel(args.get("channel").unwrap_or(&Value::Null)).ok_or_else(|| "unknown channel (use 'In A'..'In D' or 'Out 1'..'Out 4')".into())
}
fn output(args: &Value) -> Result<usize, String> {
    let c = channel(args)?;
    c.checked_sub(INPUTS).ok_or_else(|| "this setting exists on outputs only (Out 1..Out 4)".to_string())
}

fn meas(args: &Value) -> Option<String> {
    match args.get("measurement")? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn r(x: f32, d: f64) -> f64 {
    ((x as f64) * d).round() / d
}

fn band_json(i: usize, bd: &PeqBand) -> Value {
    json!({"band": i + 1, "freq_hz": r(bd.freq_hz, 10.0), "gain_db": r(bd.gain_db, 10.0), "q": r(bd.q, 100.0), "type": EQ_TYPES[bd.kind as usize], "bypass": bd.bypass})
}

pub fn state_view(e: &Engine, ch: Option<usize>) -> Value {
    let s = e.snapshot();
    let input = |i: usize| {
        let x = &s.inputs[i];
        json!({"channel": format!("In {}", (b'A' + i as u8) as char), "name": x.name, "gain_db": r(x.gain_db, 10.0), "mute": x.mute, "phase_invert": x.phase_invert, "gate": x.gate})
    };
    let output = |o: usize| {
        let x = &s.outputs[o];
        let ins: Vec<String> = (0..4).filter(|k| x.matrix & (1 << k) != 0).map(|k| ((b'A' + k as u8) as char).to_string()).collect();
        json!({"channel": format!("Out {}", o + 1), "name": x.name, "gain_db": r(x.gain_db, 10.0), "mute": x.mute, "phase_invert": x.phase_invert,
            "delay_ms": r(x.delay_ms, 1000.0), "inputs": ins,
            "lowcut": {"freq_hz": r(x.lowcut.freq_hz, 10.0), "slope": SLOPES[x.lowcut.slope as usize]},
            "highcut": {"freq_hz": r(x.highcut.freq_hz, 10.0), "slope": SLOPES[x.highcut.slope as usize]},
            "peq": x.peq.iter().enumerate().map(|(i, b)| band_json(i, b)).collect::<Vec<_>>(), "eq_bypass": x.eq_bypass,
            "compressor": {"ratio": format!("1:{}", RATIOS[x.comp.ratio as usize]), "ratio_index": x.comp.ratio, "knee_db": x.comp.knee_db, "attack_ms": x.comp.attack_ms, "release_ms": x.comp.release_ms, "threshold_db": x.comp.threshold_db}})
    };
    match ch {
        Some(c) if c < INPUTS => input(c),
        Some(c) => output(c - INPUTS),
        None => json!({"preset_name": s.preset_name, "inputs": (0..4).map(input).collect::<Vec<_>>(), "outputs": (0..4).map(output).collect::<Vec<_>>()}),
    }
}

pub fn call(e: &Engine, name: &str, args: &Value) -> Result<Value, String> {
    let ok = |n: usize| json!({"ok": true, "commands_sent": n, "online": e.link.is_online()});
    match name {
        "describe_device" => Ok(json!({
            "channels": {"inputs": ["In A", "In B", "In C", "In D"], "outputs": ["Out 1", "Out 2", "Out 3", "Out 4"]},
            "inputs_have": ["gain -60..+12 dB", "mute", "phase invert", "noise gate"],
            "outputs_have": ["routing from any inputs", "gain -60..+12 dB", "mute", "phase invert", "delay 0..680 ms (20.8 µs steps)", "low-cut and high-cut crossover filters", "7 parametric EQ bands with a whole-EQ bypass", "compressor"],
            "unit_features": ["30 presets", "linking channels", "copying a channel", "password lock", "factory reset", "test generator"],
            "eq": {"bands": BANDS, "freq_hz": [19.7, 20160], "freq_steps": "1/30 octave", "gain_db": [-12, 12], "q": [0.40, 128], "q_shelf_lp_hp_max": 3.0, "q_values": crate::protocol::Q_TABLE.to_vec(), "types": EQ_TYPES, "whole_eq_bypass": true},
            "crossover_slopes": SLOPES,
            "compressor_ratios": RATIOS.iter().map(|r| if r.is_finite() { format!("1:{r}") } else { "limit".into() }).collect::<Vec<_>>(),
            "presets": 30,
            "tips": "Values are rounded to the unit's steps; read them back with get_state. Save a snapshot before experimenting so you can return with load_snapshot."
        })),
        "get_status" => Ok(e.status_json()),
        "get_levels" => Ok(e.levels_json()),
        "get_links" => Ok(e.links_json()),
        "link_channels" => {
            let c = channel(args)?;
            let w = parse_channel(args.get("with").unwrap_or(&Value::Null)).ok_or("unknown 'with' channel")?;
            let on = args.get("linked").and_then(|v| v.as_bool()).unwrap_or(true);
            let n = e.set_link(c, w, on)?;
            let mut v = ok(n);
            v["links"] = e.links_json();
            Ok(v)
        }
        "get_state" => {
            let ch = args.get("channel").and_then(parse_channel);
            Ok(state_view(e, ch))
        }
        "set_channel" => {
            let c = channel(args)?;
            let a = args.clone();
            let n = e.update(|s| {
                if c < INPUTS {
                    let x = &mut s.inputs[c];
                    if let Some(v) = f(&a, "gain_db") { x.gain_db = v }
                    if let Some(v) = b(&a, "mute") { x.mute = v }
                    if let Some(v) = b(&a, "phase_invert") { x.phase_invert = v }
                    if let Some(v) = a.get("name").and_then(|v| v.as_str()) { x.name = v.into() }
                } else {
                    let x = &mut s.outputs[c - INPUTS];
                    if let Some(v) = f(&a, "gain_db") { x.gain_db = v }
                    if let Some(v) = b(&a, "mute") { x.mute = v }
                    if let Some(v) = b(&a, "phase_invert") { x.phase_invert = v }
                    if let Some(v) = a.get("name").and_then(|v| v.as_str()) { x.name = v.into() }
                    if let Some(v) = f(&a, "delay_ms") { x.delay_ms = v }
                    if let Some(list) = a.get("inputs").and_then(|v| v.as_array()) {
                        let mut m = 0u8;
                        for it in list {
                            if let Some(i) = it.as_str().and_then(|s| parse_channel(&json!(format!("in {s}"))).or_else(|| parse_channel(&json!(s)))) {
                                if i < INPUTS { m |= 1 << i }
                            }
                        }
                        x.matrix = m;
                    }
                }
            });
            Ok(ok(n))
        }
        "set_peq_band" => {
            let o = output(args)?;
            let band = args.get("band").and_then(|v| v.as_u64()).filter(|b| (1..=7).contains(b)).ok_or("band must be 1..7")? as usize - 1;
            let a = args.clone();
            let ty = a.get("type").map(|v| eq_type_from(v).ok_or("unknown EQ type")).transpose()?;
            let n = e.update(|s| {
                let x = &mut s.outputs[o].peq[band];
                if let Some(v) = f(&a, "freq_hz") { x.freq_hz = v }
                if let Some(v) = f(&a, "gain_db") { x.gain_db = v }
                if let Some(v) = f(&a, "q") { x.q = v }
                if let Some(v) = ty { x.kind = v }
                if let Some(v) = b(&a, "bypass") { x.bypass = v }
            });
            let s = e.snapshot();
            Ok(json!({"ok": true, "commands_sent": n, "band": band_json(band, &s.outputs[o].peq[band])}))
        }
        "reset_peq" => {
            let o = output(args)?;
            Ok(ok(e.reset_eq(o)))
        }
        "set_eq_bypass" => {
            let o = output(args)?;
            let on = b(args, "bypass").ok_or("bypass must be true or false")?;
            Ok(ok(e.update(|s| s.outputs[o].eq_bypass = on)))
        }
        "copy_channel" => {
            let from = parse_channel(args.get("from").unwrap_or(&Value::Null)).ok_or("unknown 'from' channel")?;
            let to = parse_channel(args.get("to").unwrap_or(&Value::Null)).ok_or("unknown 'to' channel")?;
            e.copy_channel(from, to)?;
            Ok(json!({"ok": true, "online": e.link.is_online()}))
        }
        "factory_reset" => {
            if b(args, "confirm") != Some(true) {
                return Err("a factory reset deletes all 30 presets: call again with confirm=true if the person really wants that".into());
            }
            e.factory_reset()?;
            Ok(json!({"ok": true, "note": "the unit is read again in the background"}))
        }
        "unlock_unit" => {
            let ok = e.unlock(args.get("password").and_then(|v| v.as_str()).unwrap_or(""))?;
            if ok { Ok(json!({"ok": true, "unlocked": true})) } else { Err("wrong password: the unit stays locked".into()) }
        }
        "set_unit_password" => {
            if b(args, "confirm") != Some(true) {
                return Err("a password locks the unit (also for the original editor): call again with confirm=true if the person really wants that".into());
            }
            e.set_password(args.get("password").and_then(|v| v.as_str()).unwrap_or(""))?;
            Ok(json!({"ok": true, "note": "the unit asks for this password from its next connection on"}))
        }
        "set_crossover" => {
            let o = output(args)?;
            let a = args.clone();
            let ls = a.get("lowcut_slope").map(|v| slope_from(v).ok_or("unknown slope")).transpose()?;
            let hs = a.get("highcut_slope").map(|v| slope_from(v).ok_or("unknown slope")).transpose()?;
            Ok(ok(e.update(|s| {
                let x = &mut s.outputs[o];
                if let Some(v) = f(&a, "lowcut_hz") { x.lowcut.freq_hz = v }
                if let Some(v) = ls { x.lowcut.slope = v }
                if let Some(v) = f(&a, "highcut_hz") { x.highcut.freq_hz = v }
                if let Some(v) = hs { x.highcut.slope = v }
            })))
        }
        "set_compressor" => {
            let o = output(args)?;
            let a = args.clone();
            Ok(ok(e.update(|s| {
                let c = &mut s.outputs[o].comp;
                if let Some(v) = a.get("ratio_index").and_then(|v| v.as_u64()) { c.ratio = v.min(15) as u8 }
                if let Some(v) = a.get("knee_db").and_then(|v| v.as_u64()) { c.knee_db = v.min(12) as u8 }
                if let Some(v) = f(&a, "attack_ms") { c.attack_ms = v }
                if let Some(v) = f(&a, "release_ms") { c.release_ms = v }
                if let Some(v) = f(&a, "threshold_db") { c.threshold_db = v }
            })))
        }
        "set_gate" => {
            let c = channel(args)?;
            if c >= INPUTS {
                return Err("the noise gate exists on inputs only (In A..In D)".into());
            }
            let a = args.clone();
            Ok(ok(e.update(|s| {
                let g = &mut s.inputs[c].gate;
                if let Some(v) = f(&a, "attack_ms") { g.attack_ms = v }
                if let Some(v) = f(&a, "release_ms") { g.release_ms = v }
                if let Some(v) = f(&a, "hold_ms") { g.hold_ms = v }
                if let Some(v) = f(&a, "threshold_db") { g.threshold_db = v }
            })))
        }
        "rew_status" => e.rew.exclusive(name, || rew::status(e)),
        "rew_set_address" => {
            e.rew.set_addr(args.get("address").and_then(|v| v.as_str()).unwrap_or(""));
            Ok(json!({"ok": true, "address": e.rew.addr()}))
        }
        "rew_measure" => {
            let o = match args.get("channel") {
                Some(_) => Some(output(args)?),
                None => None,
            };
            let nm = args.get("name").and_then(|v| v.as_str()).map(str::to_string);
            e.rew.exclusive(name, || rew::measure(e, o, nm, b(args, "solo").unwrap_or(true), b(args, "eq_off").unwrap_or(true)))
        }
        "rew_get_response" => {
            let id = meas(args);
            let ppo = args.get("ppo").and_then(|v| v.as_u64()).unwrap_or(12) as u32;
            let sm = args.get("smoothing").and_then(|v| v.as_str()).unwrap_or("1/6").to_string();
            e.rew.exclusive(name, || rew::get_response(e, id.as_deref(), ppo, &sm))
        }
        "rew_auto_eq" => {
            let o = output(args)?;
            let d = rew::AutoEq::default();
            let opt = rew::AutoEq {
                start_hz: f(args, "start_hz"),
                end_hz: f(args, "end_hz"),
                max_boost_db: f(args, "max_boost_db").unwrap_or(d.max_boost_db),
                max_q: f(args, "max_q").unwrap_or(d.max_q),
                flatness_db: f(args, "flatness_db").unwrap_or(d.flatness_db),
                target_level_db: f(args, "target_level_db"),
                apply: b(args, "apply").unwrap_or(true),
            };
            let id = meas(args);
            e.rew.exclusive(name, || rew::auto_eq(e, o, id.as_deref(), opt))
        }
        "rew_apply_filters" => {
            let o = output(args)?;
            let id = meas(args);
            e.rew.exclusive(name, || rew::apply_filters(e, o, id.as_deref()))
        }
        "rew_show_measurement" => {
            let o = output(args)?;
            let id = meas(args);
            e.rew.exclusive(name, || rew::show_on_graph(e, o, id.as_deref(), b(args, "measured_with_eq").unwrap_or(false)))
        }
        "rew_cancel" => rew::cancel(e).map(|_| json!({"ok": true})),
        "calibration_setups" => Ok(json!({"setups": wizard::layouts_json(), "current": e.cal.setup().map(|x| x.id)})),
        "calibration_setup" => {
            let id = args.get("setup").and_then(|v| v.as_str()).ok_or("setup is required")?;
            wizard::apply_setup(e, id, f(args, "crossover_hz"), f(args, "crossover_low_hz"), b(args, "fresh").unwrap_or(true))
        }
        "calibration_status" => Ok(wizard::status_json(e)),
        "calibration_noise" => match args.get("channel") {
            Some(_) => Ok(wizard::noise(e, Some(output(args)?))),
            None => Ok(wizard::noise(e, None)),
        },
        "calibration_balance" => wizard::balance(e, None, f(args, "sub_boost_db").unwrap_or(0.0)),
        "calibration_listen" => {
            let list = |k: &str| -> Result<Vec<usize>, String> {
                args.get(k).and_then(|v| v.as_array()).map(|a| a.iter().map(|c| output(&json!({"channel": c}))).collect()).unwrap_or(Ok(vec![]))
            };
            let play = list("channels")?;
            if play.is_empty() {
                return Err("channels: give the outputs that should play".into());
            }
            if b(args, "open_crossover").unwrap_or(false) {
                if play.len() != 1 {
                    return Err("open_crossover measures one output at a time".into());
                }
                return wizard::listen_wide(e, play[0]);
            }
            Ok(wizard::listen(e, &play, b(args, "eq_off").unwrap_or(true), &list("flip")?))
        }
        "calibration_measure_open" => {
            let o = output(args)?;
            let n = args.get("name").and_then(|v| v.as_str()).map(str::to_string).unwrap_or_else(|| format!("Out {} open", o + 1));
            e.rew.exclusive(name, || wizard::measure_wide(e, o, n))
        }
        "calibration_find_crossovers" => wizard::find_crossovers(e, b(args, "apply").unwrap_or(false)),
        "calibration_set_crossovers" => wizard::set_crossovers(e, f(args, "crossover_hz"), f(args, "crossover_low_hz")),
        "calibration_take" => {
            let o = output(args)?;
            let id = meas(args);
            let wait = b(args, "wait").unwrap_or(false);
            e.rew.exclusive(name, || {
                if wait {
                    match wizard::wait_new(e) {
                        Ok((_, u)) => wizard::take(e, o, Some(&u)),
                        Err(x) => {
                            wizard::release(e);
                            Err(x)
                        }
                    }
                } else {
                    wizard::take(e, o, id.as_deref())
                }
            })
        }
        "calibration_wait_measurement" => e.rew.exclusive(name, || wizard::wait_new(e).map(|(t, u)| json!({"title": t, "uuid": u}))),
        "calibration_stop_waiting" => {
            wizard::stop_waiting(e);
            Ok(json!({"ok": true}))
        }
        "calibration_release" => Ok(wizard::release(e)),
        "calibration_polarity" => {
            let s = |k: &str| match args.get(k) {
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Number(n)) => Some(n.to_string()),
                _ => None,
            };
            let pair = args.get("pair").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let given = match (s("measurement_as_set"), s("measurement_flipped")) {
                (Some(a), Some(b)) => Some((a, b)),
                (None, None) => None,
                _ => return Err("give both measurement_as_set and measurement_flipped, or neither".into()),
            };
            e.rew.exclusive(name, || {
                let given = match given {
                    Some((a, b)) => Some((rew::resolve_id(e, &a)?, rew::resolve_id(e, &b)?)),
                    None => None,
                };
                wizard::polarity(e, None, pair, given)
            })
        }
        "calibration_save" => {
            let slot = match args.get("slot").and_then(|v| v.as_u64()) {
                Some(n) if (1..=30).contains(&n) => n as usize - 1,
                Some(_) => return Err("slot must be 1..30".into()),
                None => wizard::free_slot(e),
            };
            wizard::save(e, slot, args.get("name").and_then(|v| v.as_str()).unwrap_or(""))
        }
        "rew_clear_curve" => {
            e.rew.clear_curve(output(args)?);
            Ok(json!({"ok": true}))
        }
        "apply_rew_filters" => {
            let o = output(args)?;
            let text = args.get("text").and_then(|v| v.as_str()).ok_or("text is required")?;
            let bands = parse_rew_filters(text);
            if bands.is_empty() {
                return Err("no filters found; paste REW's 'Export filter settings as text' output".into());
            }
            let used = bands.len().min(BANDS);
            let dropped = bands.len().saturating_sub(BANDS);
            let n = e.update(|s| {
                let mut v = crate::model::default_bands();
                for (i, bd) in bands.into_iter().take(BANDS).enumerate() {
                    v[i] = bd;
                }
                s.outputs[o].peq = v;
            });
            Ok(json!({"ok": true, "bands_used": used, "filters_dropped": dropped, "commands_sent": n,
                "note": if dropped > 0 { "the unit has 7 bands per output; extra filters were left out" } else { "" }}))
        }
        "get_predicted_response" => {
            let o = output(args)?;
            let pts = args.get("points").and_then(|v| v.as_u64()).unwrap_or(96) as usize;
            e.response_json(o, pts)
        }
        "list_presets" => {
            let g = e.shared.lock().unwrap();
            Ok(json!({"current": g.current_preset.map(|p| p + 1), "slots": g.preset_names.iter().enumerate().map(|(i, n)| json!({"slot": i + 1, "name": n, "used": g.preset_used.get(i).copied().unwrap_or(false)})).collect::<Vec<_>>()}))
        }
        "recall_preset" | "store_preset" => {
            let slot = args.get("slot").and_then(|v| v.as_u64()).filter(|s| (1..=30).contains(s)).ok_or("slot must be 1..30")? as u8 - 1;
            if name == "recall_preset" {
                e.recall_preset(slot)?;
            } else {
                e.store_preset(slot, args.get("name").and_then(|v| v.as_str()).unwrap_or(""))?;
            }
            Ok(json!({"ok": true}))
        }
        "save_snapshot" => {
            let path = e.save_snapshot(args.get("name").and_then(|v| v.as_str()).unwrap_or(""))?;
            Ok(json!({"ok": true, "file": path}))
        }
        "load_snapshot" => {
            let n = e.load_snapshot(args.get("name").and_then(|v| v.as_str()).unwrap_or(""))?;
            Ok(ok(n))
        }
        "list_snapshots" => Ok(json!(e.list_sessions().into_iter().map(|(n, t, m)| json!({"name": n, "saved_unix": t, "measurements": m})).collect::<Vec<_>>())),
        "delete_snapshot" => {
            e.delete_snapshot(args.get("name").and_then(|v| v.as_str()).unwrap_or(""))?;
            Ok(json!({"ok": true}))
        }
        "load_snapshot_parts" => {
            let parts: Vec<String> = args.get("parts").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            Ok(ok(e.load_snapshot_parts(args.get("name").and_then(|v| v.as_str()).unwrap_or(""), &parts)?))
        }
        "library_list" => {
            let kind = args.get("kind").and_then(|v| v.as_str()).map(|k| crate::library::Kind::parse(k).ok_or_else(|| format!("unknown kind “{k}”"))).transpose()?;
            Ok(json!(crate::library::list(&e.data_dir, kind)))
        }
        "library_save" | "library_apply" | "library_delete" => {
            let k = args.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let kind = crate::library::Kind::parse(k).ok_or_else(|| format!("unknown kind “{k}” (eq, crossover, dynamics, gate, delay, output)"))?;
            let tool = name;
            let pname = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            match tool {
                "library_save" => {
                    let ch = if kind.per_channel() { channel(args)? } else { crate::model::INPUTS };
                    e.library_save(kind, pname, ch)?;
                    Ok(json!({"ok": true}))
                }
                "library_apply" => {
                    let mut chans: Vec<usize> = args.get("channels").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(parse_channel).collect()).unwrap_or_default();
                    if let Some(c) = args.get("channel").and_then(parse_channel) {
                        chans.push(c);
                    }
                    Ok(ok(e.library_apply(kind, pname, &chans)?))
                }
                _ => {
                    crate::library::delete(&e.data_dir, kind, pname)?;
                    Ok(json!({"ok": true}))
                }
            }
        }
        "push_all" => Ok(ok(e.push_all())),
        "read_from_unit" => {
            e.link.resync();
            Ok(json!({"ok": true, "note": "reading in the background; call get_state in a moment"}))
        }
        "test_tone" => {
            let mode = args.get("mode").and_then(|v| v.as_u64()).unwrap_or(0).min(3) as u8;
            let idx = match args.get("sine_hz").and_then(|v| v.as_f64()) {
                Some(hz) => crate::protocol::tone::sine_index(hz as f32),
                None => args.get("sine_index").and_then(|v| v.as_u64()).unwrap_or(0).min(30) as u8,
            };
            let idx = if mode == crate::protocol::tone::SINE { idx } else { 0 };
            e.test_tone(mode, idx);
            let what = ["off", "pink noise", "white noise", "sine"][mode as usize];
            Ok(json!({"ok": true, "mode": mode, "signal": what, "sine_index": idx,
                "sine_hz": if mode == crate::protocol::tone::SINE { json!(crate::protocol::tone::SINE_HZ[idx as usize]) } else { Value::Null }}))
        }
        "set_connection" => {
            let cfg = args.get("transport").and_then(|v| v.as_str()).map(LinkConfig::parse).unwrap_or_else(|| e.link.config());
            let id = args.get("device_id").and_then(|v| v.as_u64()).map(|v| v as u8).unwrap_or_else(|| e.link.device_id());
            e.link.reconfigure(cfg.clone(), id);
            e.log(format!("connection set to {} (device {id})", cfg.label()));
            Ok(json!({"ok": true, "transport": cfg.label(), "device_id": id}))
        }
        _ => Err(format!("unknown tool '{name}'")),
    }
}

/// One MCP JSON-RPC message → optional reply (None for notifications).
pub fn mcp_handle(e: &Engine, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let result: Result<Value, (i64, String)> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-06-18"),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "opentracksdsp", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Controls a 4-in/4-out loudspeaker DSP. Start with describe_device and get_state. Save a snapshot before tuning. For a full room calibration (new room or new speakers) follow the wizard's order: calibration_setups, calibration_setup, rew_status, calibration_noise per output to set a safe level (then without channel to stop), optionally find the crossovers from the speakers themselves (each output measured alone with calibration_listen open_crossover=true + calibration_take, or calibration_measure_open with REW Pro, then calibration_find_crossovers apply=true), measure each output with EQ off (rew_measure needs REW Pro; with free REW use calibration_listen, ask the user to press Measure in REW, then calibration_take), rew_auto_eq per output, calibration_balance, calibration_polarity when there is a sub or tweeter, rew_measure again with eq_off=false to check, calibration_save. For room/speaker correction of one output with REW running and its API on: rew_status, save_snapshot, rew_measure (per output, EQ off), rew_auto_eq, then rew_measure again to check (with eq_off=false). Without the API: the user exports REW's filters as text and you call apply_rew_filters. Keep levels safe; check get_levels."
        })),
        "notifications/initialized" | "notifications/cancelled" => return None,
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("");
            let args = msg.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            match call(e, name, &args) {
                Ok(v) => Ok(json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}], "structuredContent": v, "isError": false})),
                Err(err) => Ok(json!({"content": [{"type": "text", "text": err}], "isError": true})),
            }
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    };
    let id = id?;
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
    })
}
