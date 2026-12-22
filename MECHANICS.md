# MECHANICS — 4x4 mini DSP protocol and value rules

Everything here was read from the original editor (V1.05, a stripped C++Builder program) with
Deep mode (Ghidra pseudo-C + objdump). Addresses are virtual addresses in the original program.
Values marked **estimated** were not proven from code; they are best guesses and are listed as
open questions.

## 1. Transports

| Transport | Details | Source |
|---|---|---|
| USB HID | VID `0x0168`, PID `0x0821`; write = report id 0 + frame, zero-padded to the output report length (64 bytes) | HID enumerate handler `0x421b01`, JvHidDeviceController |
| Serial | 115200 baud, 8N1, same framing | COM setup form |
| TCP | same framing over a TCP socket (network form) | `fmNetwork` |

## 2. Frame

```
10 02 <p0> <p1> <LEN> <CMD> <payload...> 10 03 <CHK>
```

**Hardware-verified on a real 4x4 Mini** (project notes `Docs/NOTIZEN.md` and the Wireshark dissector
`Docs/minidsp_hid.lua`, both checked against USB captures; the app was then read against the real unit):

* Request address bytes `p0 p1` = `00 01` (device id 1); replies carry `01 00`.
* `LEN` = payload length + 1 (counts CMD).
* `CHK` = XOR of every byte from the first `10` up to and including the `03`.
* No byte stuffing. Each 64-byte HID report holds one frame; bytes after `CHK` are stale data from an
  earlier report and are cut off (`link::hid_frame`).
* Packet object built by `FUN_00404304` + `FUN_0040441c`, serialized/XORed in `FUN_00420e68`.

## 3. Link reliability (original behaviour, kept and improved)

* One packet in flight. The next queued packet goes when a reply arrives (`FUN_00420e68` queue).
* Timeout per packet: field `+0x148` ms (set by `FUN_0041f970(…,100/5000/10000)`), retries `+0x14c`.
* After retries: up to 4 extra waits, then "link broken" (timer `tmLinkBrokenTimer 0x41045c`).
* Queue coalescing: a new packet replaces a queued one with the same CMD+channel.
* Reply id must equal the selected device id (`+0x13f8`) — checked in `FUN_00421104`.

## 4. Replies (dispatcher `FUN_00421104`)

| Reply | Meaning | Handler |
|---|---|---|
| `0x01` | ACK of a set/store command (the ACK of `0x26` echoes the name) | inline |
| `0x10` → `0x1e` | GET_STATUS; the 4x4 Mini answers model code `0x1e` (30) | `0x4229d4` |
| `0x13` | GET_VERSION: ASCII, e.g. `4x4MINI V010` (read live from the unit) | `0x422ab8` |
| `0x2c` | GET_CONFIG; data byte 5 = 1 when the unit is locked with a password | `0x4232dc` |
| `0x22` | GET_PRESET_TABLE: 30 bytes, `ff` = slot used, index 0..29 | `0x423490` |
| `0x14` | GET_CURRENT_PRESET: 1 byte, **1-based** slot, 0 = none | `0x423604` |
| `0x29` | READ_PRESET_NAME `[idx 0..29]` → `[idx, 14 ASCII]`; empty slots read “Default Preset” | `0x423688` |
| `0x27` → `0x24` | READ_CHANNEL page `[n]` → `[n, 50 bytes]`, n 0..8 | `0x423860` |
| `0x12` | INIT_DONE, sent after the 9 pages | |
| `0x28` | stored preset chunk (bank download) | `0x423b2c` |
| `0x25` | bank upload chunk ack (8×50 + 19 bytes per preset, 32 slots, empty slot = first byte 0xFF) | `0x423e08`, `0x42577c` |
| `0x2d` | UNLOCK reply `[00, 01 = ok]` | inline |
| `0x40` | level meters (section 9) | `0x4246f8` |

### Connect / sync sequence (hardware-verified)

`0x10` → `0x13` → `0x2c` (if locked: `0x12`, `0x12`, `0x2d [00, pw×4]` with the password typed this
session) → `0x22` → `0x14` → `0x29 n` (n = 0..29) → `0x27 n` (n = 0..8) → `0x12`.
A short re-read (after recall, link or copy) is `0x22` → `0x14` → `0x27 0..8` → `0x12`.

### Store / recall / reset

