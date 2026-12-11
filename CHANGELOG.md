# Changelog

## Unreleased (planned 0.1.28)

### Fixed

- Bundle the Qt Wayland platform and integration plugins in the AppImage and prefer native Wayland, retaining X11 as a fallback for non-Wayland sessions.
- Fill the viewport below the dashboard cards so the CURVES footer stays above the bottom margin; retain scrolling at smaller sizes.
- Avoid replacing an active daemon socket when launching another AppImage instance; a stale socket is replaced only after a refused connection.
- Remove disabled lighting selectors, colors, brightness, and effect controls that cannot be confirmed by BS2 Pro readback.
- Preserve the fan cooling mode around lighting writes: strip on/off and RGB effect uploads snapshot the Smart/fixed-gear baseline first, restore and verify it on the same session if the firmware changed it, and reject pre-write refusals without turning Host Auto off. The strip switch is enabled again, and its Auto→Manual regression is covered by IPC tests in both Auto and Manual.

### Limitations

- Integrated experimental RGB presets into the app: the daemon advertises `experimental_rgb_effects` on USB cable connections without requiring the legacy `--experimental-rgb-effects` startup flag (still accepted), each request must still carry `experimental:true`, and the GUI preset cards are available in Auto and Manual with a fresh confirmation for every send; no effect is uploaded by status refresh, selection, or canceling. Effect requests use a 10-second timeout and are rejected before sending unless at least 8 seconds remain at owner start. This remains an unverified Linux endpoint hypothesis: firmware may replace saved lighting in flash or transiently drop fan RPM to zero during the write; the snapshot/restore check proves the cooling mode after the command, not the absence of a transient dip, and effect readback is unavailable (ACK is not proof of application). An earlier user-led trial (before the 32-byte USB framing correction and mode preservation) produced no visible effect and switched Auto to Manual; the current candidate is verified offline only and awaits a hands-on owner trial. Source PRs are not a release or installation.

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
