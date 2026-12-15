# Hardware acceptance matrix

Automate physical validation of BS2 Pro cooling modes and transitions over the public Unix socket.

## Specs

1. **S1** — "dale capo hagamos eso entonces, hazlo tu que sea automatizado"
2. **S2** — "El siguiente trabajo más importante es probar y cerrar la transición Auto → Manual/gear fijo"
3. **S3** — "No solo unit tests. Debe registrar: comando enviado; ACK; `smart_mode`; `fixed_gear`; target RPM; RPM actual; convergencia dentro de una tolerancia; ausencia de errores de readback."

## Tasks

- H1 — S1-S3 — Create a socket-level hardware acceptance harness — route: verification — commit: pending
- H2 — S1-S3 — Run fixed/Auto/fixed/Auto and preset matrix on connected BS2 Pro — route: hardware — commit: pending
- H3 — S2-S3 — Document results, provisional policy status, and known limitations — route: docs — commit: pending
- H4 — S1 — Assess reproducible Arch/Omarchy packaging after functional validation — route: packaging — commit: pending

## Log

- L1 — User request verbatim: "dale capo hagamos eso entonces, hazlo tu que sea automatizado"
- L2 — Existing evidence: v0.1.25 accepts realtime ACK `[03]` for `0x23`, retries delayed status readback, and physically tracks changing Auto targets on the BS2 Pro.
- L3 — Constraint: do not claim official curve parity; the host policy remains explicitly `community-thrm-provisional` until official curve application is independently verified.
- L4 — Live verification: rebuilt daemon semantically confirmed `set_gear` as `fixed_gear=true, smart_mode=false`, `set_automatic` as `smart_mode=true`, and the reverse transition back to fixed gear. The automated eight-sample matrix passed over Bluetooth with physical RPM ramping within the bounded convergence window.
- L5 — UI verification: Main.qml now uses a responsive GridLayout (two columns at >=1080 px, one stacked column below) without changing font sizes. Full CMake/CTest passed 3/3. A dedicated QQuickView resize assertion was removed because the fixture cannot resize the embedded Window root reliably; no visual resize proof is claimed.
- L6 — 2026-12-14 status update: H1–H3 done (harness at tests/hardware_acceptance.py; owner-tested BS2 Pro results documented in README "Hardware verification"). H4 done for packaging (releases through 0.1.33; AUR prep ready, publication blocked — see arch-aur-packaging.md). A fresh full --confirm-hardware run remains an owner-led option, not pending work.