* Recall slot n (1..30): `0x20 [n]`, ACK, then the short re-read. Empty slots are refused by the app.
* Store to slot n (1..30): `0x26 [name 14 bytes]`, ACK (echoes the name), `0x21 [n]`, ACK.
* Factory reset: `0x23` wipes every preset; the app then does a full read.

### Unit-side commands (hardware-verified)

| CMD | Payload | Meaning |
|---|---|---|
| `0x2a` | src, dst | CHANNEL_COPY: the unit copies one channel's settings to another |
| `0x3b` | ch, mask | LINK: link mask of a channel (see section 7) |
| `0x3c` | ch, on | EQ_BYPASS: bypass the whole 7-band EQ of an output (not stored in the image) |
| `0x2f` | 4 ASCII | SET_PASSWORD: locks the unit with this password |
| `0x2d` | 00, 4 ASCII | UNLOCK; reply `2d [00, 01]` = accepted |
| `0x23` | — | FACTORY_RESET |

**Link sequence** (as the original editor does it): `0x2a [main, follower]`, `0x3b [main, all member bits]`,
`0x3b [follower, 0]`, then the short re-read. Unlinking sets each channel's mask back to its own bit.

**Delay on linked outputs** (hardware-tested, V010): a DELAY write to one output of a linked group is copied by the
unit to the other members (Out 1 = 1.0 ms → read back Out 1 and Out 2 = 1.0 ms; an unlinked Out 3 stays separate).
MATRIX and NAME writes are not copied. Linking itself keeps the follower's delay (this program re-sends it right after
`0x2a`, before the `0x3b` masks). The controller mirrors this (`links::mirror_delay`), so its state matches the unit.

## 5. Set commands (builders → setters)

Channel byte `ch`: 0–3 = inputs A–D, 4–7 = outputs 1–4. u16 values are little-endian.
Linked channels: the setter applies the value to all channels in the link mask (`FUN_00413d70`).

