# openTracksDSP 4×4 — manual

The complete guide to the program. Installing it (Windows, Raspberry Pi) is in [README.md](README.md).

## Starting it

* **Desktop window**: just start `opentracksdsp`. It also serves the web interface on http://127.0.0.1:8080/.
* **Headless** (e.g. a small computer fixed to the DSP, reached over Wi-Fi):
  `opentracksdsp --headless --token SECRET`, then open `http://<its-address>:8080/?token=SECRET` (or open the plain
  address: the page asks for the token once and remembers it). Add `--https` for an encrypted connection with a
  self-signed certificate (see *Web access* below), and `--redirect 0.0.0.0:80` to send plain `http://` visitors there.
  The Raspberry Pi installer sets this up on the standard ports: `https://<its-address>/`.
* **Try without hardware**: `--link demo` uses a built-in simulated unit (its meters are simulated too).
* Other links: `--link serial:COM3`, `--link tcp:192.168.1.50:5000`, `--link off` (offline editing). `--id N` picks the device id.
* `--view out1/dyn` (or `out1..4[/dyn|/delay|/channel|/rew|/presets|/session|/web|/settings]`, `in1..4[/channel]`,
  `system`, `calibrate[/1..8]`, `live`, `out1/library`) opens on a view.
  The web page takes the same as a hash: `http://host:8080/#out2/channel`, `#calibrate/3`.
* If the unit has an RS-232 port, a USB-serial adapter and `--link serial:/dev/ttyUSB0` also works.
* `--version` prints the version; `--help` lists every option.

## Using it

The screen has three layers (see `DESIGN.md`):

* **Top bar** – *Setup | Live* switch, connection (unit name, how it is connected, sync), preset, *Save* (sessions),
  *Calibrate room*, undo/redo, A/B compare, warnings, *Web & API* and the gear for *Settings*.
* **Editor** – the selected channel. Outputs: *Frequency* (drag EQ points, the HP/LP pills and the level tab on the
  graph; wheel = width/slope; double-click empty space adds a band, a band flattens it; the power switch next to
  each band in the *Filters* list bypasses it, the one in the list's heading bypasses the whole EQ), *Dynamics*
  (drag the knee and the end of the transfer curve, or the faders for threshold, ratio, knee, attack and release;
  *Reset* goes back to the defaults), *Delay* and *Channel* (name, level, sources, links, copy to). Inputs: *Gate*, *Channel*.
* **Delay** – all four outputs on one time line (ms on top, distance below). The output that plays first gets a
  *plays first* badge, the others show how much later they play. Drag a marker (Shift = fine, it snaps to whole
  samples at 48 kHz), wheel = 1 sample (Shift = 10), double-click = 0. *Align from speaker distances* sets the delays
  from measured distances to the listening place. Muted outputs and outputs without a source are not counted.
* **Console** – always visible signal flow: input strips → routing grid → output strips, each with fader,
  meter (dB, peak hold, clip light – click to clear), mute/solo/polarity. Click anywhere on a strip to select it,
  a row to edit that part, double-click the name to rename. **Right-click** a strip: rename, link with, unlink,
  copy settings to, mute, solo, polarity, level to 0 dB, open a page. Drag the console's top edge to make it (and its
  faders) taller; the height is remembered.
* **Live** (the *Live* side of the switch in the top bar) – a page for after the set-up: all eight channels as big
  faders with meters, the level as a large number (click it to type a value), peak (click to reset), mute and solo.
  Nothing else, so levels can be adjusted quickly. On a phone the web page opens on Live by itself.

**Presets (in the unit):** open the preset pill, click a slot to pick it, type a name, *Save* (or Enter). Saving over
a used slot asks first (Enter = OK); a green notice confirms it. *Load* (or a double-click) recalls a preset.

**Sessions (on this computer):** *Save* in the top bar stores everything – all settings, the REW measurements shown
on the EQ graphs and the calibration choices – under a name; click a saved session to load it, × deletes it. Sessions
are kept in the data folder (`snapshots/*.json`); older snapshot files still load.

