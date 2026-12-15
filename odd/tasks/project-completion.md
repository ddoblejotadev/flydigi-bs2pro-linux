# Project completion — todo lo pendiente verificado 2026-12-14

Objective: close every verified pending item from the 0.1.32-era assessment, in order, without breaking the v2 curve retune already installed and merged.
Branch: main (trabajo por unidades con PR). Test runner: `cargo test --manifest-path daemon/Cargo.toml --locked` + `ctest --test-dir build`.

## Specs

- **S1** — "hazlas todas capo mejor en orden sin romper lo hecho hasta ahora"
- **S2** — "deja instalado en mi pc con la nueva curva y despues lo suber a github capo" (ya cumplido: daemon systemd local + PR #41 mergeado)

## Tasks

- T1 — S1 — Release 0.1.33 prep: alinear versiones (CMake, Cargo daemon), CHANGELOG completo 0.1.28–0.1.33, README (Bluetooth RGB, BS3 sin verificar), fix tag en upload de firmas, clave minisign + `minisign.pub` — route: inline — status: implemented, PR pending merge
- T2 — S1 — Tag `v0.1.33` y verificar assets firmados de la release — route: inline — status: done (release publicada con `.minisig` en los 3 assets; firma del installer verificada localmente contra `minisign.pub`. Copia local de la clave privada destruida tras verificar; vive solo en GitHub secrets)
- T3 — S1 — AUR: PKGBUILD 0.1.33 + `.SRCINFO` validados; publicar si la auth lo permite — route: inline — status: prep done, publish blocked (la clave SSH local no está registrada en AUR; repo listo en `~/aur/flydigi-bs2pro-linux/`)
- T4 — S1 — REA: reconstruir curvas oficiales Quiet/Performance/Custom desde Flydigi Space Station en disco; documentar hallazgos sin cambiar los defaults v2 elegidos por el owner — route: inline — status: done (tablas Xe/Ye extraídas de `getCoolingCurve`; adopción diferida por decisión del owner)
- T5 — S1 — Auditoría de protocolo RGB: ¿existe readback de efecto? Documentar conclusión — route: inline — status: done, investigado-bloqueado (sin op de query conocido; uploads write-only 0x41/0x47/0x43, único readback 0x45 strip power)
- T6 — S1 — BS3/BS3 Pro: documentar como no verificados en hardware (sin dispositivos disponibles) — route: inline (incluido en T1) — status: done in T1 (README hardware verification); physical verification blocked: no hardware

## Log

- L1 — "hazlas todas capo mejor en orden sin romper lo hecho hasta ahora" (sobre la lista verificada en el mensaje anterior: release 0.1.33, CHANGELOG, contradicción README Bluetooth, firma minisign, AUR, curvas oficiales REA, readback RGB, BS3, limpieza de odd/tasks).
- L2 — Evidencia previa verificada: último release v0.1.32 sin `.minisig`; CHANGELOG detenido en 0.1.27 con bloque "Unreleased (planned 0.1.28)"; Cargo daemon en 0.1.27 vs CMake 0.1.32; RGB por Bluetooth habilitado en v0.1.29 (commits 53ff4a6/8a21f81) → Troubleshooting del README está viejo; PKGBUILD local validado pero no publicado al AUR y la clave SSH local fue rechazada por aur.archlinux.org; Space Station presente en `~/.cache/flydigi-space-analysis-prefix/drive_c/FlydigiSpaceStation` (app.asar 114MB + Configs/).
- L3 — T1 evidencia: clave minisign Ed25519 generada (sign/verify local OK) y cargada como secreto `MINISIGN_SECRET_KEY` en GitHub; el fix `v$VERSION` corrige el tag buscado al subir `.minisig`. `cargo test` 72+26 OK, `bash -n` y `git diff --check` limpios. La contradicción Bluetooth se resolvió contra la evidencia de la 0.1.29 (53ff4a6, 8a21f81): uploads RGB por BT existen; Troubleshooting era lo viejo.
- L4 — T4 evidencia: tablas oficiales Xe (BS2 Pro) e Ye (BS2) extraídas de `getCoolingCurve` en el bundle de Space Station (ver official-cooling-modes.md § REA findings). Defaults v2 NO reemplazados: el owner eligió equilibrio más frío (45/50 °C); adopción mode-for-mode queda como decisión futura.
- L5 — T5 evidencia: uploads RGB write-only (0x41/0x47/0x43); único readback conocido = strip power (0x45). Sin op de query de patrón en evidencia propia ni en REA previo (rgb-lighting L5/L8). Cerrado como investigado-bloqueado.
- L6 — T3 evidencia: PKGBUILD 0.1.33 + .SRCINFO regenerado (diff limpio: solo versión/fuente/sha256 del tarball del tag v0.1.33). Publicación AUR bloqueada: `ssh aur@aur.archlinux.org` → Permission denied (publickey); la clave local no está registrada en ninguna cuenta AUR. Repo listo para push en ~/aur/flydigi-bs2pro-linux/.
- L7 — 2026-12-14: odd/tasks cleanup — closing status updates appended to the stale historical docs and an index added (odd/tasks/README.md). No product code changed.
