# Changelog

## Unreleased

### Fixed

- Stop Auto from falling back to Manual on its own over USB: smart-mode status reports intermittently carry `target_rpm=0`, which the tick read as "not cooling" and answered with a Standard-gear recovery on every such report until Auto failed closed. A spinning fan in smart mode now confirms the tick; outside smart mode the echoed target must still be positive.
- Confirm realtime fan targets over USB by status readback instead of HID ACK: the firmware applies the `0x21` realtime command without ACKing it over USB, so every Auto tick that set a target failed with "missing HID ACK", the fan decayed while the controller held its optimistic state, and five consecutive failures disabled Auto. Sets now retry next tick when unconfirmed, and tick failures/recoveries are logged to the journal.

## [0.1.33] - 2026-12-14

### Fixed

- Retune the Quiet/Performance Auto curves (v2): both presets now reach the ~1900 RPM that previously balanced the cooler at 52 °C at 45 °C (Performance) / 50 °C (Quiet). Saved Quiet/Performance curves from older builds regenerate on load; Custom curves are preserved.
- Fix the release signature upload to target the `v`-prefixed release tag.

### Changed

- Align the daemon crate version with the app version (0.1.33).
- Release artifacts are minisign-signed; the public key is published as `minisign.pub`.

## [0.1.32] - 2026-12-12

### Added

- In-app updater with verified downloads and an unattended restart prompt after updating.

### Fixed

- Guard optional release signing via the environment so forks without the secret stay green.

## [0.1.31] - 2026-12-12

### Added

- In-app update notice and device help hint.
- Optional minisign signing of release artifacts in the release workflow (key in GitHub secrets, public key in `minisign.pub`).

### Fixed

- Installer falls back to a direct release download when the GitHub API is unavailable.
- Pin GitHub Actions to commit SHAs.

## [0.1.30] - 2026-12-12

### Added

- Persistent HID session and daemon socket hardening in the daemon.

## [0.1.29] - 2026-12-12

### Added

- RGB effect uploads over Bluetooth (daemon framing and GUI copy).

## [0.1.28] - 2026-12-12

### Added

- RGB preset editor: HSV picker, named per-preset color sequences with live preview frames and card badges, official per-effect defaults, speed slider, and tap-to-apply presets.
- Connect prompt (`packaging/connect/`): an event-driven udev trigger offers to launch the app when the cooler is plugged in or connects over Bluetooth.
- The installer offers to install the udev device-permission rule.
- Responsive three-column dashboard layout with compact density and a corrected gauge cell.

### Fixed

- Bundle the Qt Wayland platform and integration plugins in the AppImage and prefer native Wayland, retaining X11 as a fallback for non-Wayland sessions.
- Fill the viewport below the dashboard cards so the CURVES footer stays above the bottom margin; retain scrolling at smaller sizes.
- Avoid replacing an active daemon socket when launching another AppImage instance; a stale socket is replaced only after a refused connection.
- Remove disabled lighting selectors, colors, brightness, and effect controls that cannot be confirmed by BS2 Pro readback.
- Preserve the fan cooling mode around lighting writes: strip on/off and RGB effect uploads snapshot the Smart/fixed-gear baseline first, restore and verify it on the same session if the firmware changed it, and reject pre-write refusals without turning Host Auto off. The strip switch is enabled again (renamed **RGB on/off** with a custom toggle pill that stays responsive under rapid presses), and its Auto→Manual regression is covered by IPC tests in both Auto and Manual. Owner hardware trial: a full strip off/on cycle preserved Auto with readback after each toggle.
- Stop Auto from switching to Manual on its own: Auto ticks now accept the positive-RPM realtime state they themselves produce (no Standard-gear recovery churn every tick) and only fail closed after five consecutive tick failures instead of the first transient miss. Disconnected ticks now pause Auto instead of counting as failures, a failed status-poll recovery reports a disconnected status rather than an error banner every second, and clicking AUTO clears the uncertain gate instead of being rejected by it.
- Implement the STANDBY selector end to end (was sending `set_standby` to a daemon with no handler): `0x0D` mode write with status readback, `standby`/`asleep` reported in status, wake path no longer clobbers the configured mode on every poll, and Auto ticks pause instead of failing while the cooler sleeps under Delayed/Instant. Add an optional udev-based connect prompt (packaging/connect/) that offers to launch daemon+GUI when the BS2 Pro appears over USB or Bluetooth; event-driven, no idle polling. Quiet/Performance/Custom curve presets are selectable while Manual is active and resume Auto when chosen; changing the curve resets the tick controller so the new target applies immediately, and daemon status replies now carry `curve_preset` so the active preset stays highlighted. Quiet now has its own lower provisional curve instead of sharing Performance's points under a different name. Remove the gear-lights toggle, which sent an `indicators` field the daemon ignores.

