# OpenSolarPi native app (egui)

Second native app for OpenSolarPi, in Rust + egui (`eframe`), built
alongside the Slint native app (`../pi-native`), not replacing it.

## Why a second app

Kiel asked for a full-featured native app in egui after the Slint app's
LCARS theme turned out to be colours only — no pill buttons, no elbow
curves. egui draws shapes directly, so this app's warp-core power-flow
view reproduces the reference photo's geometry (left pill-button column,
elbow-framed central panel, core column, Bussard-collector rows, top and
bottom bars) instead of only its palette.

## Features (same as the Slint app / web UI)

- **Warp Core** — LCARS power flow matching the USS SEKVAL reference
  photo (`workspace/user/media_library/image/67/6762279b...jpg`).
- **Energy** — live power, SOC, per-string MPPTs, 24 h history chart,
  totals, forecast.
- **Devices** — inverters, battery packs, system status, profiles.
- **Controls** — AGS start/stop/exercise/auto (two-step confirm), load
  overrides, EV charger, device-setting writes (dry-run default). Gated
  on Edge Admin sign-in and the daemon's read-only mode.
- **Alerts** — events, channel test, local (no-internet) dispatch.
  Acknowledge is local-only: the server has no ack endpoint.
- **Settings** — all 14 sections (generic field editor driven by
  `src/settings.rs`, copied from the parity branch), incl. TOTP setup
  with a scannable QR code rendered on screen.

## Rules (same as pi-native)

Thin client only: all data comes from the edge daemon's HTTP API
(`--url`, `OPENSOLAR_URL`, default `http://127.0.0.1:8080`); every write
goes through the daemon's admin-authenticated endpoints. It never
reimplements Modbus, drivers, or storage. Token in
`~/.config/opensolarpi-egui/token` (0600).

## Build & run

```sh
cargo build --release
./target/release/opensolarpi-egui --url http://127.0.0.1:8080
```
