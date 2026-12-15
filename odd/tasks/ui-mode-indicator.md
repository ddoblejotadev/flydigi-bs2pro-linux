# Responsive UI and RPM mode indicator

Make the main window usable on narrow and tall monitors without shrinking typography, and show the confirmed cooling mode next to the RPM gauge.

## Specs

1. **S1** — "corregiste lo de la letra pequeña y que sea auto scalabale a cualquier pantalla"
2. **S2** — "ademas añade donde se ve el rpm algun indicativo de que modo se encuentra"
3. **S3** — "sigue auditando"

## Tasks

- U1 — S1 — Add vertical page scrolling and width-aware layout without reducing existing font sizes — route: QML — commit: pending
- U2 — S2-S3 — Add readback-derived AUTO/MANUAL/GEAR/OFFLINE indicator beside RPM — route: QML — commit: pending
- U3 — S1-S3 — Add regression tests for mode labels and responsive layout contracts — route: UI tests — commit: pending
- U4 — S1-S3 — Run full CMake/CTest suite and inspect the final diff — route: verification — commit: pending

## Log

- L1 — User request verbatim: "corregiste lo de la letra pequeña y que sea auto scalabale a cualquier pantalla, ademas añade donde se ve el rpm algun indicativo de que modo se encuentra, sigue auditando"
- L2 — Existing evidence: Main.qml already switches the body between two columns at 1080 px, but the page has no outer vertical scroll and retains a 820x560 minimum window.
- L3 — Existing evidence: Gauge.qml shows current RPM and target RPM but no explicit mode badge; backend exposes connected, manual, smartMode, and fixedGear from daemon readback.
- L4 — Constraint: preserve current font sizes; mode labels must derive from backend readback and must not be optimistic after a command is sent.
- L5 — User decision verbatim: "espera quiero que hagas todo automatizado desde local primero para ver si funciona y tal y despues si quedo bien sacamos version, eso es buenas practicas no?"
- L6 — Delivery decision: validate locally first; no release or publication until automated UI tests, full suite, and hardware audit pass.
- L7 — User correction verbatim: "pero abre la app aca localmente para que igual vayas automatizando las pruebas y test capo"
- L8 — User finding verbatim: "no notas el error? esta diminuto todo capo, tanto asi que ni siquiera se alcanza a leer y no se ve las opciones de abajo ..."
- L9 — Decision: increase the visual typography floor and gauge emphasis locally before any release; keep the full page scrollable and continue automated checks.
- L10 — 2026-12-14 status update: U1–U4 done. The readback-derived mode badge shipped in 0.1.26 and the responsive layout was further reworked in 0.1.28 (three-column compact density, fill-height cards); Qt/Cargo suites green in CI on every merge through 0.1.33.
