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

3. Double-click the AppImage to launch it. The application does not require a terminal.
4. The built-in daemon handles hardware access automatically.

The AppImage contains the GUI, the built-in daemon, and the Qt/QML runtime. No external daemon dependency.

To install or update interactively, download `flydigi-installer` from the same release and run this **single line**:

```sh
mkdir -p ~/.local/bin && curl --fail --location --output ~/.local/bin/flydigi-installer https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/latest/download/flydigi-installer && chmod +x ~/.local/bin/flydigi-installer && ~/.local/bin/flydigi-installer
```

This command downloads an executable installer, not a shell script. The installer shows the installed/latest version and release notes, verifies `SHA256SUMS` before replacing the AppImage, asks for confirmation, and keeps the previous version for rollback. It does not use `sudo` or control the cooler daemon. If you prefer a graphical download, download `flydigi-installer` from the release page, mark it executable, and open it from a terminal.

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

- Side-strip ON/OFF has daemon ACK and `0x45` power readback, but a USB hardware test showed it can change the cooling mode and temporarily drop target RPM to zero. **Do not use the lighting switch until this coupling is fixed and retested.**
- The GUI shows eight recovered symbolic effects in a separate selector. It stays disabled unless connected to a daemon advertising `experimental_rgb_effects` **and Auto cooling is off**; opening the app, refreshing status, changing the selection, or canceling the warning never uploads an effect. Each press of **Send effect…** opens a new confirmation explaining flash replacement, possible 0 RPM and absent effect readback. Only **Send once** dispatches the request, and the backend rechecks the connection and capability at send time. The strip switch remains separate. A successful ACK does not prove the displayed effect or safe transient cooling.
- Experimental renderer effects can be sent only when the daemon is started with `flydigi-bs2pro-linux-daemon --experimental-rgb-effects` and the IPC request also contains `"experimental":true`. The candidate upload uses the original cooler SDK's 32-byte USB report with a leading zero; Bluetooth effect uploads are rejected before opening HID because their Linux framing remains unverified. This does not establish a visible BS2 Pro effect. The request uses `set_lighting`, `lighting.mode.mode: "effect"`, and a recovered symbolic effect name such as `Rainbow`; brightness 50, speed 500, six LEDs, and white are fixed defaults. No numeric firmware preset IDs are used. `Off` remains the existing strip-off route and is not an effect upload. Status advertises the startup capability as `experimental_rgb_effects` (false by default).
- Example IPC request: `{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Rainbow"},"experimental":true}`. This is an **unverified Linux endpoint hypothesis**, not proven BS2 Pro/Windows-service parity. While host Auto is active, the daemon rejects an effect **before any HID write** and preserves Auto; the GUI disables the selector and send button with an explanation. The daemon otherwise requires a BS2 Pro model match, owner-serializes writes, and checks positive fixed cooling RPM before and after. These snapshots cannot rule out transient 0 RPM. Every command requires a positive ACK; ACK is not pattern readback, and effects have no readback.
- Effect calls have a 10-second client deadline; the owner starts one only with at least 8 seconds remaining, otherwise it rejects before sending. That reserves time for the bounded per-report ACK waits and pre/post status reads. The owner cannot cancel an in-flight HID operation if the OS/driver exceeds those assumptions, so an unusually stalled write could still outlive the client deadline; treat the result as unknown and never replay it.
- A user-led BS2 Pro trial **did not visibly change the selected RGB effect and switched Auto to Manual**. This is a failed physical test, not verified support. The Auto rejection above prevents that mode loss on a new request, but it does **not** make effects work or prove transient cooling safety in Manual. The updated USB framing has not been tried on hardware. Do not repeat physical effect writes without a bounded, transient-capable cooling measurement and separate authorization. The final `0x43` command may persist/replace saved lighting in flash; no automatic retry occurs after uncertain results. Publishing source branches is not a tested device release or an installation.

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

The GUI uses `QLocalSocket` only, does not execute shell commands, spawn processes, write HID devices, or request elevated privileges. Socket ownership and access permissions remain the daemon's security boundary. The built-in daemon runs with minimal privileges and uses `hidraw` character devices directly; packages do not install services, modify udev rules, or broaden device permissions.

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