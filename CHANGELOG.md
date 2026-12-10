# Changelog

## Unreleased (planned 0.1.28)

### Fixed

- Bundle the Qt Wayland platform and integration plugins in the AppImage and prefer native Wayland, retaining X11 as a fallback for non-Wayland sessions.
- Fill the viewport below the dashboard cards so the CURVES footer stays above the bottom margin; retain scrolling at smaller sizes.
- Avoid replacing an active daemon socket when launching another AppImage instance; a stale socket is replaced only after a refused connection.
- Remove disabled lighting selectors, colors, brightness, and effect controls that cannot be confirmed by BS2 Pro readback. The strip-power switch requires a cooling-safety fix before this candidate can be released.

### Limitations

- Added an opt-in experimental RGB sender requiring both daemon `--experimental-rgb-effects` and request `experimental:true`. The GUI shows eight recovered effects but disables its selector without the daemon capability or while host Auto is active, and requires a new confirmation for every send; no effect is uploaded by status refresh or selection. Requests while host Auto is active are rejected before HID writes without changing Auto. Effect requests use a 10-second timeout and are rejected before sending unless at least 8 seconds remain at owner start. This remains an unverified Linux endpoint hypothesis: firmware may replace saved lighting in flash or transiently drop fan RPM to zero; effect readback is unavailable and ACK is not proof of application. Positive pre/post RPM checks do not prove transient safety. A user-led BS2 Pro trial produced no visible effect and switched Auto to Manual; the new preflight prevents that Auto loss but does not establish a working effect. Do not repeat physical writes until the model-specific route and transient cooling are measured. Source PRs are not a release or installation.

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
