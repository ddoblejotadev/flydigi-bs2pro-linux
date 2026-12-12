# Flydigi BS2 Pro Control for Linux

[![CI](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/actions/workflows/ci.yml/badge.svg)](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/actions/workflows/ci.yml)
[![GitHub stars](https://img.shields.io/github/stars/ddoblejotadev/flydigi-bs2pro-linux?style=social)](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/stargazers)
[![License](https://img.shields.io/github/license/ddoblejotadev/flydigi-bs2pro-linux)](LICENSE)

A native Qt 6/QML control panel for the Flydigi BS2 Pro cooler on Linux. It provides a resident desktop dashboard, official cooling gears, Smart Speed/AUTO, a bounded custom curve editor, and the lighting controls supported by the **built-in Linux daemon**.

![Flydigi BS2 Pro dashboard](docs/screenshot.png)

> **Architecture:** This project includes a **built-in daemon** that owns hardware access (HID/Bluetooth) and communicates with the GUI through a Unix socket. No external daemon dependency is required.

## Quick install

### AppImage — any Linux distribution

1. Download the latest `flydigi-bs2pro-linux-*-x86_64.AppImage` from [Releases](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases).
2. Mark it executable in your file manager, or run:

   ```sh
   chmod +x flydigi-bs2pro-linux-*.AppImage
   ```

3. Allow your user to access the cooler (one time only). The installer below offers this automatically; for a direct download, run:

   ```sh
   curl -fsSL -o /tmp/70-flydigi-bs2pro-linux.rules https://raw.githubusercontent.com/ddoblejotadev/flydigi-bs2pro-linux/main/packaging/70-flydigi-bs2pro-linux.rules && sudo install -m644 /tmp/70-flydigi-bs2pro-linux.rules /etc/udev/rules.d/70-flydigi-bs2pro-linux.rules && sudo udevadm control --reload-rules
   ```

   Then replug the cooler if it was already connected.
4. Double-click the AppImage to launch it. The application does not require a terminal. The built-in daemon handles hardware access automatically.

The AppImage contains the GUI, the built-in daemon, and the Qt/QML runtime. No external daemon dependency.

To install or update interactively, download `flydigi-installer` from the same release and run this **single line**:

```sh
mkdir -p ~/.local/bin && curl --fail --location --output ~/.local/bin/flydigi-installer https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/latest/download/flydigi-installer && chmod +x ~/.local/bin/flydigi-installer && ~/.local/bin/flydigi-installer
```

This command downloads an executable installer, not a shell script. The installer shows the installed/latest version and release notes, verifies `SHA256SUMS` before replacing the AppImage, asks for confirmation, and keeps the previous version for rollback. After installing, it asks once whether to install the device permission rule — the only step that uses `sudo`, and only after you confirm (or pass `--udev` to skip asking, or run `flydigi-installer --udev` later). The installer never controls the cooler daemon. If you prefer a graphical download, download `flydigi-installer` from the release page, mark it executable, and open it from a terminal.

### Debian, Ubuntu, Linux Mint, and derivatives

1. Download `flydigi-bs2pro-linux_*_amd64.deb` from [Releases](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases).
2. Open it with the graphical package installer, or run:

   ```sh
   sudo apt install ./flydigi-bs2pro-linux_*_amd64.deb
   ```

3. Open **Flydigi BS2 Pro Control** from the application menu.

The `.deb` installs the GUI, the built-in daemon, desktop entry, icon, and QML resources. No external daemon required.

### Arch Linux and Omarchy

A native Arch package definition is available at `packaging/arch/PKGBUILD`. It is validated locally with `makepkg`, but it is **not published to the AUR yet**. The package tracks the stable `v0.1.27` release tarball; unpublished branch commits are never pulled implicitly.

To build and install the package locally from a repository checkout:

```sh
cd packaging/arch
makepkg -si
```

The package installs the GUI, built-in daemon, user systemd service, wrapper, desktop entry, icon, QML resources, and session-scoped udev rule. Launching the desktop entry starts the user daemon through the wrapper. Optional persistent activation is explicit:

```sh
systemctl --user enable --now flydigi-bs2pro-linux-daemon.service
```

AppImage and `.deb` remain separate channels. Use the AppImage for the easiest local installation:

```sh
mkdir -p ~/.local/opt/flydigi-bs2pro-linux
install -m755 flydigi-bs2pro-linux-*.AppImage ~/.local/opt/flydigi-bs2pro-linux/flydigi-bs2pro-linux.AppImage
```

Then launch it from the file manager. To add it to the application menu, create `~/.local/share/applications/flydigi-bs2pro-linux.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=Flydigi BS2 Pro Control
Comment=Control a Flydigi BS2 Pro cooler
Exec=/home/YOUR_USER/.local/opt/flydigi-bs2pro-linux/flydigi-bs2pro-linux.AppImage
Icon=flydigi-bs2pro-linux
Terminal=false
Categories=System;HardwareSettings;Settings;
```

Replace `YOUR_USER`, copy `packaging/flydigi-bs2pro-linux.svg` to `~/.local/share/icons/hicolor/scalable/apps/`, and refresh the desktop database if your environment requires it. Omarchy users can then launch it from the application launcher.

### Build from source

Dependencies: Linux, Qt 6.5+ (`Core`, `Gui`, `Qml`, `Quick`, `Network`, `Widgets`, `Test`), Rust 1.75+, and CMake 3.21+.

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON
cmake --build build -j"$(nproc)"
ctest --test-dir build --output-on-failure
cmake --install build --prefix "$HOME/.local"
```

The installed executable is `flydigi-bs2pro-linux`; the daemon is built and installed as `flydigi-bs2pro-linux-daemon`; the desktop entry appears as **Flydigi BS2 Pro Control**.

## Architecture

```
┌─────────────────┐     Unix socket      ┌──────────────────┐
│   GUI (Qt/QML)  │ ◄──────────────────► │  Built-in Daemon │
└─────────────────┘  (newline JSON)      └────────┬─────────┘
                                                  │
                                    ┌─────────────┴─────────────┐
                                    ▼                           ▼
                              HID USB                        Bluetooth
                                    │                           │
                              /dev/hidraw*                    /dev/hidraw*
```

- **GUI** (`flydigi-bs2pro-linux`): Qt 6/QML resident dashboard with system tray integration.
- **Daemon** (`flydigi-bs2pro-linux-daemon`): Owns HID/Bluetooth access, exposes newline-delimited JSON over Unix socket at `/run/user/$UID/flydigi-bs2pro-linux.sock`.
- **No external daemon required** — the daemon is built and shipped with the project.

## What works

### Cooling

- Explicit AUTO/Smart Speed state from semantic daemon readback; mode changes are not accepted from `connected=true` alone.
- Manual mode and stored gears remain separate from the official Smart Speed presets; the GUI selects a validated gear level instead of a free-form RPM slider.
- Host-side AUTO uses the CPU Package hwmon sensor and is labeled `community-thrm-provisional`; this is not a claim of exact Windows curve parity.
- Official fixed gears with three speed levels:

  | Gear | RPM levels |
  | --- | --- |
  | Quiet | 1300, 1700, 1900 |
  | Standard | 2100, 2400, 2700 |
  | Strong | 2800, 3000, 3300 |
  | Overclock | 3500, 3700, 4000 |

- Supply limits disable unavailable levels instead of sending invalid requests.
- Quiet, Performance, and Custom Smart Speed presets.
- Eight-point custom curve editor with 30–100 °C temperature bounds and supply-aware RPM validation.
- In AUTO, Custom opens the editor when no local curve exists; otherwise it submits the saved points. Edit reloads the locally saved curve.
- **Save locally** stores `custom-curve.json` in Qt's application configuration directory without changing cooling. **Submit custom** sends the current draft to the daemon without saving it; submission is not confirmation.
- Local curves survive application restarts. A curve exceeding the current supply limit must be edited before it can be applied. Closing the editor discards unsaved edits.
- State changes are shown as active only after daemon confirmation.

### Lighting

- Side-strip ON/OFF (`0x46`) has daemon ACK and `0x45` power readback. A USB hardware test showed the strip command can change the device cooling mode (Auto→Manual) and temporarily drop target RPM to zero, so the daemon now snapshots the observable cooling mode (Smart, or fixed gear slot + target RPM) before the write, on the same session. Afterwards it verifies the mode; if the firmware changed it, the daemon restores the previous mode (automatic or the same gear/RPM) and verifies again before reporting success. If the mode cannot be confirmed before writing, the request is rejected **before any lighting write** and Host Auto is left untouched. This preserves the mode observable after the command; it cannot prove the absence of a brief RPM dip during the write itself. An owner-present hardware trial verified a full off/on cycle with Auto intact after each toggle.
- The GUI exposes the RGB power toggle (labeled **RGB on/off**, a pill that stays responsive under rapid presses) and eight preset cards that apply on tap (no Send button or confirmation step; moving the speed slider and releasing reapplies the current preset). Sending a preset first powers the strip on, then uploads the effect. Frame colors are ported from the service's `ConvertFrameColor`, so the device output matches the card previews (which show the lit frame with official defaults). The **Edit** button on each card opens a preset editor: live animated preview (six LEDs cycling the official frames), the editable color sequence (add/remove/reorder chips, tap a chip to recolor it), the speed slider, **Reset default** and **Apply**. Per-preset colors persist in `preset-colors.json` in the app config dir and ride along on tap-apply; with no override the daemon's per-effect defaults apply. Sequences can be named — the card badges show your name or "Default" — the editor recolors chips with its own HSV sliders (no native color dialog), and each preset saves its own speed. Rainbow/Streaming use firmware color tables and ignore the sequence, as in the official conversion. Owner trial: Rainbow animates visibly; the strip toggle itself is verified. The separate gear-lights toggle was removed: the daemon ignores the `indicators` field, so it never did anything.
- Experimental renderer effects can still be requested at daemon level with `set_lighting`, `lighting.mode.mode: "effect"`, a recovered symbolic effect name such as `Rainbow`, and `"experimental":true` in the same request. The candidate upload uses the original cooler SDK's 32-byte USB report with a leading zero; Bluetooth effect uploads are rejected before opening HID because their Linux framing remains unverified. This does not establish a visible BS2 Pro effect (owner trial: no visible change). Per-effect official defaults recovered from the service mapper (colors, brightness, proto speed 0–50; six LEDs) apply unless the request overrides `speed` (0–2550), `brightness` (0–100) or `colors`; the GUI preset section includes a speed slider (percent, right = faster). No numeric firmware preset IDs are used. `Off` remains the existing strip-off route and is not an effect upload.
- Example IPC request: `{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Rainbow"},"experimental":true}`. This is an **unverified Linux endpoint hypothesis**, not proven BS2 Pro/Windows-service parity. The daemon requires a BS2 Pro model match, owner-serializes writes, and applies the same cooling-mode snapshot/restore/verify around effects as around strip power. Every command requires a positive ACK; ACK is not pattern readback, and effects have no readback.
- Effect calls have a 10-second client deadline; the owner starts one only with at least 8 seconds remaining, otherwise it rejects before sending. That reserves time for the bounded per-report ACK waits and pre/post status reads. The owner cannot cancel an in-flight HID operation if the OS/driver exceeds those assumptions, so an unusually stalled write could still outlive the client deadline; treat the result as unknown and never replay it.
- BS2 Pro hardware trials by the owner showed: strip on/off works and preserves the cooling mode (Auto verified before/after each toggle with readback), while animated effect uploads produced **no visible change** even after the 32-byte USB framing correction and cooling preservation. The upload now also powers the strip on first (it may previously have been sent while the strip was off). A deeper REA pass over the official service conversion then found our effect header byte differed from the firmware serialization (`SerializeRgbConfig` writes `(11 − LoopTime)`, and Rotation's `LoopEnd` is fixed at 5; we sent raw `speed/10` and a color-derived variant) — the encoder now matches the firmware format byte-for-byte and a hardware retest is pending. The final `0x43` command may persist/replace saved lighting in flash; no automatic retry occurs after uncertain results. Publishing source branches is not a tested device release or an installation.
- Host Auto ticks run every second. A tick accepts any positive-RPM cooling state (the tick itself drives realtime/manual targets, so requiring fixed gear forced a Standard recovery each tick), and Auto is only declared failed after five consecutive tick failures — a single missed status window no longer switches the cooler to Manual and persists that choice. Disconnected ticks (USB drop, standby sleep) pause Auto without counting as failures, status polls report disconnected instead of error banners while recovery is pending, and clicking AUTO recovers the uncertain gate directly. Curve presets (Quiet/Performance/Custom) are selectable while Manual is active; choosing one resumes Auto. Changing the curve resets the tick controller, so the new target applies on the next tick instead of waiting for a temperature swing, and status replies carry the active preset name so its highlight stays put between polls. The provisional Quiet curve ramps later and lower than Performance at the same temperature (e.g. ~1150 vs ~1520 RPM at 43 °C, supply permitting); both reach full speed at 100 °C. These Auto curves are continuous temperature→RPM mappings, separate from the Manual stored gears (Quiet/Standard/Strong/Overclock, three fixed levels each) below them.

- **STANDBY** (Off/Instant/Delayed) sets the firmware's own sleep behavior (`0x0D`) with status readback: Off never sleeps, Instant sleeps as soon as the cooler is idle, Delayed after a firmware timeout. The daemon's wake write echoes the mode the device itself reports (keepalive without clobbering your setting), and while the cooler sleeps Auto ticks pause instead of failing; Off is still recommended while the daemon runs, since any command wakes the device.
- **Connect prompt (optional, packaging/connect/)**: a udev rule on the BS2 Pro's hidraw node (USB cable or Bluetooth — both enumerate as hidraw) runs a tiny notify script on plug/connect; it prompts "Launch app?" and on confirmation starts the daemon (user service) plus the GUI. Event-driven only — nothing polls while idle, notifications are single-flight debounced, and the prompt is skipped when the daemon already responds. Install with `sudo packaging/connect/install.sh`.

### Resident desktop behavior

- Closing the window or pressing Escape hides it when a tray host is available.
- The tray provides **Show Space Station** and **Quit** actions.
- Without a tray host, close falls back to minimizing for task-switcher recovery.
- The GUI remains independent from the daemon while hidden.

## Hardware verification

The following behavior was observed with a real BS2 Pro:

- Notebook USB supply reports a 2700 RPM limit.
- Fast-charger transition reconnects over Bluetooth with a 4000 RPM limit.
- Strong reaches 3300 RPM over Bluetooth.
- Overclock reaches 4000 RPM over Bluetooth.
- Full cooler power-cycle reconnects and restores AUTO, curve, and lighting state.
- Automated acceptance matrix passed on Bluetooth: fixed Standard → AUTO Quiet → fixed Quiet → AUTO Performance → fixed Standard, with ACK/readback and eight one-second physical samples per stage.
- The reusable hardware check is `python3 tests/hardware_acceptance.py --confirm-hardware`; it changes cooler state and must run with one daemon instance.

Exact vendor curve values from the Windows application are not claimed as verified. Tachometer readings can briefly overshoot the requested target while settling.

## Performance and security notes

A local offscreen Release measurement of the installed GUI kept the process alive for 5 seconds with approximately **123 MiB RSS** and **0.00% process CPU** during a 5-second idle sample. This is a Qt/QML desktop baseline, not a claim about every compositor or hardware setup. The GUI remains resident while hidden; its CPU/RAM usage is not artificially throttled.

The GUI uses `QLocalSocket` only, does not execute shell commands, spawn processes, write HID devices, or request elevated privileges. Socket ownership and access permissions remain the daemon's security boundary. The built-in daemon runs with minimal privileges and uses `hidraw` character devices directly; the `.deb` and the installer's confirmed optional step install only that session-scoped `uaccess` rule — no world-writable device permissions and no system services.

## Build release artifacts

The repository includes reproducible packaging entry points:

```sh
# Requires linuxdeploy, linuxdeploy-plugin-qt, and appimagetool
packaging/build-appimage.sh 0.1.27

# Requires dpkg-deb; normally run on Debian/Ubuntu or CI
packaging/build-deb.sh 0.1.27
```

Both scripts package the GUI and the built-in daemon. No external daemon dependency.

## Troubleshooting

### The GUI shows “NO DAEMON”

Check the built-in daemon process and socket:

```sh
pgrep -a flydigi-bs2pro-linux-daemon
ls -l /run/user/$UID/flydigi-bs2pro-linux.sock
```

Start the daemon manually if needed:

```sh
flydigi-bs2pro-linux-daemon
```

For a custom socket:

```sh
flydigi-bs2pro-linux --socket /path/to/daemon.sock
```

### A control appears inactive

The UI waits for daemon readback. A request written to the socket is not treated as confirmation; wait for the next status response and inspect the daemon log. If the daemon reports `operation outcome unknown; cooling recovery required before another command`, do **not** repeat the timed-out mutation. A later status request attempts owner-serialized recovery; if it fails, stop using the controls and inspect the daemon log. Startup or an Auto tick that cannot confirm a connected device disables persisted Auto; reconnecting alone does not silently re-enable it. RGB power changes require a confirmed fixed-gear cooling mode and positive RPM before and after, but this still does not prove the firmware avoided a transient zero-RPM state: **do not use the lighting switch until the coupling is fixed and physically retested**.

### Report a problem

Include the GUI version, daemon version, distribution, desktop/compositor, exact steps, daemon logs, and whether the hardware was connected. Report issues at the [GitHub issue tracker](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/issues).

## License

MIT. See [LICENSE](LICENSE).

## Credits

Reverse-engineering evidence and workflow were provided by the [Reverse Engineering Assistant (REA) repository](https://github.com/doblejota/rea).