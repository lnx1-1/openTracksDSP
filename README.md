# openTracksDSP 4×4

**An open controller for the t.racks DSP 4x4 Mini** (USB 0168:0821): a desktop app, a web interface for phone,
tablet and laptop, a REST API and MCP tools for AI agents, and a guided room calibration with REW.
It runs on Windows and Linux, and headless on a Raspberry Pi Zero 2 W fixed to the DSP, so the unit can be
controlled over the network without a laptop on the rack.

> An independent project, not made by or affiliated with Thomann or t.racks. "t.racks" is a trademark of its owner.
> The protocol was worked out from the unit's behaviour (see [MECHANICS.md](MECHANICS.md)). Use at your own risk,
> and keep the volume down while you try things.

![Output EQ with crossover, the console with routing and meters](docs/screenshots/out1.png)

## What it does

* **EQ on a graph**: drag the bands, the crossover and the level; the sum of all ways and the other outputs are drawn
  along. Values can be typed (comma or point) or nudged with the arrow keys.
* **Crossover, limiter/compressor, gate, delay, polarity, routing, linking** – every setting the unit has, on one screen.
* **Live page** for the show: big faders, mute/solo and meters; on a phone it is the first page.
* **Time alignment** from speaker distances.
* **Sessions** (everything, including measurements) and a **library** of parts (an EQ, a limiter, delays) to reuse on any output.
* **Undo/redo and A/B compare**; changes are sent at once, read back and repeated if the unit missed them.
* **Room calibration wizard with REW**: measure each speaker, see where the ways overlap and pick the crossover, auto-EQ
  towards a target, level balance, sub/main polarity, store to the unit.
* **Web access** with an optional token and HTTPS; **REST API** and **MCP** (HTTP and stdio) for scripts and AI agents.

| | |
|---|---|
| ![Calibration wizard: crossover from measurements](docs/screenshots/calibrate-xo-sample.png) | ![Live page](docs/screenshots/live.png) |
| Calibration: the measured speakers, where they overlap, the crossover to apply | Live: faders, mute/solo, meters |
| ![Delay page](docs/screenshots/out1-delay.png) | ![Limiter and compressor](docs/screenshots/out1-dyn.png) |
| Delay: who plays when, alignment from distances | Dynamics: limiter/compressor curve |
| ![Library of parts](docs/screenshots/out1-library.png) | ![Web interface](docs/screenshots/web-out1.png) |
| Library: save and reuse an EQ, a limiter, delays | The same in a browser |

<p>
<img src="docs/screenshots/web-phone-out1.png" width="200" alt="Phone: live page">
<img src="docs/screenshots/web-phone-setup.png" width="200" alt="Phone: EQ">
</p>

## Windows (or a Linux desktop)

