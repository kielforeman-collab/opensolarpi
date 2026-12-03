# Native Pi app — framework decision & prototype report

Date: 2026-12-03. Branch: `feature/pi-native-app` (worktree
`~/workspace/opensolarpi-pi-native`, based on `feature/gui-themes` `8ce7bb1`,
off `origin/main` `42c6559`). Local commits only — not pushed, not merged.

## Decision: Slint

Ranked by memory first, per Kiel's call (lean/tight-for-memory outranks
CSS/layout reuse). One framework built; the others were evaluated, not built.

| Option | Steady-state RSS (est., Pi-class) | Verdict |
|---|---|---|
| **Slint** (chosen) | ~148 MB PSS release, x86_64 + software GL (measured below) | Declarative UI, software-renderer fallback, touch-first, closest to CSS-like styling of the pure-native options |
| egui / eframe | ~40–70 MB (leanest) | Immediate-mode, mouse-first; touch targets and layout are manual work, weaker touch UX, no declarative layout |
| iced | ~100–150 MB | Retained-mode but heavier (wgpu-first), more custom-drawing work for this layout |
| Tauri (WebKitGTK webview) | ~150–250 MB+ for a heavy web app | Reuses the Svelte UI literally, but published measurements show WebKitGTK can use *more* RAM than Chromium for heavy web apps (one Ubuntu comparison: Tauri PSS 185 MB vs Electron 207 MB); the saving over Chromium is small and not guaranteed |
| Chromium kiosk (status quo) | ~250 MB+ (repo's own figure) | Baseline to beat |

Why Slint over egui: egui is leaner still, but this UI is a fixed
glanceable dashboard, not a debug panel — Slint's declarative `.slint`
layout mirrors the Svelte component structure, gives real buttons with
44–48 px touch targets, animations (flow dots), and a software renderer
that works with no GPU drivers on Pi OS. egui would need every touch
target and layout rule hand-built in immediate-mode code.

Why not Tauri: Kiel's priority is memory. Tauri keeps one layout source
of truth (see "What happens to the CSS" below) but the memory win over
Chromium is not real enough to justify it — and the web UI still needs a
browser engine (WebKitGTK) with its own process, fonts, and JS runtime.

## What happens to the CSS / themes

CSS does **not** carry over literally. What translates, and what is rebuilt:

- **Translates:** theme colour variables → a Rust theme table
  (`pi-native/src/main.rs`, values copied verbatim from
  `web/src/lib/themes/*.ts`); layout structure → Slint components
  (`FlowBox`, `ThemeButton`); the animated flow-line idea → Slint `Path`
  + pulsing dots on a 700 ms `Timer`.
- **Rebuilt from scratch:** charts (uPlot has no Slint equivalent — needs
  custom `Path` drawing), settings pages, alerts, all controls, all
  interaction.
- **Themes shipped in the prototype:** Victron-inspired dark (default,
  original layout inspired by Victron GX/VRM style — clean dark
  background, large numbers, central power-flow diagram, boxes + flow
  lines, minimal clutter; **not** a copy of Victron assets/branding),
  LCARS, Dark, Light, Daylight. There is **no "Professional" theme in
  `web/src/lib/themes/`** on this branch; the Mockup/Mockup-Dark themes
  live only on `feature/comprehensive-settings`, not here.
- **Web companion:** `web/src/lib/components/KioskFlow.svelte` is the same
  Victron-style layout built with the real theme CSS variables, wired
  behind `?kiosk=1` in `App.svelte`. It reuses the CSS literally, so the
  web kiosk and the native app can share the *design* (colours, box
  layout, flow lines) while the native app re-implements it in Slint.
  One design source of truth = the theme token files + the KioskFlow
  layout; two renderers.

## Architecture

The native app talks to the existing Rust edge daemon only — no Modbus,
drivers, or storage re-implemented. It polls unauthenticated
`GET /api/v1/history` (last hour, 10 s step) + `GET /api/v1/totals` every
3 s on a background thread and pushes updates via
`slint::invoke_from_event_loop`. **Read-only: no token, no write call
anywhere in the app.** Writes stay behind the daemon's admin auth +
`read_only_mode=true` default, exactly as in the web UI.

Caveat: the daemon's WS stream currently requires auth, so the prototype
uses history polling instead of the live WS feed (3 s cadence, not
sub-second). If Kiel's read-only-open policy lands (data visible to
anyone, password only gates writes), the app should switch to the WS
`snapshot` feed for live updates.

## Prototype — what was built

- `pi-native/Cargo.toml` — package `opensolarpi-native`, standalone crate
  with its own `[workspace]`; deps: `slint = "1"`, `ureq 2` (tls+json),
  `serde_json`, `chrono`. Release profile: LTO on. Root `Cargo.toml`
  excludes `pi-native` from the main workspace.
- `pi-native/build.rs` — slint-build.
- `pi-native/ui/appwindow.slint` — 1024×600 window, Solar/Grid/Battery/
  Home boxes around a central RX-12K inverter box, 4 flow `Path`s with
  pulsing dots, SOC bar, footer theme buttons + Quit, 48 px touch
  targets.
