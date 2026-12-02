# OpenSolarPi

> **Open-source, local-first, real-time solar inverter & battery BMS monitoring and control for Raspberry Pi** — with installable remote PWA support, Home Assistant MQTT Auto-Discovery, and first-class US 120/240V split-phase support for **RUiXU RX-12K** and **EG4 12000XP**.

See [`plan.md`](./plan.md) for the full architecture and multi-phase roadmap.

## Key Capabilities (Phase 0 + Phase 1 + Phase 2)

- **Raspberry Pi Zero 2 W – Pi 5 Ready:** Single Rust edge daemon (`opensolarpi`) using ~15–25 MB RAM with SD-card-safe 60s batched SQLite WAL persistence.
- **Declarative YAML Hardware Profiles (`edge/profiles/`):**
  - **RUiXU RX-12K** (11.4 kW US Split-Phase Hybrid / SAJ H2, 4 MPPTs, L1/L2 grid & load, 14 writable settings)
  - **EG4 12000XP** (12 kW US Split-Phase Off-Grid / Luxpower, 2 MPPTs, smart load & generator, 15 writable settings)
  - **Direct 16S LiFePO4 BMS:** **RUiXU Lithi2-16**, **EG4 LL-S / WallMount** (per-cell voltages, min/max/delta mV imbalance, MOSFETs, balancing)
- **Verified Settings Write Pipeline (`opensolar-drivers` & `opensolar-hal`):**
  - Opt-in safety lock (`read_only_mode: true` by default) + per-device and per-interface gates (`UI`, `REST/WS/CLI`, `Automation`, `MQTT /set`).
  - Quiet-line `BusArbitrator` serializing polling and writes per physical bus, write-only-on-change diffing, per-register EEPROM cooldowns & daily write caps, write-then-read verification (`FC 0x06`/`0x10` → `FC 0x03`), and full SQLite audit logging.
- **Local Automation Rule Engine & PV Forecasting (`opensolar-automation`):**
  - 5-second on-device rule evaluation (zero cloud required) with AND/OR conditions (Time, US TOU period, SOC/Voltage/Temp, PV/Load/L1/L2, Grid Outage, PV Forecast), hysteresis bands, min-dwell timers, priority ordering, deduplicated enter/clear alerts, and dry-run simulation preview.
  - Per-MPPT **Open-Meteo** & **Solcast** tilted-array PV forecasting with automatic clear-sky solar-geometry offline fallback.
- **US Utility TOU, Net-Metering & Analytics:**
  - Built-in US presets (PG&E E-TOU-C, SCE TOU-D-4-9PM, NEM 2.0 1:1, Zero Export), seasonal schedules, fixed daily meter charges, Daily/Weekly/Monthly rollups, MTD/YTD comparisons, **Resample Totals** repair tool, and CSV exports.
- **Native Web & Mobile PWA (`web/`):** Offline-bundled Svelte 5 + uPlot canvas dashboard (~71 kB gzipped) with Live Power Flow SVG, drag-to-inspect kWh charts, 16S cell chart, Power & Control editor, Automation Rule Builder, Forecast & US TOU analytics, and Modbus Register Scanner.
- **Home Assistant & Self-Hosted Alerts:** Embedded Mosquitto MQTT with Home Assistant Auto-Discovery (sensors + opt-in `number`/`select` `/set` control entities) + bridge config generator, plus native **ntfy, Gotify, Telegram, Discord, and Webhook** alerting.
- **CLI Tool (`oscli`):** Live REST snapshot, WebSocket `--watch`, verified `settings` / `set [--dry-run]`, `forecast`, and raw `modbus-scan` register dumper.

## Quick Start (With Virtual RUiXU RX-12K + EG4 12000XP + 16S BMS Simulators)

```bash
# 1. Build web PWA bundle
cd web && npm install && npm run build && cd ..

# 2. Build Rust binaries (opensolarpi, opensolar-sim, oscli)
cargo build --workspace

# 3. Terminal 1: Start virtual Modbus TCP hardware simulators
./target/debug/opensolar-sim

# 4. Terminal 2: Start OpenSolarPi daemon (with demo diurnal history & starter rules)
./target/debug/opensolarpi --seed-demo-history

# 5. Terminal 3: Inspect & control via CLI or open http://localhost:8080
./target/debug/oscli metrics -t "total/*"
./target/debug/oscli settings
./target/debug/oscli set inverter_1 work_mode 1 --dry-run
./target/debug/oscli forecast
./target/debug/oscli modbus-scan --host 127.0.0.1 --port 15020 --space holding --start 16384 --count 48
```

## Raspberry Pi Deployment (Docker Compose)

```bash
cd deploy
docker compose up -d --build
```

For native systemd installation on Raspberry Pi OS Lite (`arm64`), install [`deploy/opensolarpi.service`](./deploy/opensolarpi.service) and [`deploy/99-opensolarpi.rules`](./deploy/99-opensolarpi.rules).

## Licensing

- **Edge Daemon, HAL, Drivers, YAML Profiles, Simulators & `oscli`:** Apache-2.0
- **Remote Relay Server & Multi-Site Portal (`relay/`, Phase 3):** AGPL-3.0
