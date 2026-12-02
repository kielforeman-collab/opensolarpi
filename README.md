# OpenSolarPi

> **Open-source, local-first, real-time solar inverter & battery BMS monitoring and control for Raspberry Pi** — with installable remote PWA support, Home Assistant MQTT Auto-Discovery, and first-class US 120/240V split-phase support for **RUiXU RX-12K** and **EG4 12000XP**.

See [`plan.md`](./plan.md) for the full architecture and multi-phase roadmap.

## Key Capabilities (Phase 0 + Phase 1 MVP)

- **Raspberry Pi Zero 2 W – Pi 5 Ready:** Single Rust edge daemon (`opensolarpi`) using ~15–25 MB RAM with SD-card-safe 60s batched SQLite WAL persistence.
- **Declarative YAML Hardware Profiles (`edge/profiles/`):**
  - **RUiXU RX-12K** (11.4 kW US Split-Phase Hybrid / SAJ H2, 4 MPPTs, L1/L2 grid & load)
  - **EG4 12000XP** (12 kW US Split-Phase Off-Grid / Luxpower, 2 MPPTs, smart load & generator)
  - **Direct 16S LiFePO4 BMS:** **RUiXU Lithi2-16**, **EG4 LL-S / WallMount** (per-cell voltages, min/max/delta mV imbalance, MOSFETs, balancing)
- **Unified Hardware Transports:** Direct USB-RS485 (`/dev/serial/by-id/...`), Waveshare RS485-to-Ethernet (**Modbus TCP** & **RTU-over-TCP**), and passive RS485 bus listening.
- **Native Web & Mobile PWA (`web/`):** Offline-bundled Svelte 5 + uPlot canvas dashboard (~58 kB gzipped!) with live 2s Power Flow SVG, drag-to-inspect kWh charts, 16S cell chart, US TOU savings ledger, and built-in **Modbus Register Scanner**.
- **Home Assistant & Self-Hosted Alerts:** Embedded Mosquitto MQTT with Home Assistant Auto-Discovery + generated bridge config, plus native **ntfy, Gotify, Telegram, Discord, and Webhook** alerting.
- **CLI Tool (`oscli`):** Live REST snapshot, WebSocket `--watch`, and raw `modbus-scan` register dumper.

## Quick Start (With Virtual RUiXU RX-12K + EG4 12000XP + 16S BMS Simulators)

```bash
# 1. Build web PWA bundle
cd web && npm install && npm run build && cd ..

# 2. Build Rust binaries (opensolarpi, opensolar-sim, oscli)
cargo build --workspace

# 3. Terminal 1: Start virtual Modbus TCP hardware simulators
./target/debug/opensolar-sim

# 4. Terminal 2: Start OpenSolarPi daemon (with demo diurnal history)
./target/debug/opensolarpi --seed-demo-history

# 5. Terminal 3: Inspect via CLI or open http://localhost:8080
./target/debug/oscli metrics -t "total/*"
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