**Settings** (gear, top right): web port, *This computer* / *Whole network* access, an optional token, **HTTPS**
on/off, the addresses to open from this computer and from other devices (the LAN address is shown; with a token they
carry it), **Allow through firewall…** (Windows asks for administrator rights and adds an inbound rule for this
program on private networks) – once the rule exists the button becomes **Remove firewall rule…**, device ID, meters
on/off, REW's API address, and the data folder. They are kept in `settings.json` in the data folder; command-line options win at start. If the new port cannot be
opened, the previous web settings are kept.

**Linking (stereo pairs):** on a channel's *Channel* page, under *Link*, pick the channel(s) that should move with it
(inputs with inputs, outputs with outputs – any pairing, e.g. Out 1+2 or Out 1+3). The other channel takes over this
one's settings, then every change to level, mute, polarity, gate (inputs) or EQ, crossover and dynamics (outputs) is
copied across – from the faders, the graphs, the web page and the API alike. Name and routing stay separate. Delay:
linking keeps each side's own delay, but the unit itself copies a delay change on a linked output to the other
members (tested on the hardware), so the app does the same – unlink first to give a pair different delays.
Solo on a linked output solos the pair. Linked channels show a chain mark in the console. Links are kept **in the unit**
(its link masks, the same way the original editor does it), so links made elsewhere show up too; an old `links.json`
is moved into the unit once. API: `get_links`, `link_channels`.

