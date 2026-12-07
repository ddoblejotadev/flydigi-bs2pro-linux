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
- F4 — S2 — Push the branch, open a pull request, wait for green CI, and merge to `main` — route: parent — commit: pending
- F5 — S2 — Publish `v0.1.26` release artifacts and verify checksums — route: parent — commit: pending
- F6 — S1 — Install the release on this PC and verify launch — route: parent — commit: pending
- F7 — S2 — Point the Arch package and README at `v0.1.26` after the tag exists — route: parent — commit: pending

## Log

- L1 — User request verbatim: "me ayudas a terminar este proyecto, quiero dejarlo listo para mi pc ademas de dejar una version buena en el github como deberia ser"
- L2 — Evidence: a clean Release configure/build, 4/4 CTest targets, and 31 daemon tests passed on the working tree (2026-12-06).
- L3 — Evidence: `origin/main` is an ancestor of `feat/hardware-acceptance-responsive-ui`; the uncommitted work adds responsive layout refinements and local custom-curve persistence.
- L4 — Evidence: `v0.1.25` is already released, so the new work targets `v0.1.26`.
- L5 — Evidence: the GUI still resolves a legacy `flydigictl` socket before its packaged path, and the daemon defaults to `/run/flydigictl/flydigictl.sock`, which breaks the documented manual start as a normal user.
- L6 — Evidence: `LICENSE` is missing even though README and packaging declare MIT.
- L7 — Implementation: commits `3a37abb` (UI, custom curves, socket defaults, tests) and `9504b3d` (license, version, changelog). Clean Release build and 4/4 CTest passed again on 2026-12-06.

## Risk

Risk: item 5 (release, packaging, and installation touch delivery and system integration). Hardware behavior is not re-verified beyond what the existing evidence documents.
