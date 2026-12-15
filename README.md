# Flydigi BS2 Pro Control for Linux

[![CI](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/actions/workflows/ci.yml/badge.svg)](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/ddoblejotadev/flydigi-bs2pro-linux)](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/ddoblejotadev/flydigi-bs2pro-linux/total)](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases)
[![License: MIT](https://img.shields.io/github/license/ddoblejotadev/flydigi-bs2pro-linux)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Linux%20x86_64-lightgrey)]()

A native control panel for the **Flydigi BS2 Pro** cooler on Linux: live RPM gauge and temperature sensors, host-side AUTO curves (Quiet / Performance / Custom), the four manual gears, standby control, and the side-strip RGB lighting — presets, a color-sequence editor, and separate strip power — all driven by a built-in Rust daemon that owns the hardware.

![BS2 Pro dashboard](docs/screenshot.png)

**Highlights**

- 🎛️ **Real cooling control** — AUTO follows your CPU temperature with Quiet, Performance, or your own 8-point curve; manual gears are separate stored levels, and unavailable levels are disabled when your power supply caps them.
- 🌈 **That actually animates** — eight RGB presets (Static, Breathing, Wave, Rainbow, Flash, Streaming, Multi-color, Rotation) apply on tap over USB, with a live-preview editor for color sequences, per-preset speed and naming. Changing lights never knocks the fan out of AUTO.
- 🪶 **Lightweight resident daemon** — the Rust daemon idles at ~2 MB of RAM and only talks to the GUI over a local Unix socket. Event-driven, no polling loops burning CPU.
- 🧳 **Portable install** — a single AppImage (GUI + daemon + Qt runtime) or the guided `flydigi-installer`, which verifies checksums, swaps versions atomically, keeps the previous one for rollback, and offers the one-time device-permission rule.

| Preset editor | Compact window |
| --- | --- |
| ![Preset editor](docs/screenshot-editor.png) | ![Compact layout](docs/screenshot-compact.png) |

The layout adapts from wide three-column dashboards to compact windows without scrolling or tiny fonts.

## Install

### Recommended: the installer (install + update in one)

```sh
mkdir -p ~/.local/bin && curl --fail --location --output ~/.local/bin/flydigi-installer https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/latest/download/flydigi-installer && chmod +x ~/.local/bin/flydigi-installer && ~/.local/bin/flydigi-installer
```

The installer shows the installed and latest versions with release notes, downloads the AppImage, **verifies its SHA256SUMS**, and only then replaces the current version atomically — the previous version stays available for rollback. Your configuration in `~/.config/flydigi-bs2pro-linux/` is never touched. After installing, it asks once whether to install the device permission rule (the only step that uses `sudo`, only after you confirm). To update later, just run `flydigi-installer` again — or use the flags: `--check`, `--install [--yes] [--udev]`, `--udev`, `--rollback`.

### Manual AppImage — any Linux distribution

1. Download the latest `flydigi-bs2pro-linux-*-x86_64.AppImage` from [Releases](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases).
2. Make it executable: `chmod +x flydigi-bs2pro-linux-*.AppImage`
3. Allow your user to access the cooler (one time only):

   ```sh
   curl -fsSL -o /tmp/70-flydigi-bs2pro-linux.rules https://raw.githubusercontent.com/ddoblejotadev/flydigi-bs2pro-linux/main/packaging/70-flydigi-bs2pro-linux.rules && sudo install -m644 /tmp/70-flydigi-bs2pro-linux.rules /etc/udev/rules.d/70-flydigi-bs2pro-linux.rules && sudo udevadm control --reload-rules
   ```

   Then replug the cooler if it was already connected.
4. Double-click the AppImage (or run it from a terminal). No terminal required, and no separate daemon to install — the AppImage carries the GUI, the daemon, and the Qt/QML runtime. On minimal systems you may need `libfuse2` installed for AppImages.

### Debian, Ubuntu, Linux Mint and derivatives

```sh
sudo apt install ./flydigi-bs2pro-linux_*_amd64.deb
```

Download the `.deb` from [Releases](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases). It installs the GUI, daemon, desktop entry, icon, and the session-scoped udev rule. Launch **Flydigi BS2 Pro Control** from your application menu.

### Arch Linux

A local `PKGBUILD` lives in `packaging/arch/` (validated with `makepkg`; publication to the AUR is pending the maintainer's AUR account key):

```sh
cd packaging/arch && makepkg -si
```

### Build from source

Needs Linux, Qt 6.5+ (`Core`, `Gui`, `Qml`, `Quick`, `Network`, `Widgets`, `Test`), Rust 1.75+, and CMake 3.21+.

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON
cmake --build build -j"$(nproc)"
ctest --test-dir build --output-on-failure
cargo test --manifest-path daemon/Cargo.toml --locked
cmake --install build --prefix "$HOME/.local"
```

## Features

### Cooling

- **AUTO (Smart Speed)** drives the fan from the CPU Package temperature reported by hwmon, using one of three curves — **Quiet** (later, lower, quieter), **Performance** (earlier, fuller), or **Custom** (your own 8-point curve, 30–100 °C, supply-aware). The v2 curves are tuned to balance around 45 °C (Performance) / 50 °C (Quiet) under light load instead of the previous ~52 °C. Saved Quiet/Performance curves from earlier builds are regenerated on load; Custom curves are preserved. The bundled curves are community-tuned (`community-thrm-provisional-v2`) to balance cooler than stock. The official Space Station tables (selected per supply mode) were extracted via REA and are documented in `odd/tasks/official-cooling-modes.md`; the bundled presets intentionally do not mirror them mode-for-mode.
- **Manual gears** are the cooler's four stored gears with three fixed levels each:

  | Gear | Levels (RPM) |
  | --- | --- |
  | Quiet | 1300 · 1700 · 1900 |
  | Standard | 2100 · 2400 · 2700 |
  | Strong | 2800 · 3000 · 3300 |
  | Overclock | 3500 · 3700 · 4000 |

- Levels above your supply limit (e.g. 2700 RPM on a laptop USB supply) are shown disabled instead of being sent.
- Selecting a curve preset while in Manual resumes AUTO. Mode changes apply only after daemon readback confirms them.
- **Standby** (Off / Instant / Delayed) sets the cooler's own sleep behavior. The daemon's wake keepalive echoes the reported mode instead of clobbering it; while the cooler sleeps, AUTO pauses and resumes on wake. *Off* is recommended while the daemon runs.

### Lighting

- **Strip power** (the RGB on/off pill) is confirmed by the device (`0x46` write + `0x45` readback). Before any lighting write the daemon snapshots the cooling mode and verifies it afterwards, restoring it if the firmware flipped it — lighting changes preserve your fan mode.
- **Eight presets apply on tap** — no Send button, no confirmation. The first tap powers the strip on, then uploads the effect. Frame colors are ported from the official service conversion, so what the card previews is what the strip shows. Verified animating on real BS2 Pro hardware over USB.
- **Preset editor**: live animated preview, editable color sequence (add / remove / reorder chips, HSV sliders plus quick swatches), per-preset speed, optional custom name shown as the card badge, and one-tap reset to the official default. Your edits persist per preset across restarts, as do the selected preset and speed.
- The daemon coordinates rapid preset changes so a busy firmware doesn't drop updates, and a refused upload (device busy, cooling confirmed intact) never costs you AUTO.
- Honest limits: effect uploads run over USB or Bluetooth (both ACK-confirmed with cooling preservation; the Bluetooth framing mirrors the proven generic BT framing), and they have no pattern readback — the cooler cannot be asked which effect is playing.

### Resident behavior

Closing the window (or pressing Escape) hides it to the tray; the tray menu offers **Show Space Station** and **Quit**. Without a tray host, closing minimizes instead. The daemon keeps running independently while the GUI is hidden.

### Optional: connect prompt

`packaging/connect/` ships an event-driven udev trigger: plugging in (or connecting over Bluetooth) can pop a one-time “Launch app?” notification that starts the daemon and GUI on confirmation. Nothing polls while idle. Install it with `sudo packaging/connect/install.sh`.

## Architecture

```mermaid
flowchart LR
    GUI["GUI · Qt 6 / QML"] <-->|"newline JSON<br/>Unix socket"| DAEMON["Daemon · Rust"]
    DAEMON --> HID["HID · USB / Bluetooth<br/>/dev/hidraw*"]
```

- **GUI** (`flydigi-bs2pro-linux`) — resident QML dashboard. It only speaks `QLocalSocket`: no shell commands, no HID access, no elevated privileges.
- **Daemon** (`flydigi-bs2pro-linux-daemon`) — owns all hardware access behind a single serialized owner thread, so cooling and lighting writes can never interleave on the wire. It listens on `/run/user/$UID/flydigi-bs2pro-linux.sock` with owner-only permissions.
- **No external daemon required** — the daemon is built and shipped with every package.

## Hardware verification

Observed with a real BS2 Pro (owner-tested): notebook USB supply caps at 2700 RPM; fast-charger/Bluetooth allows up to 4000 RPM; strip on/off cycles preserve AUTO with readback after each toggle; RGB presets animate visibly over USB and preserve the fan mode; full power-cycles reconnect and restore AUTO, curve, and lighting state. A reusable check lives at `tests/hardware_acceptance.py --confirm-hardware` (it changes cooler state — run it with exactly one daemon). Exact vendor curve values from the Windows app are not claimed as verified, and tachometer readings can briefly overshoot the target while settling. BS3 and BS3 Pro are recognized during device discovery but remain unverified: no owner hardware has been tested, so cooling and lighting behavior on those models is not claimed.

## Performance & security

Locally measured on the development machine: the daemon idles at ~2 MB PSS with negligible CPU (one tick per second). The GUI is a Qt/QML desktop baseline (~100 MB PSS in a Wayland session, ~50 MB offscreen; ~0 % CPU idle). The GUI talks only to the daemon socket; the daemon is the security boundary for the device. Device access is granted through the session-scoped `uaccess` udev rule — no world-writable device nodes, no system services installed by the AppImage or installer. All release artifacts ship with `SHA256SUMS` and, since 0.1.33, minisign signatures (`.minisig` next to each asset) made with the key kept in GitHub secrets. Verify any asset against the public key in `minisign.pub` at the repo root, e.g. `minisign -V -p minisign.pub -m <asset>`.

## Troubleshooting

**“NO DAEMON” in the GUI** — check the daemon and socket, then start it manually if needed:

```sh
pgrep -a flydigi-bs2pro-linux-daemon
ls -l /run/user/$UID/flydigi-bs2pro-linux.sock
flydigi-bs2pro-linux-daemon
```

**The cooler is not found** — confirm the device enumerates and the permission rule is installed (see Install), then replug it:

```sh
lsusb | grep -i 37d7
cat /etc/udev/rules.d/70-flydigi-bs2pro-linux.rules
```

**The AppImage does not start** — ensure it is executable (`chmod +x`), install `libfuse2` on minimal systems, or run it extracted: `./flydigi-bs2pro-linux-*.AppImage --appimage-extract-and-run`. RGB presets are experimental: uploads work over USB and Bluetooth (ACK-confirmed), with no pattern readback.

**A control appears inactive** — the UI waits for daemon readback; a socket write alone is never treated as confirmation. If the daemon reports *“operation outcome unknown; cooling recovery required”*, do not repeat the timed-out command: a later status request attempts owner-serialized recovery, and selecting AUTO recovers directly. If recovery fails, stop using the controls and check the daemon log.

**Reporting a problem** — include the app/daemon version, distribution, desktop/compositor, exact steps, daemon logs, and whether the hardware was connected. Open an issue on the [GitHub issue tracker](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/issues).

## Development

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON
cmake --build build -j"$(nproc)" && ctest --test-dir build --output-on-failure
cargo test --manifest-path daemon/Cargo.toml --locked
```

Release artifacts (AppImage, `.deb`, installer, `SHA256SUMS`) are built by the `Release artifacts` workflow when a `v<version>` tag is pushed, or manually via *workflow_dispatch* with a version.

## License

MIT — see [LICENSE](LICENSE).

## Credits

Reverse-engineering evidence and workflow were provided by the [Reverse Engineering Assistant (REA) repository](https://github.com/doblejota/rea).