**Unit features** (protocol verified on a real 4x4 Mini, see `MECHANICS.md`):
* Presets are slots 1–30 as on the unit; empty slots are shown empty and can't be recalled.
* *EQ on/off* (the power switch in the Filters heading or the graph's right-click menu) bypasses all 7 bands of an output; right-click also offers
  *Reset all bands* (40 Hz … 10 kHz, Q 1.7). Q snaps to the unit's own Q steps; shelf, low-pass and high-pass go up to Q 3.0.
* *Copy to* on the Channel page uses the unit's own channel copy.
* Connection pop-up: unit version, **unlock** a password-locked unit (the password is reused on reconnect for this
  session), **lock with a password** and **factory reset** (both ask twice). API: `set_eq_bypass`, `copy_channel`,
  `unlock_unit`, `set_unit_password`, `factory_reset`.

**Library (part presets):** the *Library* button at the top right of the editor keeps presets for one part of a
channel, so you can change e.g. only the delay or only the limiter and keep everything else: **EQ**, **Crossover**,
**Output** (EQ + crossover + level + polarity), **Dynamics** (compressor/limiter), **Gate** (inputs) and **Delay** (all
four outputs). It shows the kinds that fit the page you are on. *Apply* loads one onto the selected channel (tick
*Also apply to* for more channels; linked channels follow); *Save* stores the current settings under a name; × deletes
your own ones. Built-in starting points: flat EQ, open / 80 Hz / 120 Hz high-pass, 80 Hz and 30–100 Hz sub low-pass,
limiter at 0 dB and −6 dB, gentle 2:1 and speech 3:1 compressors, noise and mic gates, all delays zero. They are kept
in `library.json` in the data folder; Undo reverts an apply. Sessions can also be loaded in part: **parts…** next to a
saved session loads only the ticked parts (EQ, crossover, dynamics, gate, delay, levels, polarity, routing, names).

**Typing values:** every number field accepts a comma or a point as the decimal mark (`2,5` = `2.5`), and units are
ignored (`3,4 m`). Click the value of a slider (Dynamics, Gate) to type it: `-12,5`, ratio `4` or `4:1` or `inf`,
release `1,2 s` (= 1200 ms); Enter applies, Esc cancels.

Keys: Ctrl+Z / Ctrl+Y undo/redo, Delete flattens the selected band, Esc closes a pop-up (or lets go of a fader).
Faders: Shift = fine, double-click = 0 dB, wheel = ±0.5 dB. After a fader is clicked or dragged it keeps the
keyboard (a ring shows it): ↑/↓ = ±0.5 dB, Shift+↑/↓ = ±0.1 dB, Page Up/Down = ±3 dB.

**Web access:** with a token, the addresses shown in the app carry it (`?token=…`); a plain address makes the page ask
for it once (it is remembered in that browser). The token in the address is removed from the address bar after it is
read. **HTTPS** (Settings, or `--https`): the app makes a self-signed certificate for its names and addresses
(`tls-cert.pem` / `tls-key.pem` in the data folder, renewed when it gets a new address or runs out: about two years). Browsers warn once about a
self-signed certificate: choose *Advanced → continue*. MCP clients then need `https://…/mcp` and must accept the
certificate.
**Changing the token:** *Web & API → Access token* in the web page (on a phone: in the box behind the connection dot),
or *Settings* in the desktop window. At least 8 characters, no spaces or accents; *Suggest a random one* makes one. The
old token stops working at once, this browser takes over the new one, everything else has to be given it. With
`--token` or the Raspberry Pi service, a token set in the web page is kept in `web-token.json` in the data folder and
counts until the start token is changed; `sudo opentracksdsp-update --reset-token` replaces a forgotten one.
**Protection against other web sites:** in a browser, only this program's own page may use the API. Changes sent by
another site open in the same browser are refused (403), and without a token the API answers only to IP addresses,
`localhost`, `.local` names and names without a dot, so a borrowed domain that points at the controller
(DNS rebinding) gets nowhere. Scripts and AI agents are not browsers and are not affected. To use another name
(e.g. `dsp.home.lan`), set a token.

## Level meters

The unit is asked for its levels with command `0x40` (as the original editor did, every 300 ms; we ask every
100 ms and back off to 300 ms if it stops answering). Set commands always go first, and a missed meter reply never
drops the link. Readings are on the original editor's meter scale (its LED ladder −40…+10, the top LED +11 = clip).
`GET /api/levels` and the MCP tool `get_levels` give the same numbers.

## Calibrate room (guided set-up and measurement)

New room or new speakers? Click **Calibrate room** in the top bar (desktop and web). The wizard walks through eight
steps and ends with a new preset:

1. **Speakers** – pick the layout: 2.0, 2.1, 2.2, **2.1 + kick** (stereo, a kick bass and a sub, each on its own
   frequency band), 1.1 (mono + sub), 2-way active (woofer + tweeter), 4.0, or "as it is now". It shows which output
   feeds which speaker and sets names, routing and safe starting crossovers (Linkwitz-Riley 24 dB: 80 Hz for subs,
   80/160 Hz with a kick bass, 2 kHz for 2-way). You don't choose the crossover here – step 3 finds it from
   measurements (tick *I already know my crossover frequency* to set it now instead). "Start fresh" flattens old EQ,
   level and delay. A session *before calibration* is saved first (under *Save*), so you can always go back.
2. **Prepare** – checks REW, explains the microphone set-up and lets you play pink noise through each speaker to set
   the volume (about 75 dB at the mic).
3. **Crossover** – measure first, then decide: each speaker is measured alone with its crossover opened up and its EQ
   off (a protective high-pass stays on). *Show and suggest* draws the measurements, shows where each one fades out
   and suggests the crossover in the middle of where neighbours overlap (it warns about gaps). Move the slider if you
   like – the dashed line on the graph follows – and *Apply*. Layouts without a crossover skip this step.
4. **Measure** – with the crossover now set, one speaker at a time; the others are muted and the EQ is bypassed while it plays.
   With REW Pro the wizard starts the sweep itself. With **free REW** (its API cannot start a sweep) the wizard holds
   the outputs ready, you press *Measure → Start* in REW, and it picks up the new measurement by itself.
5. **Correct** – REW works out up to 7 filters per output within this unit's limits and they are loaded.
6. **Balance** – levels are matched (louder speakers turned down, never up; subs can get a few dB extra) and the
   polarity is checked at each crossover (mains + kick, kick + sub, mains + sub, or woofer + tweeter).
7. **Check** – measure again with the EQ on.
8. **Save** – stores everything as a preset on the unit (free slot suggested) and as a session on this computer.

You can close the wizard at any time; outputs held for a measurement are always released.
Agents get the same flow as tools: `calibration_setups`, `calibration_setup`, `calibration_status`,
`calibration_noise`, `calibration_listen`, `calibration_take`, `calibration_wait_measurement`,
`calibration_stop_waiting`, `calibration_release`, `calibration_measure_open`, `calibration_find_crossovers`,
`calibration_set_crossovers`, `calibration_polarity`, `calibration_balance`, `calibration_save`.

## Room and speaker correction with REW

Two ways, both from the **REW…** button under the EQ graph (desktop and web):

* **Automatic** – needs REW running with its API switched on (REW: *Preferences → API → Start server*, port 4735).
  Starting a sweep through the API needs **REW Pro**; with free REW, press Measure in REW yourself (the calibration
  wizard handles this for you). Reading measurements and calculating filters work in free REW.
  *Measure Out N* plays REW's sweep through that output alone, with its EQ bypassed, then restores everything.
  *Calculate in REW and apply* lets REW's own "Match target" work out up to 7 filters within this unit's limits
  (flat target, ±12 dB, your max boost and Q, the output's passband) and loads them; a session is saved first and
  Undo works. *Use REW's own filters* takes filters you set by hand in REW's EQ window. The measurement is drawn on the
  EQ graph (grey) together with the response predicted for the current EQ (white), which follows as you drag bands.
* **Manual** – measure and match in REW yourself, *Export filter settings as text*, paste it into the Manual tab.

The full step-by-step guide (microphone, levels, safety, both ways) is in **`MEASURING.md`**.
`--rew HOST:PORT` points at a REW on another address (REW's API normally only answers on the same computer).
Measured curves are kept in `rew_curves.json` in the data folder.

## For AI agents

* MCP over HTTP: `POST http://<host>:8080/mcp` (JSON-RPC; `https://<host>/mcp` on a Raspberry Pi). With a token, send `Authorization: Bearer SECRET`.
* MCP over stdio: run `opentracksdsp --mcp-stdio --no-web`.
* Tools: describe_device, get_status, get_levels, get_links, link_channels, get_state, set_channel, set_peq_band, reset_peq, set_crossover,
  set_compressor, set_gate, apply_rew_filters, get_predicted_response, presets, sessions (save_snapshot, load_snapshot,
  load_snapshot_parts, list_snapshots, delete_snapshot), the library (library_list, library_save, library_apply,
  library_delete), read/push, test_tone, set_connection,
  and for REW: rew_status, rew_set_address, rew_measure, rew_get_response, rew_auto_eq, rew_apply_filters,
  rew_show_measurement, rew_clear_curve, rew_cancel, and the calibration_* tools above.
* REW workflow (API on): `rew_status` → `save_snapshot` → `rew_measure` (per output, EQ off) → `rew_auto_eq` →
  `rew_measure` with `eq_off: false` to check → `get_levels`. Without the API: the person exports REW's filters as
  text and the agent calls `apply_rew_filters`.

## REST

`GET /api/view`, `GET|PUT /api/state` (PUT sends only what changed), `POST /api/set {pointer, value}`,
`POST /api/patch {set: [{pointer, value}, …]}` (several settings at once onto the current state; the web page uses it,
so it never overwrites changes made meanwhile elsewhere), `GET /api/net` (port, network access, LAN address),
`POST /api/tool/<name>`, `GET /api/response/<1..4>`, `GET /api/status`, `GET /api/levels`,
`GET /api/rew` (REW job state), `GET /api/rew/curves` (measured curves for the graph).

## Reliability

One command in flight, waiting for the unit's reply; repeated slider moves replace queued ones;
each command is retried 3× (400 ms); a quiet link is checked every 3 s; on loss the program
reconnects by itself, reads the unit back and re-sends changes the unit had not confirmed.

How the protocol was worked out, and what is still estimated: see `MECHANICS.md`. The EQ band byte order
(gain before frequency), the test-tone codes and the fact that mute is not stored in the unit were corrected after
comparing with an independent, hardware-tested write-up of the same protocol (GitHub: GlassOnTin/opendsp-4x4,
a different project with a similar name).
