# Arch / AUR packaging

Prepare a reproducible native Arch package without conflating it with AppImage or Debian delivery.

## Specs

1. **S1** — "sigamos capo"
2. **S2** — "Arch/Omarchy → AppImage por ahora; AUR pendiente"
3. **S3** — "No mezclar silenciosamente canales `.deb`, AppImage y AUR."

## Tasks

- P1 — S1-S3 — Create PKGBUILD and Arch install metadata matching the built-in daemon architecture — route: packaging — commit: pending
- P2 — S1-S3 — Build, lint, and inspect the Arch package locally — route: verification — commit: pending
- P3 — S2-S3 — Document AUR channel and release/tag constraints — route: docs — commit: pending

## Log

- L1 — User request verbatim: "sigamos capo"
- L2 — Existing constraint: do not publish AUR until physical Auto/fixed validation is complete; that validation is now complete, but the current responsive/readback commit is not yet a tagged release.
- L3 — Existing channel rule: AppImage, `.deb`, and AUR must remain explicit separate installation/update channels.
- L4 — Packaging result: `packaging/arch/PKGBUILD` builds stable `v0.1.25` from a pinned tarball checksum. Local `makepkg` passed CMake/Rust checks and runtime package inspection; the AUR publication itself remains intentionally deferred.
- L5 — 2026-12-14 status update: P1/P2 done (PKGBUILD at 0.1.33, regenerated .SRCINFO, local makepkg validation covered by release CI). P3 AUR publication blocked externally: AUR account registration is temporarily closed and the local SSH key is not registered on any AUR account; ready-to-push repo in ~/aur/flydigi-bs2pro-linux/. Tracked in project-completion.md T3.