| CMD | Payload | Meaning | Builder / setter |
|---|---|---|---|
| `0x33` | ch, band 0–6, **gain idx u16, freq idx u16**, q, type, bypass | PEQ band (outputs). Gain comes first: at the call `0x446654` the first word is `FUN_0041f514` (EQ gain) and the second `FUN_0041f540` (frequency); an independent hardware-verified write-up (GlassOnTin/opendsp-4x4) has the same order, e.g. flat ~100 Hz band `04 00 78 00 46 00 0a 04 00` | `0x414760` / `0x414640` |
| `0x32` | ch, freq u16, slope | Low-cut (high-pass) | `0x414a34` / `0x41493c` |
| `0x31` | ch, freq u16, slope | High-cut (low-pass) | `0x414c9c` / `0x414ba4` |
| `0x34` | ch, gain u16 | Gain (inputs and outputs) | `0x414f10` / `0x414e08` |
| `0x35` | ch, on | Mute | `0x415954` / `0x41580c` |
| `0x36` | ch, on | Phase invert | `0x4144e8` / `0x4143dc` |
| `0x38` | ch, delay u16 | Delay (outputs) | `0x415140` / `0x415068` |
| `0x3a` | ch, mask | Matrix: which inputs (bit0 = A … bit3 = D) feed this output | `0x4154fc` / `0x41545c` |
| `0x3d` | ch, name (10 bytes inputs, 8 bytes outputs) | Channel name (from the original editor's code; not yet seen in the hardware captures) | `0x415ca0` / `0x415bc4` |
| `0x30` | ch, ratio, knee, u16 ×3 (attack, release, threshold; order agrees with the independent write-up) | Compressor (outputs) | `0x413f18` / `0x413e40` |
| `0x3e` | ch, u16 ×4 (attack, release, hold, threshold; order agrees with the independent write-up) | Noise gate (inputs) | `0x4141d8` / `0x414104` |
| `0x39` | source, sine index | Test generator: source 0 = off (analog in), 1 = pink noise, 2 = white noise, 3 = sine; sine index 0..30 = 1/3-octave steps 20 Hz…20 kHz (4 = 50 Hz). Source codes from the independent write-up's captures | `0x40e960` / `0x40e9d4` |
| `0x15` | 1 byte | Global word at `+0x1a8` (meaning open) | `0x415334` / `0x4151dc` |
| `0x2d` | 00, password 4 bytes | Unlock (see “Unit-side commands”) | `0x4041a0` |

## 6. Value encodings

| Value | Rule | Range | Source |
|---|---|---|---|
| Frequency index | `Hz = 19.7 · 2^(i/30)` (hardware-verified; e.g. 31 = 40.3 Hz, 270 = 10.09 kHz) | 0..300 → 19.7 Hz … 20.2 kHz | `FUN_0041f540`, inverse `FUN_0041f5c8`, NOTIZEN |
| EQ gain | `idx = round(dB · 10) + 120` | 0..240 = −12..+12 dB | `FUN_0041f514` |
| Q | 101-entry table `protocol::Q_TABLE` (0.40 … 128, from the dissector); the app snaps to the nearest entry | Peak / all-pass: index 0..100; shelf, low-pass, high-pass: 0..35 (Q ≤ 3.0) | `Docs/minidsp_hid.lua`, NOTIZEN |
| Q on type change | Shelf / low-pass / high-pass → 0.71; Peak / all-pass → 1.70 | | NOTIZEN (editor behaviour) |
| EQ type | 0 Peak, 1 Low shelf, 2 High shelf, **3 Low-pass, 4 High-pass**, 5 All-pass 1, 6 All-pass 2 | 0..6 | hardware-verified (NOTIZEN); the language table agrees |
| EQ reset | band freq indexes 31, 71, 118, 161, 200, 240, 270 (40 Hz … 10 kHz), Q index 25 (1.70), 0 dB, Peak | | NOTIZEN |
| Defaults | gate attack/release/hold 50/500/100 ms, threshold −90 dB; compressor 50/500 ms, 1:1, threshold +20 dB | | read from the real unit |
| Filter slope | 0 = off, 1 BW-6, 2 BL-6, 3 BW-12, 4 BL-12, 5 LR-12, 6 BW-18, 7 BL-18, 8 BW-24, 9 BL-24, 10 LR-24 | 0..10 | `rzcLowCutSlop*` items; `0x44b518` (bypass → 0, else item+1) |
| Gain | device 0..400 = slider −280..120 (+280). 0–80: −60..−20 dB, 0.5 dB/step; 80–280: −20..0 dB, 0.1 dB/step; 280–400: 0..+12 dB, 0.1 dB/step | −60..+12 dB | `isGainOut1` (Min −280, Max 120) |
| Threshold (comp/gate) | slider −180..40, 0.5 dB/step | −90..+20 dB | form |
| Attack | ms = pos + 1 | 1..999 ms | form |
| Release | ms = pos + 1 | 10..3000 ms | form |
| Hold | ms = pos + 1 | 10..999 ms | form |
| Ratio | 16 steps 0..15; 0 = 1:1.0 (table **estimated**) | | `udCompRatioOut1` Max 15 |
| Knee | 0..12 dB | | `udCompKneeOut1` Max 12 |
| Delay | 0..32640 steps; 1 step = 1 sample @ 48 kHz (0..680 ms), confirmed by the independent write-up | | `isDelayOut1` Max 32640 |

## 7. Program block (reply `0x24`, parser `FUN_004183f8`)

Chunks are concatenated: `buf[n·50 + k] = payload[k+1]`.

| Offset | Size | Field |
|---|---|---|
| 0 | 2 | header (unknown) |
| 2 | 14 | preset name |
| 16 + i·24 (i = 0..3) | 24 | input i: name[10], gate attack/release/hold u16 at +10/+12/+14 (stored as ms − 1), gate threshold u16 +16, gain u16 +18, phase u16 +20, **link mask** u16 +22 |
| 112 + o·74 (o = 0..3) | 74 | output o: name[8], matrix u16 +8, low-cut / high-cut freq u16 +10/+12, slopes +14/+15, 7 × PEQ[gain idx u16, freq idx u16, q, type] from +16, comp ratio, knee, comp u16×3 (+58..+64), gain u16 +66, phase u16 +68, delay u16 +70, **link mask** u16 +72 |
| 408 | 22 | 11 global u16 (unknown) |

Total image 450 bytes (9 × 50). **Link mask**: bit 0..3 = inputs A–D, bit 4..7 = outputs 1–4 (same
numbering as `ch`). Unlinked channel = its own bit; the main of a link group = every member's bit;
a follower = 0. The app reads links from these masks, so links made with the original editor show up.

**Mute, band bypass and whole-EQ bypass are never read back**: they are set by command only. The app keeps
the values it set, shows them after a read, and sends them again (mute `0x35`, bypassed bands `0x33`,
EQ bypass `0x3c`) after every read.

## 8. RS-232 third-party control protocol (from the built-in help)

`7B 7D id cmd ch val_hi val_lo 7D 7B` — 0x41 gain step, 0x42 mute, 0x43 load preset,
0x44 input volume, 0x45 output volume, 0x48 get gain, 0x49 get mute, 0x4A get preset.

## 9. Level meters (command `0x40`)

- **Request**: command `0x40`, no payload. Built at `0x424688`, called at `0x4246b4`.
- **Timer**: form timer `tmInLevelDet`, Interval 300 ms (form resource bytes at `0xd3b97a`, `Interval 0x012c`), disabled until connected; OnTimer entry in the method table at `0x790948`.
  - Our app polls every **100 ms** (own choice, for smooth meters), backs off to 300 ms after 3 missed replies, waits at most 150 ms, and always lets set commands go first. A missed meter reply never drops the link.
- **Reply** `0x40`, handled by `FUN_004246f8`. 27 data bytes; the 8 levels are 3-byte groups at data offset
  **3k − 1**, order In A, In B, In C, In D, Out 1..4. In A's low byte is not in the reply (it would be at −1),
  so In A = bytes 0–1, In B = 2–4, … Out 4 = 20–22. Bytes 23–25 read `xx 00 01` and are not a level.
  *Hardware-checked 2026-12-19* with the unit's pink noise: lowering Out 1/2 (linked), Out 3 and Out 4 by
  10 dB each moved exactly the groups at 11/14, 17 and 20; music on In C/D showed at 5 and 8. (An earlier
  reading assumed `2 + 3k`, which put every channel one to the left and showed the `xx 00 01` trailer as a
  constant +10 dB on Out 4.)
  - Value `v = b0<<8 | b1<<16 | b2<<24` (a 32-bit sample-scale word with the low byte dropped).
  - All three bytes `0xFF` = no signal.
  - Byte 26: output limiter-active bits (bit n = Out n+1) — **estimated** (moved with the 2-byte offset).
- **Formula**: `level = 20·log10((v + 1e-6) · 2^-27)`; constants double `1e-6` at `0x42521c`, float `2^-27` at `0x425224`, `20.0` at `0x425228`.
- **Meter scale**: an LED lights when `threshold − 28 < level` (`28.0` at `0x42522c`), so the meter reading is `level + 28` dB.
- **LED ladders**: inputs at `0x763fc0` = −40, −30, −20, −10, −5, 0, +5, +10, +11; outputs at `0x763fe4` = −40, −30, −10, −5, 0, +5, +10, +11. The top LED (+11) is the clip light.
- Unknown: how this scale relates to dBFS / dBu and to the compressor threshold scale (recorded as an unknown).

## 10. REW bridge (this app's own feature, not in the original editor)

REW's local REST API (REW 5.40, API 0.9.9; REW serves its spec at `http://127.0.0.1:4735/doc.json`) was checked live on the
build computer. What the bridge relies on:

- **Address**: `127.0.0.1:4735` by default (`--rew HOST:PORT`, tool `rew_set_address`). Plain HTTP/1.1, JSON; REW
  answers chunked. Errors carry a `message`.
- **Blocking**: `POST /application/blocking true` makes posted actions answer only when finished (otherwise `202`).
  The bridge reads the old value and puts it back after each job.
- **Measure**: `POST /measure/command {"command":"SPL"}` with REW's own sweep, soundcard, calibration and level.
  Naming is set with `PUT /measure/naming` (`namingOption "Use as entered"`) and restored after. The new measurement
  is the one with the highest index in `GET /measurements`. *Stop sweep* sends `{"command":"Cancel"}`.
  While measuring, the bridge mutes the other outputs and bypasses the measured output's EQ bands (without
  following channel links), waits until those commands reached the unit, and restores exactly those fields after.