### Limitations

- RGB preset cards returned to the GUI with a per-send confirmation; sending a preset now powers the strip on before uploading (a preset sent while the strip was off could not be seen). Owner trials have not yet produced a visible effect change on the BS2 Pro, so presets remain unverified. A REA pass over the native service conversion found our header byte differed from the firmware serialization (`(11 − LoopTime)` instead of raw `speed/10`; Rotation `LoopEnd` fixed at 5) — the encoder now matches `SerializeRgbConfig` exactly. Owner retest confirms Rainbow now animates (slowly at the old fixed speed 500); per-effect official defaults (colors/brightness/proto speed 30–50) and a GUI speed slider replace the fixed white/500 defaults. Frame colors now follow the service `ConvertFrameColor` exactly (Breathing/Wave/Rotation corrected), card previews show the actual lit frame, and presets apply on tap with the slider reapplying on release — no Send button or confirmation dialog. A preset editor (Edit on each card) previews the animation live and edits the saved color sequence per effect, with Reset default restoring the official colors, custom names shown as badges on the cards, per-preset saved speeds, and an in-editor HSV color picker (no native dialog); Rainbow/Streaming keep their firmware tables, as in the official conversion. Effect requests use a 10-second timeout and are rejected before sending unless at least 8 seconds remain at owner start. This remains an unverified Linux endpoint hypothesis: firmware may replace saved lighting in flash or transiently drop fan RPM to zero during the write; effect readback is unavailable (ACK is not proof of application). Source PRs are not a release or installation.

## [0.1.27] - 2026-12-06

### Fixed

- Decode USB status reports correctly: the leading HID report ID (`0x03`) sits outside the frame on both transports, so the parser now starts at the magic bytes on USB too. The daemon no longer reports `connected: false` for a cable-connected BS2 Pro.
- Added a live BS2 Pro USB capture as a regression test, plus USB coverage in the synthetic frame tests.

## [0.1.26] - 2026-12-06

### Added

- Responsive dashboard layout with page scrolling, a narrower two-column breakpoint, and an AUTO/MANUAL/GEAR/OFFLINE badge derived from daemon readback beside the RPM gauge.
- Local custom-curve persistence: save points on this computer, reopen them in the editor, and apply the saved curve from the Custom preset without a separate device write.
- Offscreen layout regression test covering the supported window sizes.

### Fixed

- Default the GUI and daemon to `$XDG_RUNTIME_DIR/flydigi-bs2pro-linux.sock`, so a manually started daemon no longer depends on a legacy system path.
- Manual mode selects a valid stored gear instead of a free-form RPM slider.
- Preset buttons follow confirmed Smart Speed readback instead of optimistic selection.

### Limitations

- RGB brightness, custom colors, presets, and animated effects remain unavailable until BS2 Pro-specific HID frames and pattern readback are verified.
- `community-thrm-provisional` is a provisional community curve, not an official Flydigi curve.

## [0.1.18 - 0.1.25] - 2026-10-30

Incremental AppImage, Debian, installer, curve, and readback fixes. See the release notes for each tag.

## [0.1.17] - 2026-10-29

### Added

- Built-in Linux daemon for HID/Bluetooth control without an external runtime dependency.
- Qt/QML dashboard with manual control, fixed gears, Smart Speed/AUTO, and persistent curves.
- Safe RGB strip ON/OFF control with ACK and device readback.
- Debian and AppImage release packaging through tag-driven GitHub Actions.

### Fixed

- Synchronized Auto worker shutdown before manual or fixed-gear mutations.
- Restored persisted Auto state after daemon restart.
- Recovered a residual firmware realtime state to Standard when no Auto intent was persisted.
- Kept GUI selections aligned with daemon readback instead of optimistic requests.

### Limitations

- RGB brightness, custom colors, presets, and animated effects remain unavailable until BS2 Pro-specific HID frames and pattern readback are verified.
- `community-thrm-provisional` is a provisional community curve, not an official Flydigi curve.
