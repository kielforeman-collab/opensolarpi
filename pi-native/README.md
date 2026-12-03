# OpenSolarPi native Pi kiosk (prototype)

A thin native touchscreen app for the Raspberry Pi, built with
[Slint](https://slint.dev). It replaces the Chromium kiosk
(`os-image/.../opensolar-kiosk.sh`) with a single small Rust binary.

## What it is

- **Display client only.** It polls the edge daemon's HTTP API
  (`/api/v1/history` and `/api/v1/totals` — unauthenticated, read-only)
  every 3 s and renders a Victron-style power-flow screen: Solar / Grid /
  Battery / Home boxes around the RX-12K inverter, with animated flow
  lines and very large numbers for a 10-inch touchscreen.
- **No writes, ever.** There is no auth token in this process and no write
  call anywhere. Writes stay in the web UI behind admin auth and
  `read_only_mode: true`.
- **Themes.** A theme table in `src/main.rs` copies the web theme plugins
  (`web/src/lib/themes/*.ts`): Victron-inspired dark (default), LCARS,
  Dark, Light, Daylight. Tap a theme button in the footer to switch.

## Run it (smoke test on a dev machine)

```sh
# 1. Daemon + simulators (from the repo root)
./target/debug/opensolar-sim &
./target/debug/opensolarpi --seed-demo-history --bind 0.0.0.0:8080 --web-dir ./web/build &

# 2. Native kiosk (1024x600 window)
cargo run -p opensolarpi-native -- --url http://127.0.0.1:8080

# On the Pi, fullscreen:
cargo run -p opensolarpi-native -- --url http://127.0.0.1:8080 --fullscreen
# or: OPENSOLAR_URL=http://127.0.0.1:8080 ./opensolarpi-native --fullscreen
```

## Why Slint (not Tauri / egui / iced)

See [`DECISION.md`](DECISION.md). Short version: Kiel ranked memory
first, ahead of CSS reuse. Slint is the leanest option that still does a
declarative, touch-first, Victron-style layout well — tens of MB RSS
instead of a browser engine. Tauri reuses the CSS literally but still runs
WebKitGTK, whose memory saving over Chromium is small and, per published
measurements, not guaranteed. egui is leaner still but immediate-mode and
mouse-first; iced is heavier and its custom drawing is more work.

## Status

Prototype. The flow screen works; charts, history, settings pages,
alerts, and device controls are NOT in the native app yet — they stay in
the web UI (see DECISION.md § "What is still missing").