- **Response data**: `GET /measurements/{uuid}/frequency-response?ppo=48&smoothing=1/12`; `magnitude` is Base64 of
  big-endian 32-bit floats from `startFreq` at `ppo` points per octave (verified with a known imported curve).
- **Auto-EQ**: equaliser `Generic / Configurable PEQ` set to 7 filters, −12…+12 dB in 0.1 dB steps, Q 0.4…max Q,
  RBJ Q; target shape `None` (flat); `Calculate target level` (or a given level); match-target settings (range, max
  boost, flatness, narrow filters below 200 Hz, vary Q above 200 Hz, no shelves); `Match target`; then
  `GET /measurements/{uuid}/filters`. `PK` → peak, `LS`/`HS` → shelves; the 7 strongest are kept, sorted by
  frequency, unused bands flat. The configurable-equaliser and match-target settings are read before and restored.
  Verified live: a synthetic curve with +6 dB at 60 Hz, −5 dB at 180 Hz and +3 dB at 2.5 kHz gave PK 59.7 Hz −6.3 dB,
  PK 180.9 Hz +3.1 dB, PK 2520 Hz −3.1 dB; largest deviation 6.0 → 1.9 dB predicted.
- **Safety rule**: auto-EQ is refused when the measurement was made with the output's EQ active (the new filters
  replace the EQ, so they must be calculated from the speaker without it). A snapshot is saved before applying.
