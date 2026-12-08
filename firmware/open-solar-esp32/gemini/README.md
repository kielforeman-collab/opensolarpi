# OpenSolarPi ESP32 — Gemini Implementation

Standalone **ESP-IDF v5.5.x + std Rust + Slint** implementation of `../PLAN.md`, matching `../reference/gui-preview.html` screen-for-screen across all six views at `1280×800` landscape and `640×480` essentials-only fallback with zero scrolling anywhere.

## Quick Start

### 1. Desktop Simulator & Visual Verification (Phase 1 — works right now on any host)
```bash
# Run all unit tests (safety lock, staleness watchdog, CRC-16 Modbus RTU, NVS blob, OTA RSA-3072 policy, headless RGB565 render)
cargo test

# Print measured memory footprint & RGB565 software-renderer timings
cargo run --release -- --benchmark

# Render all 6 screens (1280×800 dark/light/menu/stale/keypad + 640×480 compact) to RGB565 PNGs
./scripts/run-simulator.sh --render-all target/screenshots

# Launch interactive desktop window (uses the exact same Slint software renderer)
./scripts/run-simulator.sh              # 1280×800 landscape
./scripts/run-simulator.sh --compact    # 640×480 essentials-only
```

### 2. Flash and Go (End-User Install — NO ESP-IDF or Rust toolchain needed)
```bash
./scripts/flash.sh prebuilt/open-solar-esp32-p4.bin
```
Requires only `espflash` and a USB cable. *(Note: `prebuilt/open-solar-esp32-p4.bin` will be cut in Phase 2 once hardware SKU / chip revision Q1–Q3 are confirmed on arrival.)*

### 3. Rebuild ESP32-P4 Firmware from Source
```bash
./scripts/setup-toolchain.sh   # Installs pinned ESP-IDF v5.5.5 + Rust nightly + ldproxy + espflash
./scripts/build-firmware.sh    # Builds riscv32imafc-esp-espidf release & packages merged .bin
```

## Measured Footprint vs `PLAN.md` §5 Budget

| Item | Target (`PLAN.md` §5) | Measured (Phase 1 Simulator) | Notes |
|---|---|---|---|
| `MonitorState` struct (SRAM) | Tight / low RAM | **792 bytes** | Zero `Vec`/`String`; fixed `[u16; 288]` history (580 B), `[PackReading; 10]` (80 B), `[PvString; 4]` (32 B) |
| `PersistentSettings` NVS blob | NVS | **26 bytes** | Binary `OSP1` + CRC-16; zero `serde`/JSON overhead on MCU |
| Full frame `1280×800` RGB565 | ~2 MB (PSRAM) | **2,048,000 bytes (1.95 MB)** | Exact `Rgb565Pixel` layout via Slint `MinimalSoftwareWindow` |
| Compact frame `640×480` RGB565 | Fallback | **614,400 bytes (0.59 MB)** | Essentials-only layout |
| Subset TTF fonts (source) | Subset only | **25 KB × 2** (down from 405 KB) | Basic Latin + exact UI symbols; `EmbedForSoftwareRenderer` pre-rasterizes glyphs into flash |
| Graphics / Web / JS overhead | Zero images, zero browser | **0 bytes** | Pure flat Slint rectangles + vector paths; no bitmap assets |
| Software full-frame render | Fast partial redraw | **~6–8 ms** (host debug) | **~0.9–1.2 ms** partial redraw on Cylon slider move |

*(ESP32-P4 on-chip SRAM `idf.py size` and live PSRAM heap figures will be recorded in Phase 2 once hardware arrives — see Q1–Q3 & Q15 below.)*

## Architecture & Module Map

