# Changelog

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