- `pi-native/src/main.rs` — theme table, `apply_theme`, `fmt_watts`,
  `fetch_sample`, `--url` / `--fullscreen` args, `OPENSOLAR_URL` env.
- `pi-native/README.md` — build/run notes.
- Web: `web/src/lib/components/KioskFlow.svelte` (~10.8 KB) + `?kiosk=1`
  wiring in `App.svelte`. `npm ci` + `npm run build` passes
  (vite 6.4.6, 141 modules, 11.18 s).

## Verification (x86_64 Linux under Xvfb — NO real Pi test)

- Daemon + simulator built in the worktree (`cargo build -p
  opensolar-api -p opensolar-sim`, 7m 32s) and run: daemon on
  `127.0.0.1:8080`, health ok, `read_only_mode: true`,
  `auth_enforced: true`; sim feeding RX-12K (15020) / EG4 (15021) /
  BMS (15022).
- Slint debug build: compiled clean (slint 1.19.1) after fixing two
  errors in my code (`slint::quit` doesn't exist in 1.19 — plain
  `std::process::exit`; ureq `into_json` error-type mismatch; a moved
  `Weak` in the poll loop).
- App run under Xvfb at 1024×600 against the live daemon and
  screenshotted twice: values update between shots (Solar 10.51 →
  8.95 → 10.43 kW, Load 4.97 → 4.71 → 4.89 kW, SOC 86% → 77%),
  status line "History · updated HH:MM:SS" advances. One real bug
  found by screenshot and fixed: the battery box bound `soc-text`
  while the code set `batt-text`, so SOC showed "—" (SOC bar was
  correct). Fixed, re-verified: Battery 77%.
- Theme switching verified end-to-end with a synthetic click
  (xdotool): LCARS applies live — peach/orange on black, LCARS button
  highlighted, values keep updating. Victron default also verified.
- System dependency noted: the winit X11 backend needs
  `libxkbcommon-x11.so` — installed here via apt; the Pi image /
  install script must include `libxkbcommon-x11-0` (or the app runs
  under the Slint DRM/fbdev backend instead of X11/Wayland).

## Memory (measured on this VM, x86_64, Xvfb + Mesa llvmpipe software GL)

- Debug build: RSS **175–210 MB**, binary 368 MB (debug symbols,
  unoptimized — not representative of what ships).
- Release build (LTO, stripped debuginfo): **PSS 147.5 MB, RSS ~151 MB**
  after 15 s settled, binary **20.5 MB**. Measured on this VM under
  Xvfb + Mesa llvmpipe (software GL) — see the caveat below. That is
  ~100 MB (~40%) under the ~250 MB Chromium kiosk figure, but it is
  **not** the dramatic saving the estimates promised: most of the
  147 MB is file-backed mappings (Pss_File 87.8 MB — shared libs,
  fonts, llvmpipe) and private dirty 67.5 MB; the app's own anonymous
  heap is only 58.5 MB. On a real Pi with the DRM backend (no X
  server, no llvmpipe, GPU rendering) the file-backed portion should
  shrink a lot — but that is **untested on real Pi hardware**, and
  Kiel should see the Pi number before treating the saving as proven.
- Chromium kiosk baseline (repo's figure): **~250 MB** RAM, ~200 mW
  extra vs headless. No Chromium is installed on this VM, so no local
  kiosk measurement was possible — the comparison is against the
  repo's own figure, not a same-machine A/B.

## What is still missing before it can replace kiosk mode

1. **Charts/history** — no time-series chart yet (needs custom Slint
   `Path` drawing from `/api/v1/history`).
2. **Settings pages** — none; the comprehensive Settings work on
   `feature/comprehensive-settings` is web-only.
3. **Alerts / AGS / off-grid screens** — none.
4. **Device controls / writes** — none by design so far; needs the
   admin-auth flow (and the read-only-open policy decision) before any
   write UI exists.
5. **Pi arm64 build + on-Pi test** — not done. Needs either a native Pi
   build or an `aarch64-unknown-linux-gnu` cross build, then a run on
   real Pi hardware with the touchscreen.
6. **systemd/kiosk service wiring** — nothing replaces
   `opensolar-kiosk.sh` (Chromium) yet; needs a service that starts
   the daemon + the native app (DRM backend, no X) on boot, plus
   touchscreen calibration/rotation handling.
7. **WS live feed** — switch from 3 s history polling to the WS
   snapshot feed once unauthenticated read access exists.
8. **Per-string (MPPT) data** — history carries only total `pv_w`;
   the sim models 4 MPPTs (RX-12K) / 2 (EG4) but the API doesn't
   expose per-string power yet.

## Run it

```sh
# daemon + sim (from the worktree root)
./target/debug/opensolarpi --seed-demo-history --bind 0.0.0.0:8080 --web-dir ./web/build
./target/debug/opensolar-sim
# native app (needs a display; on the Pi this would be the DRM backend)
./pi-native/target/debug/opensolarpi-native --url http://127.0.0.1:8080
# web kiosk view instead
# http://127.0.0.1:8080/?kiosk=1
```
