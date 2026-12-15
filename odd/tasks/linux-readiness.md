# Linux readiness and installation

Repository feature: make the current Flydigi BS2 Pro repository verifiably buildable, installable, and runnable on Linux without publishing a release.

## Specs

1. **S1** — "que falta para tenerlo listo en mi repo funcionando e instalado en mi pc linux?"
2. **S2** — "Sí, implementá y verificá"
3. **S3** — "dejando hardware y publicación aparte"

## Tasks

- T1 — S1-S3 — Normalize project/version names and installation entry points — route: parent — commit: 3a37abb
- T2 — S1-S3 — Verify GUI/daemon build and deterministic tests — route: parent — commit: 3a37abb (clean Release build; 4/4 CTest; 31 daemon tests)
- T3 — S1-S3 — Verify Arch packaging and document unavailable external packaging tools — route: parent — commit: 74b49c3 (v0.1.26 bump tracked in F7)
- T4 — S1-S3 — Update installation and troubleshooting documentation — route: parent — commit: 3a37abb
- T5 — S3 — Leave hardware acceptance and publication as explicit pending checks — route: parent — commit: 3a37abb

## Log

- L1 — User request verbatim: "que falta para tenerlo listo en mi repo funcionando e instalado en mi pc linux?"
- L2 — User authorization verbatim: "Sí, implementá y verificá"
- L3 — User constraint verbatim: "dejando hardware y publicación aparte"
- L4 — 2026-12-06: version normalized to `0.1.26`; clean Release configure/build exited 0; CTest 4/4 and daemon 31 tests passed; UI and packaging scripts reviewed under commit `3a37abb`.
- L5 — Packaging channels remain explicit and separate: AppImage for general Linux, `.deb` for Debian-derived distributions, and the local Arch `PKGBUILD`; AUR publication remains deferred.
- L6 — Hardware acceptance and AUR publication remain explicit external checks in `odd/tasks/hardware-acceptance-matrix.md` and `odd/tasks/arch-aur-packaging.md`.

## Evidence

- E1 — Current branch: `feat/hardware-acceptance-responsive-ui`.
- E2 — Existing worktree changes are pre-existing at task start and must be preserved: CMakeLists.txt, README.md, QML files, backend files, cooling tests, research/, and visual_layout_test.cpp.
- E3 — `CMakeLists.txt` already uses the `flydigi-bs2pro-linux` executable and install names but still reports version `0.1.0` and uses the `FlydigiSpace` QML URI.
- E4 — `packaging/arch/PKGBUILD` uses package version `0.1.25`, builds the GUI and Rust daemon, and rewrites the installed desktop Exec to the wrapper.

## Risk

Risk: item 5 (packaging and installation behavior affect delivery and system integration; hardware and publication remain out of scope).

## Status update — 2026-12-14

Superseded: Linux readiness shipped — owned daemon, GUI, and AppImage/.deb/installer releases through 0.1.33 with signed artifacts. Remaining external items (AUR publication, BS3 hardware verification) are tracked in project-completion.md.