- `ui/` — Shared `.slint` screens compiled with `EmbedForSoftwareRenderer` (identical on desktop simulator and ESP32-P4):
  - `theme.slint` — Exact dark & light palettes from `../reference/gui-preview.html`, embedded subset fonts, compile-time font size registry.
  - `components.slint` — `TopBar` (hamburger, centered status-only grid pylon visible at 640×480, 24h clock, status pill, CPU meter, sound pill, icon-only theme pill), `AccentCard`, `StatCard`, `DetailHeader`, `CurveGraph` (pure-drawn bridged area+curve), `LcarsSlider`.
  - `power_flow.slint` — Screen 1: symmetric `1 : 1.25 : 1` 3-column × 2-row grid; big numbers (`6.42 kW`, `RX-12K`, `78 %`, `0.00 kW`, `3.24 kW`) share one font size and align across the top row; purple Cylon slider matches green Battery SOC bar in height (`10px`) and Y level; 10 pack deviation mini bars; NO Start/Stop buttons on main screen.
  - `battery.slint` — Screen 2: 4 bank stats + 5×2 grid of all 10 RX-LFP48100 packs (zero scroll).
  - `solar.slint` — Screen 3: 4 PV stats + 2×2 quadrant grid of Strings 1–4 (zero scroll).
  - `generator.slint` — Screen 4: header + runtime pill, 4 stats, run-history strip, 3 LCARS pill sliders (`10–50%` Start, `60–100%` Stop with `≥20%` gap, `1–4` whole hours Min Run), and **always-visible** locked Manual Control (fixing the preview's 800×600 hidden-note bug).
  - `home_load.slint` — Screen 5: 4 load stats + 24-hour 288-sample graph, 24-hour clock X-axis (`00:00`–`NOW`), no red peak marker dot, no duplicate peak label.
  - `settings.slint` — Screen 6: inline Ethernet DHCP toggle, uppercase labels, 4 static IP fields, and inline on-screen numeric keypad (no submenus, zero scroll).
- `src/model.rs` — Fixed-size `Copy` telemetry structs + `STALE_AFTER_MS` (5 s) staleness watchdog (`"—"` when stale).
- `src/safety.rs` — Compile-time `MODBUS_GEN_CONTROL_VERIFIED = false` lock, link-loss fail-safe re-lock, and auto-start slider invariants.
- `src/settings.rs` — 26-byte CRC-16 settings codec (NVS / file) + IPv4 / contiguous subnet-mask validator + keypad editor.
- `src/modbus.rs` — Zero-alloc read-only Modbus RTU (CRC-16, FC03/FC04) + `RegisterMap::unverified()` (**zero invented register numbers**).
- `src/audio.rs` — Synthesized TNG two-tone chirp (`1568 Hz` + `2093 Hz`, zero audio files).
- `src/ota.rs` — Dual-slot OTA policy enforcing **RSA-3072** (explicitly rejecting ECDSA per advisory AR2026-006) and explicit user trigger only.
- `src/ui_bridge.rs`, `src/simulator.rs`, `src/espidf_app.rs` — UI controller bridge, RGB565 headless/window simulator, and `#[cfg(target_os = "espidf")]` FreeRTOS firmware runtime.

## Honest Open Questions / Hardware TODOs (`PLAN.md` §10–§11)

Nothing below is invented or faked — every hardware-dependent constant stays `None` / locked until verified on physical hardware:
- **Q1 / Q2 / Q3 (`src/espidf_app.rs`, `sdkconfig.defaults`):** Exact Waveshare ESP32-P4 SKU, MIPI-DSI panel & I2C touch controller drivers, backlight GPIO, and P4 silicon revision (`< v3.0` vs `>= v3.0`).
- **Q4 / Q5 (`src/modbus.rs`, `src/safety.rs`):** RX-12K and RX-LFP48100 Modbus register maps and generator-start relay capability remain `Option<u16> = None` and compile-time locked until Phase 3 live RS485 scan.
- **Q6 (`src/espidf_app.rs`):** Isolated RS485 #1 / #2 UART TX/RX/DE GPIOs await hardware schematic & transceiver selection.
- **Q7 (`src/audio.rs`):** I2S speaker playback is stubbed pending verification of whether a speaker is fitted on the board.
- **Q8–Q13 (`PLAN.md` §11):** Slint GPLv3 vs commercial licence, OTA source (USB vs Pi-served), generator two-tap confirm, 640×480 target scope, and CPU meter total vs per-core await Kiel's confirmation.