- **Prediction**: measured (dB relative to REW's target level, or the passband median) + (current EQ − EQ while
  measured) + (current level − level while measured), evaluated with the same biquads as the EQ graph.
- Not verified live: a real `SPL` sweep through the DSP (needs the mic and speakers; recorded as an unknown).
- REW only starts a measurement through its API with its **Pro upgrade licence**; without it `POST /measure/command`
  answers `401 "A Pro upgrade license is required for this action"` (seen live). Reading measurements, importing curves,
  the EQ window and `Match target` work without it. So the app also supports measurements started in REW itself: it
  prepares the outputs (`calibration_listen`), waits for a new entry in `GET /measurements` and takes it.

## 11. Room calibration wizard (this app's own feature)

“Calibrate room” (desktop top bar, web header `#calibrate`, tools `calibration_*`) walks through eight steps:

1. **Speakers** — layouts: 2.0 (L In A, R In B, full range); 2.1 (L/R high-pass at the crossover, Sub fed A+B low-pass);
   2.2 (two subs, both fed A+B); 2.1.1 (L/R high-pass at the upper crossover, Kick fed A+B band-pass between the
   two crossovers, Sub fed A+B low-pass at the lower crossover; defaults 160 Hz and 80 Hz, the lower one at least half an
   octave below); 1.1 (main fed A+B + sub); active 2-way stereo (woofer low-pass, tweeter high-pass,
   crossover ≥ 800 Hz); 4.0 (front/rear pairs, full range); “keep my routing” (measures the outputs that play now).
   Crossovers start as LR 24 at the layout's default (80 Hz; 160/80 Hz for 2.1.1; 2 kHz for 2-way) – a safe start,
   not a choice: the real crossover is chosen in step 3 from measurements. Only with “I already know my crossover
   frequency” (tool: `crossover_hz` given) is it set here. Unused outputs are muted.
   A snapshot “before calibration” is saved first; outputs are unlinked; “start fresh” flattens the EQ and resets level,
   delay and polarity of the used outputs. The layout and its crossovers are remembered in `calibration.json`
   (`setup`, `crossover_hz`, `crossover_low_hz`).
2. **Prepare** — REW check, mic and REW checklist, pink noise from the unit (`0x39` source 1) on one output with the
   others muted, to set about 75 dB at the mic.
3. **Crossover** (layouts with one) — each speaker is measured alone, EQ off, with its crossover filters opened up but a
   protective high-pass kept (sub: low-pass off; kick: high-pass 30 Hz, low-pass off; mains: high-pass 45 Hz; woofer:
   low-pass off; tweeter: high-pass at half the crossover, never below 800 Hz). Everything is restored afterwards. From
   each measurement (1/3-octave smoothed, 24 points per octave) the level is the median over the speaker's core band
   (sub 25–70 Hz, kick 70–200 Hz, mains 200–3000 Hz, woofer 100–800 Hz, tweeter 3–12 kHz) and its edge is the first
   frequency, going away from that band, where it stays more than 6 dB below for a quarter octave (so one room dip does
   not count). The crossover is the geometric middle of the lower speaker's upper edge and the upper speaker's lower edge
   (several speakers on one side: the weakest decides), kept within 40–140 Hz (sub↔kick), 80–300 Hz (kick↔mains),
   50–200 Hz (sub↔mains) or 800–5000 Hz (2-way), and snapped to the unit's frequency steps. Overlap below 1 octave is
   flagged; a gap (negative overlap) warns of a dip. The measured curves are returned thinned to 1/12 octave (`curves`)
   and drawn with the chosen crossover(s) as dashed lines; the sliders start at the suggestion and can be moved before
   *Apply* (`calibration_set_crossovers`). Applying drops EQ measurements made with the old filters, which is why the
   EQ measurements (step 4) come after this step.
4. **Measure** — each output alone with its EQ bypassed (REW Pro: the app sweeps; free REW: press Measure in REW, the app
   takes the new measurement and restores mutes/bypass).
