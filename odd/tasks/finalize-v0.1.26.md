# Finalize and publish v0.1.26

Repository feature: close the pending local work, make the project installable on the user's Arch/Omarchy PC, and publish a clean GitHub release through the documented workflow.

## Specs

1. **S1** — "listo para mi pc" — install the current release on this PC through a documented channel and verify that it starts.
2. **S2** — "dejar una version buena en el github como deberia ser" — commit the pending work in reviewable units, merge it through a pull request with green CI, publish `v0.1.26` with checksummed artifacts, and keep repository metadata, license, changelog, and packaging consistent.
3. **S3** — Preserve verified behavior and documented limitations. Do not claim hardware verification that was not re-run.

## Tasks

- F1 — S1-S3 — Close pending UI/custom-curve work and harden the layout regression test — route: parent — commit: 3a37abb
- F2 — S1-S3 — Default the GUI and daemon to the packaged socket path and fix stale help text — route: parent — commit: 3a37abb
- F3 — S2 — Add the MIT license, bump to `0.1.26`, and update the changelog — route: parent — commit: 9504b3d
- F4 — S2 — Push the branch, open a pull request, wait for green CI, and merge to `main` — route: parent — commit: 833b83b (PR [#23](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/pull/23); CI run 47729448419 green after the Qt 6.7 fixes)
- F5 — S2 — Publish `v0.1.26` release artifacts and verify checksums — route: parent — commit: v0.1.26 tag (AppImage, `.deb`, installer; all three checksums verified)
- F6 — S1 — Install the release on this PC and verify launch — route: parent — status: complete (0.1.26 installed and launched; the hardware readback gap it exposed is closed by F8-F9)
- F7 — S2 — Point the Arch package and README at `v0.1.26` after the tag exists — route: parent — commit: 0719969
- F8 — S1-S3 — Fix USB status frame decoding: the leading HID report ID (`0x03`) sits outside the frame on both transports — route: parent — commit: f0d19af, tag `v0.1.27` (issue [#24](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/issues/24), PR [#25](https://github.com/ddoblejotadev/flydigi-bs2pro-linux/pull/25), CI run 47733113891 green, release run 47733752671)
- F9 — S1 — Install 0.1.27 and verify live USB readback — route: parent — commit: 79e9915 (packaging), installer-verified install, live daemon status `connected:true`

## Log

- L1 — User request verbatim: "me ayudas a terminar este proyecto, quiero dejarlo listo para mi pc ademas de dejar una version buena en el github como deberia ser"
- L2 — Evidence: a clean Release configure/build, 4/4 CTest targets, and 31 daemon tests passed on the working tree (2026-12-06).
- L3 — Evidence: `origin/main` is an ancestor of `feat/hardware-acceptance-responsive-ui`; the uncommitted work adds responsive layout refinements and local custom-curve persistence.
- L4 — Evidence: `v0.1.25` is already released, so the new work targets `v0.1.26`.
- L5 — Evidence: the GUI still resolves a legacy `flydigictl` socket before its packaged path, and the daemon defaults to `/run/flydigictl/flydigictl.sock`, which breaks the documented manual start as a normal user.
- L6 — Evidence: `LICENSE` is missing even though README and packaging declare MIT.
- L7 — Implementation: commits `3a37abb` (UI, custom curves, socket defaults, tests) and `9504b3d` (license, version, changelog). Clean Release build and 4/4 CTest passed again on 2026-12-06.
- L8 — CI evidence: the first PR run failed on Qt 6.7.3 because `Popup.popupType` only exists from Qt 6.8, and a failed `init()` left the test server listening. Fixed in `31e220a`; a second run then exposed an over-strict `content >= viewport` assertion, fixed in `97c54b9`. Final run 47729448419 passed.
- L9 — Delivery evidence: PR #23 squash-merged as `833b83b`; issue #22 closed. `v0.1.26` release published with AppImage, `.deb`, installer, and SHA256SUMS; `sha256sum -c` passed for all three artifacts.
- L10 — Install evidence: `flydigi-installer --install --yes` installed 0.1.26 over 0.1.25 after checksum verification; `current` points at the 0.1.26 AppImage; the desktop entry execs `current`; the GUI starts under XWayland and exchanges status/sensors/gears/config requests with its daemon.
- L11 — Hardware evidence: the daemon reports `connected:false` and `device did not return status after wake`; the v0.1.25 daemon on the same device behaves identically, so this is device power/sleep state, not a release regression. Hardware readback remains pending a powered-on cooler.
- L12 — Presentation evidence: repository description and topics set; Arch package and README track `v0.1.26` in `0719969`.
- L13 — User correction verbatim: "como no responde? antes funcionaba con mi propio daemon revisa eso"
- L14 — Root cause: raw reads on `/dev/hidraw2` (USB) and `/dev/hidraw3` (Bluetooth) returned valid status frames, so the hardware was awake. The USB report is 32 bytes and starts with HID report ID `0x03`; `parse_frame` started at offset 0 for USB, so every USB status failed `BadMagic`. The v0.1.25 daemon behaves identically, and USB had never been verified live; this was a latent built-in-daemon bug, not a device state or release regression.
- L15 — Fix evidence: parser now starts at offset 1 on both transports; the synthetic builders match the real layout and the live 32-byte USB capture is a regression test. `cargo test --locked` 34 pass, `ctest` 4/4. Issue #24 approved; PR #25 squash-merged as `f0d19af` with CI run 47733113891 green; `v0.1.27` release run 47733752671 succeeded; AppImage, `.deb`, and installer checksums verified.
- L16 — Live install evidence: the release installer verified the checksum and installed 0.1.27 (`current` points at it; 0.1.26 retained for rollback). The installed GUI/daemon answers `status` with `connected:true`, `model:"BS2 Pro"`, `transport:"cable"`, `supply:"low"`, and auto-controlled target RPM. Hardware readback is now verified over USB on this PC.
- L17 — Packaging evidence: Arch package and README updated to `v0.1.27` with the tag tarball sha256 `a3fa2d094d7257ff0f19c7603c41a48fe1b9e2a3463ec2c37137c4346b1d96d3` in `79e9915`; `makepkg --printsrcinfo` matches `.SRCINFO`.

## Risk

Risk: item 5 (release, packaging, and installation touch delivery and system integration). Hardware readback was re-verified over USB on 2026-12-06 with the installed `v0.1.27`.
- L18 — 2026-12-14 status update: superseded by releases v0.1.28–v0.1.32 and PR #41 (curve retune v2). Remaining open work is tracked in project-completion.md.