1. Install Rust (<https://rustup.rs>), then in this folder: `cargo build --release`.
2. Connect the DSP by USB and start `target/release/opentracksdsp.exe`. It finds the unit by itself and also serves the
   web interface on <http://127.0.0.1:8080/>.
3. To reach it from a phone: *Settings (⚙) → Access: Whole network → Apply*, and on Windows *Allow through firewall…*.

No unit at hand? `opentracksdsp --link demo` simulates one. All options: `opentracksdsp --help` and the
[manual](MANUAL.md).

## Raspberry Pi Zero 2 W (headless, on the DSP)

The Pi sits at the DSP, talks to it over USB and serves the web interface on the network. It starts by itself
when the Pi gets power. Nothing on the Pi needs a screen: everything below is done over SSH.

**What you need**: a Raspberry Pi Zero 2 W (or WH), a microSD card (8 GB or more), the official 5 V / 2.5 A power
supply, and a USB OTG adapter (micro-USB plug → USB-A socket) for the DSP's normal USB cable. Use the Pi's port marked
**USB**, not the one marked PWR.

**The system: Raspberry Pi OS Lite (64-bit)**. It is the official system for the board, without a desktop
(about 100 MB of RAM in use, of 512 MB). It brings SSH, Wi-Fi set-up and `<name>.local` addresses (mDNS), and gets
security updates. The program itself is a single static file of about 3 MB, so it doesn't depend on the system's libraries.
The 32-bit Pi OS Lite works as well (use the `armv7` archive), but 64-bit is the better choice for the Zero 2 W.

### 1 · Prepare the SD card

In **Raspberry Pi Imager**: *Raspberry Pi Zero 2 W* → *Raspberry Pi OS (other)* → *Raspberry Pi OS Lite (64-bit)*.
In the settings, set the hostname `opentracksdsp`, a user name and password, your Wi-Fi (the Zero 2 W has 2.4 GHz only)
and your country, and turn on **SSH**. Write the card, put it in the Pi, and power the Pi.

### 2 · Install

Copy the release archive to the Pi and run the installer (from Windows: PowerShell; `pi` is the user name you chose):

```powershell
scp opentracksdsp-linux-aarch64.tar.gz pi@opentracksdsp.local:
```

```powershell
ssh pi@opentracksdsp.local
```

On the Pi:

```sh
tar xzf opentracksdsp-linux-aarch64.tar.gz
sudo ./opentracksdsp-*/install.sh
```

Once the project has releases on GitHub, the Pi can fetch them itself:
`sudo ./install.sh --download --repo OWNER/NAME` (only `install.sh` is needed for that).

The installer:

* puts the program in `/usr/local/bin`, with a system user `opentracksdsp` and a udev rule so that user may open the DSP;
* sets up a **systemd service**, started at every boot and restarted if it stops; data lives in `/var/lib/opentracksdsp`;
* makes a **random access token** (the page asks for it once and remembers it) and listens on port 8080;
* checks that the program answers, then prints the address to open, e.g. `http://opentracksdsp.local:8080/?token=…`.

Options: `--port 8081`, `--https` (self-signed certificate), `--token TEXT`, `--no-token` (anyone on the network may
control the unit; only on a network you trust).

### 3 · Update, go back, remove

| | |
|---|---|
| `sudo opentracksdsp-update opentracksdsp-linux-aarch64.tar.gz` | update from an archive you copied over |
| `sudo opentracksdsp-update` | update to the newest GitHub release (after `--repo` was given once) |
| `sudo opentracksdsp-update --rollback` | go back to the version before the last update |
| `sudo /usr/local/lib/opentracksdsp/install.sh --uninstall` | remove it; add `--purge` to delete sessions and settings too |

An update keeps the token, the port and all sessions. If the new version does not answer within 45 s, the
installer puts the old one back by itself.

Everyday commands: `systemctl status opentracksdsp`, `journalctl -u opentracksdsp -f` (log),
`sudo nano /etc/default/opentracksdsp` (token, port, more options), then `sudo systemctl restart opentracksdsp`.

**Slow to answer over Wi-Fi?** Pi OS turns on Wi-Fi power saving, which makes a headless Pi react late. Turn it off
for the Wi-Fi connection (its name: `nmcli -t -f NAME connection show`):
`sudo nmcli connection modify "<name>" wifi.powersave 2`, then reboot.

The program writes to the SD card only when something changed, and replaces files in one step, so pulling the
power doesn't leave a half-written file.

### Other boards

| Board | Fit |
|---|---|
| **Raspberry Pi Zero 2 W** | Recommended: small, ~1 W, plenty fast (the program needs about 20 MB of RAM). |
| Raspberry Pi 3 / 4 / 5 | Works the same (aarch64 archive); full-size USB ports, no adapter. |
| Compute Module 4 / 5 | For a built-in solution: eMMC instead of an SD card. |
| Original Pi Zero / Pi 1 (ARMv6) | Not supported. |
| Any other Linux with systemd | x86_64 / aarch64 / armv7 archives; the same installer. |

## Building the Linux archives

On Linux or in WSL on Windows (once):

```sh
curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
rustup target add aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf x86_64-unknown-linux-musl
mkdir -p ~/zig && curl -sSfL https://ziglang.org/download/0.13.0/zig-linux-x86_64-0.13.0.tar.xz | tar -xJ -C ~/zig --strip-components=1
cargo install cargo-zigbuild --locked
```

Then `packaging/build-linux.sh` (or `packaging/build-linux.sh aarch64`) builds static binaries without the desktop
window and writes `dist/opentracksdsp-linux-<arch>.tar.gz`. Those archives are what a GitHub release should carry,
with exactly these names, so `--download` finds them.

## Documentation

* [MANUAL.md](MANUAL.md) – every page, key and option; web access, REST, MCP tools.
* [MEASURING.md](MEASURING.md) – measuring and calibrating with REW, step by step.
* [MECHANICS.md](MECHANICS.md) – how the unit's protocol works, and what was verified on hardware.
* [DESIGN.md](DESIGN.md) – the interface concept.

## Tested

* On the t.racks DSP 4x4 Mini (firmware "4x4MINI V010") under Windows: every setting, read-back, presets, linking,
  reconnects, and the calibration wizard with REW 5.40.
* Linux: the installer (install, token, update, automatic rollback, uninstall) under systemd in WSL (Ubuntu 24.04);
  the ARM builds start and serve the page under qemu. Not yet on a real Pi with the unit connected.