5. **Correct** — REW auto-EQ for every measured output (flat target, its crossover passband, max boost 3 dB by default).
6. **Balance** — levels: every output's level = its REW target level (or passband median) + level change since measured;
   all are turned down to the quietest non-sub output (never up); subs end at that level + “sub level” (0–6 dB).
   A kick bass is matched like the mains. Polarity: each pair (mains + subs; with a kick bass first mains + kick at the
   upper crossover, then kick + sub at the lower one; or woofer + tweeter of one side) is measured playing together as
   set and with the second part's polarity flipped; the one with more power-averaged level between that pair's
   crossover/2 and crossover·2 is kept (it must win by more than 0.5 dB).
7. **Check** — measure again with the EQ on; largest deviation from flat before → now.
8. **Save** — name (14 characters) and preset slot (first empty one suggested; store sequence of §4), plus a snapshot
   with the same name. Offline: snapshot only.

## 12. Library, partial loading, web access (this app's own features)

* **Library** (`library.json` in the data folder, tools `library_*`): items `{name, kind, saved_unix, data}`; kinds
  `eq` (`peq`), `crossover` (`lowcut`, `highcut`), `output` (`peq`, `lowcut`, `highcut`, `gain_db`, `phase_invert`),
  `dynamics` (`compressor`), `gate` (input `gate`) and `delay` (`delays_ms`, all four outputs, clamped to the unit's
  maximum). Applying merges only those fields into the channel(s) through the normal update path, so linked channels
  follow and Undo works. Built-in items are listed first and cannot be replaced or deleted.
* **Partial session load** (`load_snapshot_parts`): copies only the named parts from a saved session onto the current
  state: `eq`, `crossover`, `dynamics`, `gate`, `delay`, `levels` (gains and mutes), `polarity`, `routing` (matrix),
  `names`. Links are not followed (each channel gets exactly what the session had).
* **Token**: accepted as `Authorization: Bearer …` or `?token=…` (URL-decoded, so `%20` and `+` work). The web page
  keeps it in `localStorage` and asks for it once when a request returns 401. `POST /api/token {"token": "…"}` (with the
  current token) sets a new one, valid at once for all workers; it is not an MCP tool, so agents are not offered it. It
  is stored in `settings.json`, or, when the program got its token at start (`--token`, `OPENTRACKSDSP_TOKEN`), in
  `web-token.json` together with the start token it replaces: once the start token differs from that, the file is
  dropped and the start token counts again.
* **HTTPS**: tiny_http with rustls; the certificate is made with rcgen (self-signed) for `localhost`, `127.0.0.1`, the
  computer name (and `.local`) and every local IPv4 address, valid 800 days (Apple's limit is 825) for server use only.
  At a start it is made again when a name is not covered or fewer than 200 days are left; names it had are kept.
  `--redirect ADDR` adds a plain HTTP listener that answers everything with 307 to the HTTPS address (not 301/308:
  browsers keep those even after HTTPS is turned off).
* **Firewall** (Windows): *Allow* runs `netsh advfirewall firewall add rule name="openTracksDSP 4x4" program=<this exe> profile=private,domain`
  elevated; *Remove* deletes that rule and the one from before the rename (`OpenDSP 4x4`) with one elevated prompt.

## 13. Linux service (Raspberry Pi)

`packaging/` holds what a Linux install needs: `install.sh` (install, update, rollback, uninstall),
`opentracksdsp.service` (systemd; user `opentracksdsp`, data in `/var/lib/opentracksdsp`, sandboxed with
`ProtectSystem=strict`), `99-opentracksdsp.rules` (udev: the group `opentracksdsp` may open hidraw/usb 0168:0821) and
`build-linux.sh` (static musl builds with cargo-zigbuild). On Linux the program uses hidapi's own hidraw backend
(`linux-native-basic-udev`, reads sysfs), so it needs no libudev and the binary has no library dependencies.
The service listens on 443 (HTTPS) and 80 (redirect) without root: the unit gives it `CAP_NET_BIND_SERVICE` and no
other capability. Before an update the installer keeps the program, the unit file and the settings file, and goes back
to all three together, because an older program does not know newer options. `OTD_CONF` in the settings file tells
settings written by 0.1.0 (port 8080, moved to 443/80 if unchanged) from newer ones.
The token reaches the service through `OPENTRACKSDSP_TOKEN` in `/etc/default/opentracksdsp`, so it does not show in
the process list. Data files are written only when their content changed, through a temporary file and a rename.
