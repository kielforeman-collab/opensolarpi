# OpenSolarPi — Open-Source SolarAssistant Alternative Plan

> **Status:** Architecture & Implementation Plan (v2.0 — Design Decisions Locked)
> **Scope:** Community open-source product — lean single-home Raspberry Pi MVP architected cleanly for multi-site & community contributors
> **Flagship Phase 1 Hardware:** **RUiXU RX-12K** (11.4 kW US Split-Phase Hybrid) & **EG4 12000XP** (12 kW US Split-Phase Off-Grid) + Closed-Loop & Direct BMS (**RUiXU Lithi2-16 / RX-LFP48100**, **EG4 LL-S / WallMount**, **Pylontech**, **JK BMS**)
> **Target Compute:** Raspberry Pi **Zero 2 W (512 MB RAM)** through **Pi 5**, plus Docker on Linux `arm64`/`amd64`

---

## 0. Finalized Architectural Decisions Ledger

| Decision Area | Locked Choice | Key Implication |
| :--- | :--- | :--- |
| **Product Scope** | Community OSS product (lean single-home MVP, multi-site ready) | Clean site/user boundaries from Day 1 without blocking single-Pi simplicity |
| **Phase 1 Inverters** | **RUiXU RX-12K** (SAJ H2 LC Modbus) & **EG4 12000XP** (Luxpower Modbus) | US 120/240V split-phase (L1/L2/N, 60 Hz), 2–4 MPPTs, Generator/Smart Load first-class |
| **Battery Telemetry** | **Hybrid** — inverter closed-loop default + direct RS485/CAN BMS optional | Bank-level metrics out of the box + per-pack & per-cell voltages/imbalance when direct BMS wired |
| **Minimum Pi Spec** | **Raspberry Pi Zero 2 W (512 MB RAM)** up to Pi 5 | Strict <100 MB total runtime RAM budget; no InfluxDB/Grafana/Postgres on the Pi |
| **Hardware Transports** | USB-RS485, RS485-to-Ethernet (Waveshare / Modbus TCP), CAN, BLE, LAN dongles | Unified transport abstraction supporting serial, TCP-bridged serial, and passive bus sniffing |
| **Backend Stack** | **Rust** (`tokio` + `axum`) + **Declarative YAML** register profiles | 15–30 MB daemon RAM, zero GC pauses on RS485 timing, low-friction community device PRs |
| **Remote Access** | **Hybrid** — Self-hostable open **mTLS Reverse-Tunnel Relay** + 1-click **Tailscale / Cloudflare Tunnel** | Zero port forwarding; zero solar telemetry stored in cloud; flexible self-hosting |
| **Web & Mobile App** | **SvelteKit + Tailwind + uPlot** PWA (Phase 1–3) + **Capacitor** iOS/Android app (Phase 4) | Single UI codebase; instant PWA install + native push, mDNS discovery & BLE provisioning later |
| **Control Rollout** | **Phase 1 Read-Only** (+ register scanner/dumper) → **Phase 2 Verified Writes & Automations** | Safely validate community-mapped registers before enabling EEPROM writes |
| **Priority Integrations** | Embedded MQTT + HA Auto-Discovery, US TOU/Net-Metering + PV Forecast, Self-hosted Alerts (`ntfy`/Gotify/Telegram/Discord/SMTP/Webhook) | Immediately useful for US split-phase homes; EU/AU spot tariffs & EV chargers modularized for Phase 4 |
| **Pi Deployment** | **Docker Compose + `.deb`** in Phase 1 → **64-bit `pi-gen` SD Image** in Phase 4 | Fast developer iteration first; plug-and-play appliance image (SoftAP/BLE, HDMI kiosk, OTA rollback) once core stabilizes |
| **Open-Source License** | **Apache-2.0** (Edge, Drivers, YAML Profiles, CLI) + **AGPL-3.0** (Relay & Portal) | Frictionless hardware contributions; protects open relay ecosystem |

---

## 1. Product Vision & Feature Parity Goals

[SolarAssistant](https://solar-assistant.io/) set the benchmark for local Raspberry Pi solar monitoring with 1–2 second updates, offline resilience, Home Assistant MQTT discovery, and frictionless remote access. **OpenSolarPi** delivers full functional parity while remaining 100% open-source, self-hostable, and extensible—starting with first-class support for modern US split-phase inverters (**RUiXU RX-12K** and **EG4 12000XP**) that are under-served or locked behind cloud dongles.

| Capability | Target Specification |
| :--- | :--- |
| **Local-First Operation** | Runs 100% offline on a Raspberry Pi Zero 2 W–Pi 5; all historical telemetry stays on the device. |
| **Real-Time Telemetry** | 1–2 second polling & live streaming over WebSocket/MQTT for L1/L2 Split-Phase Grid/Load, Multi-MPPT PV, Battery Bank & Cells, Generator/Smart Load, and Pi System Health. |
| **Remote Inverter Control** | Opt-in, serialized, read-verified setting changes (work modes, TOU schedules, charge/discharge limits, grid charge toggle, generator control) with EEPROM wear protection (Phase 2). |
| **Remote App Support** | Installable PWA (iOS/Android/Desktop) + Capacitor native app with automatic LAN ↔ Cloud Relay failover, multi-site switcher, and push notifications—zero router port forwarding. |
| **Hybrid Remote Connectivity** | Self-hostable open-source mTLS Reverse-Tunnel Relay **plus** built-in 1-click **Tailscale / Headscale** and **Cloudflare Tunnel** modes. |
| **Local Automation Engine** | On-device rule-table automations combining Time, US Utility TOU periods, Battery SOC, PV Forecast, and Grid/Generator status. |
| **Ecosystem Integrations** | Embedded Mosquitto MQTT broker with Home Assistant Auto-Discovery (+ bridge config generator), REST API, WebSocket API, CLI (`oscli`), and multi-channel alerting (`ntfy`, Gotify, Telegram, Discord, SMTP, Webhooks, Push). |
| **Community Extensibility** | Declarative YAML register maps + built-in Modbus scanner/dumper CLI so contributors can add and verify new inverters/BMS models without writing Rust. |

---

## 2. System Architecture

### 2.1 High-Level End-to-End Topology

```mermaid
flowchart LR
    subgraph Hardware["Solar Hardware Layer (US Split-Phase & Global)"]
        RX["RUiXU RX-12K (SAJ H2)\nRS485 Modbus / Passive Sniff / BLE"]
        EG4["EG4 12000XP (Luxpower)\nRS485 Modbus / Waveshare Eth / LAN Dongle"]
        BMS["Battery BMS (Optional Direct)\nRUiXU Lithi2-16 / EG4 LL-S / Pylontech / JK"]
    end

    subgraph Edge["Raspberry Pi Edge Appliance (Pi Zero 2 W .. Pi 5)"]
        DAEMON["OpenSolarPi Core Daemon\n(Rust + Tokio, ~20 MB RAM)"]
        TSDB["SD-Safe Local Storage\nSQLite WAL + Gorilla TSDB"]
        MQTT["Embedded MQTT Broker\n(Mosquitto + HA Discovery)"]
        WEBUI["Bundled SvelteKit PWA\n(100% Offline Static Assets)"]
        TUNNEL["Remote Connectivity\n(mTLS Relay / Tailscale / cloudflared)"]
    end

    subgraph LocalNet["Home LAN (Works Offline)"]
        HA["Home Assistant / Node-RED"]
        LANAPP["Local Browser / Mobile App\n(mDNS opensolar.local)"]
        KIOSK["HDMI Touchscreen Kiosk (Phase 4)"]
    end

    subgraph Remote["Remote Access Layer (Self-Hostable)"]
        RELAY["OpenSolarPi Relay & Auth Server\n(Zero-Storage Proxy + Push)"]
    end

    subgraph Clients["Remote Clients (Anywhere)"]
        MOBILE["iOS / Android App (PWA + Capacitor)"]
        CLI["CLI Tool (oscli) + E2EE Remote SSH"]
    end

    RX <--> DAEMON
    EG4 <--> DAEMON
    BMS <--> DAEMON
    DAEMON <--> TSDB
    DAEMON <--> MQTT
    DAEMON --> WEBUI
    DAEMON <--> TUNNEL

    MQTT <--> HA
    WEBUI <--> LANAPP
    WEBUI --> KIOSK

    TUNNEL <== "Encrypted Outbound Tunnel\n(No Open Ports)" ==> RELAY
    RELAY <--> MOBILE
    RELAY <--> CLI
```

### 2.2 Internal Edge Daemon Architecture (Raspberry Pi)

```mermaid
flowchart TD
    subgraph HAL["Hardware Abstraction Layer (HAL)"]
        BUS["Bus Arbitrator & Transport Manager\n(USB-RS485 / Waveshare TCP / CAN / BLE / Passive Sniffer)"]
        DRV_MOD["Declarative YAML Modbus Engine\n(RUiXU RX-12K, EG4 12000XP, Deye, Growatt...)"]
        DRV_NAT["Native Protocol Drivers\n(Luxpower LAN, Pylontech, JK/JBD BMS, Voltronic)"]
        DIAG["Diagnostic Modbus Scanner & Frame Dumper"]
    end

    subgraph Core["Core Event & Control Pipeline"]
        NORM["Canonical Telemetry Normalizer\n(Split-Phase L1/L2 + Parallel Aggregation)"]
        RING["In-Memory Ring Buffer\n(1-2s Live Snapshots)"]
        WRITEQ["Verified Settings Write Pipeline (Phase 2)\n(EEPROM Guard + Quiet-Line Lock + Write-Then-Read)"]
        INTEG["Energy Integrator\n(Trapezoidal Wh, DST-Safe, US TOU Buckets)"]
        AUTO["Local Automation Rule Engine (Phase 2)\n(Time / SOC / Forecast / US TOU / Grid Outage)"]
    end

    subgraph Persist["SD-Card Safe Persistence"]
        FLUSH["Batched Flusher (60s + SIGTERM)"]
        DB["SQLite WAL (Config, Rollups, Rules, Audit)"]
        TS["Gorilla-Compressed Time-Series Chunks"]
    end

    subgraph Out["APIs, Feeds & Notifications"]
        HTTP["Axum HTTP + WebSocket Server"]
        MQTTP["MQTT Publisher & Opt-In /set Handler"]
        FEEDS["Optional Feeds\nOpen-Meteo / Solcast PV Forecast + US TOU"]
        NOTIFY["Notification Dispatcher\n(ntfy / Gotify / Telegram / Discord / SMTP / Push)"]
    end

    DRV_MOD <--> BUS
    DRV_NAT <--> BUS
    DIAG <--> BUS
    BUS --> NORM
    WRITEQ --> BUS

    NORM --> RING
    NORM --> INTEG
    NORM --> AUTO
    NORM --> MQTTP
    RING --> HTTP
    RING --> FLUSH
    INTEG --> FLUSH
    FLUSH --> DB
    FLUSH --> TS

    FEEDS --> AUTO
    AUTO --> WRITEQ
    AUTO --> NOTIFY
    HTTP --> WRITEQ
    MQTTP --> WRITEQ
```

### 2.3 Seamless Local ↔ Remote App Failover Sequence

```mermaid
sequenceDiagram
    participant App as Mobile App / PWA
    participant Pi as Raspberry Pi (LAN)
    participant Relay as OpenSolarPi Relay

    App->>App: Open site "Home Solar"
    par Fast Local Probe (400ms timeout)
        App->>Pi: GET /api/v1/health (mDNS opensolar.local or cached LAN IP)
    and Relay Readiness Check
        App->>Relay: Verify JWT & site tunnel status
    end

    alt Local Pi responds within 400ms
        App->>Pi: Direct WSS /api/v1/ws/stream (LAN latency, works offline)
    else Away from home / LAN unreachable
        App->>Relay: WSS /proxy/{site_id}/api/v1/ws/stream (Bearer JWT)
        Relay->>Pi: Forward over persistent outbound mTLS tunnel
        Pi-->>Relay: Stream 1-2s telemetry frames (never stored on relay)
        Relay-->>App: Forward live frames
    end
```

---

## 3. Flagship Phase 1 Hardware Specification

### 3.1 RUiXU RX-12K (SAJ H2 LC 11.4 kW US Split-Phase Hybrid)
- **Electrical Profile:** 120/240 V split-phase (60 Hz), 11.4 kW continuous AC output, 4 independent MPPTs (up to 17.1 kW PV), 200 A integrated transfer relay, generator input, up to 4 units in parallel.
- **Physical Bus & Contention Engineering:**
  - The RX-12K exposes two RJ45 Modbus ports that share the **same internal RS485 Modbus RTU bus**, and the factory Wi-Fi/Bluetooth dongle acts as an active Modbus master.
  - **Mode A — Active Master (Recommended, 1–2s live polling):** Unplug the factory dongle; Pi acts as sole Modbus RTU master via USB-RS485 or Waveshare RS485-to-Ethernet adapter.
  - **Mode B — Passive RS485 Bus Sniffer:** Keep the factory dongle plugged in; Pi listens passively on the parallel RJ45 port and decodes dongle request/response frames without causing bus collisions (slower update cadence dictated by dongle, read-only).
  - **Mode C — BLE Local Polling (Experimental/Fallback):** Direct Bluetooth Low Energy GATT polling from the Pi's onboard Bluetooth radio when RS485 cabling is impractical.
- **Safety & Register Validation:** Ship a built-in `oscli modbus-scan` / Web UI Diagnostic Dumper to verify firmware-specific register offsets on the user's exact RX-12K before enabling Phase 2 writes.

### 3.2 EG4 12000XP (Luxpower 12 kW US Split-Phase Off-Grid)
- **Electrical Profile:** 120/240 V split-phase (60 Hz), 12 kW battery-only output (100 A grid pass-through), 2 MPPTs (up to 24 kW PV), smart load & generator ports, up to 16 units in parallel.
- **Physical Bus & Transport Options:**
  - **Mode A — Direct RS485 Modbus RTU (Recommended, 1–2s live polling):** Connect USB-RS485 (or Waveshare PoE RS485-to-Ethernet gateway) to the internal RS485 RJ45 port (standard pins 7 = RS485B, 8 = RS485A). *Important:* Unplug the factory Wi-Fi/Ethernet dongle when using direct RS485 to avoid master bus contention and EG4 cloud rate-limit lockouts.
  - **Mode B — Local Luxpower LAN/Wi-Fi Dongle TCP:** Poll the factory dongle directly on the local LAN (TCP port 8000 binary Luxpower protocol) when users prefer not to open the wiring compartment or want to retain factory firmware updates.
- **Shared Luxpower Family Leverage:** Implementing the EG4 12000XP YAML register profile + Luxpower transport immediately unlocks compatibility (with minor model overrides) for **EG4 6000XP, 12kPV, 18kPV, FlexBOSS21**, and **Luxpower SNA/LXP** inverters.

### 3.3 Hybrid Battery BMS Architecture (Closed-Loop + Direct BMS)
- **Closed-Loop Inverter Proxy (Zero extra cables):** Reads bank SOC, voltage, current, charge/discharge current limits, and battery temperature directly from the RX-12K or EG4 12000XP BMS registers.
- **Direct BMS Connection (Optional add-on cable):** Connect a second USB-RS485 (or CAN HAT / Waveshare channel) directly to the master battery's open RS485/monitor port to unlock:
  - Individual pack telemetry (up to 16+ packs in parallel).
  - Per-cell voltages (16S LiFePO4), min/max cell, cell imbalance ($\Delta\text{mV}$), balancing flags, MOSFET states, cycle count, and granular BMS alarms/warnings.
- **Phase 1 Direct BMS Profiles:** **RUiXU Lithi2-16 / RX-LFP48100**, **EG4 LL-S / WallMount / LifePower4**, **Pylontech RS485**, and **JK Inverter BMS** (RS485 Modbus + passive parallel sniffing + BLE).
- **Combined Data Fusion:** When both inverter and direct BMS are connected, OpenSolarPi lets the user choose the authoritative source per metric (e.g., inverter for high-speed power/current + direct BMS for accurate SOC & per-cell voltages).

---

## 4. Tech Stack & Pi Zero 2 W Resource Budget

### 4.1 Target Runtime Footprint (Raspberry Pi Zero 2 W — 512 MB RAM)

| Component | Technology | Target RAM (RSS) | Rationale |
| :--- | :--- | :--- | :--- |
| **Core Edge Daemon** | **Rust** (`tokio`, `axum`, `tokio-modbus`, `tokio-serial`, `socketcan`, `btleplug`) | ~15–25 MB | Single static `aarch64` binary; deterministic RS485 framing without GC pauses |
| **Storage Engine** | **SQLite (WAL)** + embedded **Gorilla-compressed TSDB** | ~10–15 MB | Zero external DB daemon; fast chart queries (<50 ms) and minimal SD writes |
| **MQTT Broker** | **Eclipse Mosquitto** (MQTT v5) | ~5–10 MB | Industry standard for Home Assistant Discovery & Mosquitto bridge mode |
| **Web UI / PWA** | **SvelteKit + TypeScript + Tailwind + uPlot** (static embedded bundle) | 0 MB idle (served by Axum) | Offline-bundled fonts/icons; 60 FPS canvas charts on mobile without Grafana |
| **Remote Tunnel** | Built-in Rust mTLS QUIC/WSS client (or optional `tailscaled`/`cloudflared`) | ~5–10 MB (embedded) | Outbound-only; works behind Starlink, CGNAT, and cellular routers |
| **Linux OS Overhead** | 64-bit Raspberry Pi OS Lite + volatile `journald` | ~80–110 MB | Leaves >300 MB headroom on a 512 MB Pi Zero 2 W |

### 4.2 Declarative YAML Device Profiles (Community Extensibility)
To ensure community members can add or tune inverters without learning Rust, Modbus-based devices are defined in versioned YAML profiles (`edge/profiles/inverters/*.yaml`):
- Transport defaults (baud rate, parity, unit ID, max batch read length, inter-frame quiet delay ms).
- Register block definitions (input vs. holding registers, signed/unsigned 16/32-bit, byte/word swap, scale factor, bitfield decoding, enum mappings).
- Canonical metric bindings (mapping vendor registers to `inverter_1/grid_l1_voltage`, `inverter_1/pv_power_1..4`, etc.).
- Writable setting definitions (min/max bounds, allowed enum values, EEPROM cooldown seconds, verify-after-ms delay).
- Firmware version overrides and model auto-detection rules.

---

## 5. Canonical Telemetry Model & Hardware Abstraction Layer

### 5.1 Canonical Metric Namespaces (Split-Phase & Multi-Inverter Ready)
- **`total/*`:** `pv_power`, `grid_power` (+import / -export), `load_power`, `battery_power` (+charge / -discharge), `battery_state_of_charge`, `battery_voltage`, `battery_current`, `battery_temperature`, `generator_power`, `smart_load_power`, `ev_charger_power`, plus period-to-date `*_energy_kwh` and lifetime `*_lifetime_kwh`.
- **`inverter_{n}/*`:**
  - `device_mode`, `pv_power_1..4`, `pv_voltage_1..4`, `pv_current_1..4`
  - **Split-Phase / Multi-Phase AC:** `grid_voltage_l1`, `grid_voltage_l2`, `grid_voltage_l1_l2`, `grid_power_l1`, `grid_power_l2`, `grid_frequency`, `load_voltage_l1`, `load_voltage_l2`, `load_power_l1`, `load_power_l2`, `load_percentage` (plus `l3` for 3-phase inverters)
  - **Aux / Gen / Smart Load:** `gen_power`, `gen_voltage`, `gen_frequency`, `smart_load_power`, `smart_load_state`
  - **Health:** `inverter_temp_c`, `mppt_temp_c`, `dc_bus_voltage`, `fault_codes[]`, `warning_codes[]`
- **`battery_{n}/*`:** `soc`, `soh`, `voltage`, `current`, `remaining_ah`, `full_ah`, `cycles`, `cell_voltages_mv[]`, `cell_min_mv`, `cell_max_mv`, `cell_delta_mv`, `cell_temps_c[]`, `mosfet_charge`, `mosfet_discharge`, `balancing_mask`, `alarms[]`, `warnings[]`.
- **`system/*`:** `cpu_temp_c`, `cpu_load_1m`, `ram_used_pct`, `disk_used_pct`, `uptime_s`, `sd_writes_24h_mb`, `wifi_rssi_dbm`, `tunnel_status`, `tunnel_rtt_ms`.

### 5.2 Persistent Device Identity & Bus Arbitration
- **Stable Device Numbering:** USB adapters are bound by `/dev/serial/by-id/...` + inverter serial number + Modbus unit ID; Ethernet gateways by IP/MAC + unit ID. A **Device Order** UI lets users reorder, rename, or remove disconnected devices without corrupting historical series.
- **RS485 Bus Arbitrator:** Serializes all reads and writes per physical bus with configurable inter-frame quiet time, automatic CRC retry with exponential backoff, and non-blocking health state (`online` / `degraded` / `disconnected`).
- **Safe Write Pipeline (Enabled in Phase 2):**
  1. Disabled by default; requires explicit opt-in per device and per interface (UI / MQTT / REST / Automation).
  2. Validated against YAML profile bounds and current inverter firmware capability.
  3. **Write-only-on-change diffing** + **EEPROM wear guard** (per-register cooldown & daily write cap).
  4. Exclusive bus lock → write holding register(s) → settle delay → **verified read-back** → structured result (`APPLIED` / `REJECTED` / `MISMATCH`) logged to audit table.

### 5.3 Expanded Hardware Roadmap (Post-MVP)
- **Phase 1 (MVP):** RUiXU RX-12K (SAJ H2), EG4 12000XP (Luxpower), Virtual Simulators, plus Direct BMS (RUiXU Lithi2-16, EG4 LL-S, Pylontech, JK BMS).
- **Phase 2–3:** EG4 6000XP / 12kPV / 18kPV / FlexBOSS (same Luxpower engine), Deye / SunSynk / Sol-Ark (Modbus RTU/TCP + Solarman V5), Voltronic / Axpert / MPP Solar, Growatt SPF/SPH, Seplos V2/V3, JBD, Daly, Victron SmartShunt.
- **Phase 4+:** SRNE / PowMr / SunGoldPower / Anenji, Solis S5/S6, GoodWe, Victron VE.Bus, SunSpec Modbus, Shelly EM / Emporia Vue smart meters, and OpenEVSE / OCPP / V2C EV chargers.

---

## 6. Data Storage, SD-Card Protection & Energy Accounting

### 6.1 SD-Card Wear Mitigation
- **RAM Ring Buffer:** 1–2s telemetry is held in RAM and flushed in compressed binary batches every **60 seconds** (and on graceful `SIGTERM`).
- **Volatile Logging:** `journald` kept in RAM (`Storage=volatile`, capped at `32M`); daemon logs ring-buffered in memory and inspectable in the Web UI.
- **Tiered Retention (fits 5+ years easily on a 16 GB SD card):**
  - Raw 2s samples: **7 days** (~15 MB compressed)
  - 1-minute rollups (min/avg/max): **1 year** (~45 MB)
  - 15-minute rollups (min/avg/max): **10+ years** (~30 MB)
  - Daily / Monthly / Yearly energy & cost totals: **Indefinite** (<2 MB)
- **Wear Telemetry:** Tracks `/sys/block/mmcblk0/stat` daily write volume and alerts if write rates spike unexpectedly.

### 6.2 Energy Integration, US TOU & Net-Metering Accounting
- **Trapezoidal Integration:** Integrates Watt readings over exact elapsed milliseconds ($\Delta E = \frac{P_{t-1} + P_t}{2} \cdot \Delta t$) on every poll tick, separating PV, Grid Import, Grid Export, Load (L1 + L2), Battery Charge, Battery Discharge, Generator, and Smart Load.
- **US Utility TOU & Net-Metering Engine:** Supports seasonal weekday/weekend rate schedules (Off-Peak, Mid-Peak, Peak, Super-Off-Peak), import vs. export/NEM credit rates, fixed daily meter charges, and estimated monthly utility bill/savings tracking.
- **DST-Safe Rollovers & Export:** Uses IANA local timezone boundaries, offers configurable Daily/Weekly/Monthly reset for MQTT energy topics alongside monotonic `total_increasing` HA sensors, includes a **Resample Totals** repair tool, and supports 1-click **CSV Export** for any chart range or totals table.

---

## 7. User Interface & Remote App Experience

### 7.1 Core Views (Mobile-First SvelteKit PWA)
1. **Live Dashboard:** Animated power flow diagram (PV → Inverter ↔ Battery / Home Load L1+L2 / Grid / Generator / Smart Load) updating every 1–2s, KPI cards (SOC, runtime/time-to-full, today's kWh, active TOU rate tier), and active fault/warning banner.
2. **Native Interactive Charts (`uPlot`):** Synchronized power, battery, per-MPPT PV, L1/L2 leg balance, grid voltage/frequency, and temperature charts. Drag across any region to view **Min / Avg / Max + Integrated kWh**, zoom in, fullscreen landscape mode, and export CSV.
3. **Energy Totals & Savings:** Day / Week / Month / Year stacked charts, rolling totals, Month-to-Date & Year-to-Date period comparisons, self-sufficiency %, and US TOU bill savings breakdown.
4. **Battery & Cell Inspector:** Bank summary + per-pack expandable rows + real-time 16S cell voltage bar chart highlighting min/max cell, imbalance ($\Delta\text{mV}$), balancing state, and BMS alarms.
5. **Power Management & Automation (Phase 2):** Inverter settings editor, TOU work-mode schedule tables, quick-charge / generator controls, and visual **Automation Rule Table** builder with live active-rule badges and dry-run preview.
6. **Configuration & Hardware Diagnostics:** USB & LAN network scanner, live **Modbus Register Scanner / Frame Dumper**, persistent Device Order manager, MQTT/HA bridge generator, Remote Access config (Relay / Tailscale / Cloudflare), Alert Channels, Backups, and Updates.
7. **Multi-Site Switcher (Phase 3):** Single login across multiple Pis (e.g., Home RX-12K + Cabin EG4 12000XP) with live SOC/status pills and per-site RBAC (`Owner`, `Admin`, `Viewer`, `SSH`).

### 7.2 Mobile App Progression
- **Phase 1–3 (Unified PWA):** Instant "Add to Home Screen" on iOS Safari and Android Chrome with Service Worker offline shell, automatic LAN ↔ Relay endpoint switching, and Web Push / self-hosted alerts.
- **Phase 4 (Capacitor Native iOS & Android App):** Wraps the exact same SvelteKit UI with native plugins for:
  - Native **APNs / FCM Push Notifications** (critical battery low, grid outage, inverter fault, Pi offline).
  - **Local mDNS Discovery** (`_opensolar._tcp.local`) for instant LAN detection without remembering IPs.
  - **BLE Wi-Fi Provisioning** to set up a brand-new headless Pi from a phone in 60 seconds.
  - Biometric lock & compact home-screen SOC/PV widgets.

---

## 8. Automations, Forecasting, Alerts & Open APIs

### 8.1 Local Rule-Table Automation Engine (Phase 2)
Evaluated locally every 5 seconds with zero internet requirement:
- **Conditions (AND/OR):** Time of day / weekday, US TOU period (Peak/Off-Peak), Battery SOC/Voltage/Temp, PV Power, L1/L2 Load, Grid Present/Outage, Solar PV Forecast (remaining today / tomorrow kWh via **Open-Meteo** or **Solcast** configured per MPPT string azimuth & tilt).
- **Actions:** Change any writable inverter setting, toggle Smart Load / Generator start, trigger Webhook / MQTT publish, or dispatch a deduplicated alert (fires once on condition enter and optionally once on clear).
- **Guardrails:** Hysteresis bands, minimum dwell timers, rule priority ordering, dry-run simulation mode, and full execution audit log.

### 8.2 Multi-Channel Alerting (Zero Cloud Required)
- **Self-Hosted / Direct from Pi (Phase 1–2):** Built-in native dispatchers for **ntfy**, **Gotify**, **Telegram Bot**, **Discord Webhook**, **SMTP Email**, and **Generic JSON Webhooks**.
- **Mobile Push via Relay (Phase 3–4):** Web Push (PWA) and native FCM/APNs push notifications (Capacitor app), including **Pi Heartbeat Offline Alerts** (detected by the Relay when a Pi's tunnel drops for >N minutes).

### 8.3 MQTT, Home Assistant, REST, WebSocket & CLI
- **MQTT & Home Assistant:** Embedded Mosquitto broker with Home Assistant MQTT Auto-Discovery (`device_class`, `state_class`, units, LWT availability, grouped devices) plus 1-click generated Mosquitto bridge config for users with an existing HA broker.
- **REST & WebSocket API (OpenAPI 3.1):** `/api/v1/metrics`, `/api/v1/history`, `/api/v1/totals`, `/api/v1/settings`, `/api/v1/automations`, `/api/v1/forecast`, `/api/v1/tariffs`, and `/api/v1/ws/stream` — identical paths locally and through the Remote Relay.
- **CLI Tool (`oscli`):** Single static binary supporting `oscli sites`, `oscli site home metrics --watch`, `oscli modbus-scan`, verified `oscli site home set ...`, and E2EE Remote SSH (`ProxyCommand oscli ssh proxy %h`).

---

## 9. Remote Access, Security & Self-Hosting

### 9.1 Hybrid Remote Access Architecture
Users pick the remote access mode that matches their preference directly from the Pi UI:
1. **OpenSolarPi Reverse-Tunnel Relay (Recommended for App & Multi-Site):**
   - Pi initiates a persistent outbound **mTLS QUIC/WSS** tunnel to either a self-hosted Relay (`docker-compose` on any \$4–\$6/mo VPS with automatic Caddy TLS) or a future community Relay instance.
   - **Zero Telemetry Storage:** Relay only proxies live HTTPS/WSS requests between authenticated clients and the Pi; Postgres stores only accounts, site metadata, RBAC, push tokens, and Ed25519 device public keys.
   - **Device Pairing:** First boot generates an on-device Ed25519 keypair (`/data/keys/device.key`); user claims the Pi via QR code / short claim code on the local UI.
2. **1-Click Tailscale / Headscale Mode:** Built-in Pi UI workflow to join a private Tailnet for zero-VPS peer-to-peer remote access.
3. **1-Click Cloudflare Tunnel (`cloudflared`) Mode:** Paste a Cloudflare Tunnel token in the Pi UI to expose the local dashboard on a personal domain behind Cloudflare Access.
4. **Pure Offline / LAN Mode:** All remote agents disabled; 100% air-gapped operation on `http://opensolar.local`.

### 9.2 Security & RBAC
- **Local Auth:** Configurable open-LAN mode (opt-in) or local password / Passkey / API tokens.
- **Remote Auth:** Argon2id password + optional **Passkeys (WebAuthn)** & **TOTP 2FA**, short-lived JWTs, per-site RBAC (`Owner`, `Admin`, `Viewer`, independent `SSH` toggle).
- **E2EE Remote SSH:** Disabled by default, enforces **SSH key-only** on the Pi, and uses the Relay strictly as a raw TCP forwarder—the Relay never sees SSH keys or session contents.

---

## 10. Raspberry Pi Packaging, Onboarding & Safe Updates

### 10.1 Phased Packaging Strategy
- **Phase 1 (Fast Iteration):**
  - Official multi-arch `docker-compose.yml` (`linux/arm64` & `linux/amd64`) with USB/serial device passthrough and persistent `/data` volume.
  - Native `.deb` APT package with `systemd` unit files and automated `udev` serial permission rules for standard 64-bit Raspberry Pi OS Lite.
- **Phase 4 (Plug-and-Play Appliance Image):**
  - Automated CI-built **64-bit Raspberry Pi SD card `.img.xz`** via `pi-gen` (Debian Trixie/Bookworm Lite), flashable with Raspberry Pi Imager.
  - **Headless Onboarding:** Ethernet mDNS (`http://opensolar.local`) or automatic fallback after 30s to **Wi-Fi SoftAP** (`OpenSolarPi-XXXX`) + **BLE GATT Provisioning** via the mobile app.
  - **HDMI Output Modes:** Switchable in UI between **Disabled**, **Console**, and **Touchscreen Kiosk Mode** (7"/10" wall display).
  - **Signed OTA Updates & Automatic Rollback:** Ed25519-verified versioned bundles under `/opt/opensolar/versions/{semver}/` with atomic symlink swap; systemd watchdog checks `/api/v1/health` within 60s and auto-rolls back on failure. UI also offers 1-click **"Restore previous version"**.

---

## 11. Monorepo Structure

```text
opensolarpi/
├── edge/                          # Rust Raspberry Pi daemon (Apache-2.0)
│   ├── crates/
│   │   ├── opensolar-core/        # Canonical split-phase/3P schema, event bus, energy & US TOU integrator
│   │   ├── opensolar-hal/         # USB-RS485, Waveshare TCP, CAN, BLE, passive sniffer & bus lock
│   │   ├── opensolar-drivers/     # Declarative YAML Modbus engine + Luxpower LAN / BMS native drivers
│   │   ├── opensolar-storage/     # SQLite WAL + Gorilla compressed TSDB + SD wear monitor
│   │   ├── opensolar-automation/  # Local rule-table engine, Open-Meteo/Solcast forecast & TOU schedules
│   │   ├── opensolar-mqtt/        # Mosquitto integration, HA Auto-Discovery & /set handler
│   │   ├── opensolar-api/         # Axum REST + WebSocket server + embedded SvelteKit static UI
│   │   ├── opensolar-tunnel/      # Outbound mTLS relay client, E2EE SSH forwarder, Tailscale/cf helpers
│   │   └── opensolar-sys/         # Pi Wi-Fi/SoftAP/BLE/HDMI/OTA rollback manager (Phase 4)
│   └── profiles/                  # Community YAML register maps (Apache-2.0)
│       ├── inverters/             # ruixu_rx12k_saj_h2.yaml, eg4_12000xp_luxpower.yaml ...
│       └── batteries/             # ruixu_lithi2_16.yaml, eg4_lls.yaml, jk_bms_modbus.yaml ...
├── web/                           # Unified SvelteKit + TypeScript + Tailwind + uPlot PWA
├── mobile/                        # Capacitor iOS & Android wrapper + native plugins (Phase 4)
├── relay/                         # Self-hostable Rust Relay, Auth, RBAC & Push server (AGPL-3.0)
├── cli/                           # `oscli` CLI tool + Modbus register scanner/dumper (Apache-2.0)
├── simulators/                    # Virtual RUiXU RX-12K, EG4 12000XP & 16S BMS simulators
├── deploy/                        # Docker Compose (Pi + x86), .deb packaging & systemd units
├── os-image/                      # `pi-gen` 64-bit Raspberry Pi SD card image builder (Phase 4)
└── docs/                          # Wiring pinouts (RX-12K, 12000XP), Modbus maps, API OpenAPI
```

---

## 12. Phased Implementation Roadmap

### Phase 0: Foundation, Canonical Schema & Hardware Simulators (Weeks 1–2)
- [x] Initialize Rust Cargo workspace, SvelteKit web workspace, and cross-compilation CI (`x86_64` + `aarch64` Raspberry Pi).
- [x] Finalize canonical split-phase/3-phase telemetry schema and YAML Modbus profile specification (`opensolar-core`).
- [x] Build **Virtual Hardware Simulators** (`ruixu-rx12k-sim`, `eg4-12000xp-sim`, `lfp-16s-bms-sim`) over virtual serial PTY + Modbus TCP so end-to-end testing runs locally and in CI without physical hardware.

### Phase 1: MVP Read-Only Edge Appliance for RUiXU RX-12K & EG4 12000XP (Weeks 3–6)
- [x] Build HAL transports: USB-RS485 (persistent `/dev/serial/by-id`), Waveshare RS485-to-Ethernet (Modbus TCP & RTU-over-TCP), passive RS485 bus sniffer, and Luxpower local LAN dongle TCP.
- [x] Ship verified read-only profiles for **RUiXU RX-12K** and **EG4 12000XP** (split-phase L1/L2, 2–4 MPPTs, grid/gen/smart-load, closed-loop battery) + direct BMS drivers (**RUiXU Lithi2-16**, **EG4 LL-S**, **Pylontech**, **JK BMS**).
- [x] Ship `oscli modbus-scan` and Web UI **Diagnostic Register Dumper** to safely capture and verify live register maps on real RX-12K / 12000XP firmware.
- [x] Implement RAM ring buffer, 60s batched SQLite WAL + Gorilla TSDB, trapezoidal energy integrator, and SD wear counter.
- [x] Implement embedded Mosquitto **MQTT + Home Assistant Auto-Discovery** (+ bridge config generator) and self-hosted alert channels (`ntfy`, Gotify, Telegram, Discord, SMTP, Webhook).
- [x] Build MVP SvelteKit PWA: Live Split-Phase Power Flow Dashboard, uPlot interactive charts (drag-to-inspect min/avg/max + kWh), Battery Cell Inspector, and Hardware Configuration UI.
- [x] Ship **Docker Compose** and **`.deb` package** verified on a Raspberry Pi Zero 2 W (512 MB RAM) and Pi 4/5.

### Phase 2: Verified Bidirectional Control, Automations, US TOU & Forecasting (Weeks 7–10)
- [x] Implement Verified Settings Write Pipeline (opt-in safety lock, EEPROM wear guard, quiet-line bus arbitration, write-then-read verification, audit log).
- [x] Add writable setting definitions for **RUiXU RX-12K** and **EG4 12000XP** (work modes, grid/solar charge limits, TOU timer schedules, generator/smart-load thresholds).
- [x] Build Power Management UI and Local **Automation Rule Table Engine** (hysteresis, dwell timers, dry-run mode).
- [x] Add **US Utility TOU & Net-Metering** tariff engine, **Open-Meteo / Solcast** per-MPPT PV forecasting, full Totals/Comparison analytics, Resample Totals, and CSV export.
- [x] Enable opt-in MQTT `/set` and REST/WebSocket control endpoints.

### Phase 3: Hybrid Remote Access, Multi-Site Portal & PWA Remote App (Weeks 11–14)
- [x] Build self-hostable **OpenSolarPi Relay Server** (outbound mTLS tunnel, zero-storage HTTP/WS/SSH proxy, Postgres Auth/Passkeys/2FA/RBAC, multi-site directory, Pi offline heartbeat alerts, Web Push).
- [x] Implement Pi QR/claim-code pairing and **1-click Tailscale & Cloudflare Tunnel** UI integration.
- [x] Implement automatic **LAN ↔ Relay failover** in the SvelteKit PWA and Multi-Site Switcher (`Owner` / `Admin` / `Viewer` / `SSH`).
- [x] Ship `oscli` remote commands (`sites`, `metrics --watch`, `set`, and E2EE `ssh` `ProxyCommand`).

### Phase 4: Native Mobile App, Flashable Pi OS Image & Ecosystem Expansion (Weeks 15–20)
- [x] Package **Capacitor iOS & Android App** with native APNs/FCM push, local mDNS Pi discovery, BLE Wi-Fi provisioning, and home-screen widgets.
- [x] Build CI-automated **64-bit `pi-gen` Raspberry Pi SD Card Image** (volatile logs, Wi-Fi SoftAP + BLE onboarding, HDMI touchscreen kiosk mode, Ed25519-signed OTA updates with 60s auto-rollback watchdog).
- [x] Expand YAML driver catalog: Deye/SunSynk/Sol-Ark, Voltronic/Axpert, Growatt, SRNE/PowMr/SunGoldPower, Solis, GoodWe, Victron, JBD/Daly/Seplos BMS.
- [x] Add modular plugins for EU/AU dynamic spot tariffs (NordPool, EPEX, Octopus, Amber), Smart Meters (Shelly EM, Emporia Vue), and EV Chargers (OpenEVSE, OCPP, V2C).

### Phase 5: Off-Grid Autonomy, Generator Intelligence & Zero-Internet Resilience (Weeks 21–26)
- [x] **Smart Generator Auto-Start (AGS), Fuel & Maintenance Manager:**
  - Multi-trigger AGS state machine: low battery SOC, under-load pack voltage, sustained L1/L2 overload assist, cold-weather charge assist, and scheduled exercise runs (e.g., 15 min every 14 days).
  - **Quiet Hours Enforcement** (hard block overnight with critical emergency SOC override), warm-up/cool-down sequencing, and **Bulk-Only Fuel Saver** (stop generator at 80–85% SOC so solar finishes slow LiFePO4 absorption).
  - Output control via inverter dry-contact Modbus registers (RUiXU RX-12K / EG4 12000XP / 18kPV / Deye) plus local Raspberry Pi GPIO / Shelly dry-contact relay support.
  - Runtime hour-meter, oil-change & filter maintenance countdowns, fuel consumption log, and generated `$/kWh` cost tracking.
- [x] **Virtual Closed-Loop CAN-Bus BMS Aggregator & Cold-Weather Battery Guard (`SocketCAN`):**
  - Aggregate heterogeneous RS485 BMS packs (RUiXU Lithi2-16, EG4 LL-S, JK BMS, Seplos, Pylontech, JBD/Daly) into a single virtual **Pylontech / Luxpower CAN (`can0`)** closed-loop feed to the inverter.
  - **Cell-Level Dynamic Charge Current Limiting (CCL/DCL):** Smoothly taper charge current & target voltage as any cell approaches `3.50 V` to prevent sudden off-grid BMS high-voltage disconnect (HVD) blackouts.
  - **Cold-Weather LiFePO4 Protection & Pad Heater Control:** Block charging below `2°C`, automatically energize 12V/48V/AC battery warming pads until `8°C`, and coordinate pre-heating before PV or generator bulk charge.
- [x] **Autonomous Off-Grid Load Shedding, Split-Phase Balancing & Opportunity Dump Loads:**
  - **Tiered SOC Load Shedding:** Shed non-essential circuits (inverter Smart Load port + local Shelly/Tasmota/Modbus relays) across configurable SOC tiers (`40%` → `25%` → `15%`) with hysteresis and compressor-safe minimum on/off dwell timers.
  - **Split-Phase L1/L2 Imbalance & Overload Guard:** Detect single-leg overload (`|L1 − L2|` or leg > 90% rated capacity) and warn or shed heavy circuits before an off-grid inverter overload trip.
  - **Surplus PV Opportunity Dump Loads:** Automatically divert excess solar once `SOC ≥ 92%` into water heaters, cistern/well pumps, thermal storage, or EV charging instead of curtailing roof PV.
- [x] **Off-Grid Days-of-Autonomy Forecaster, Battery/MPPT Diagnostics & Offline USB Backups:**
  - **Days-of-Autonomy & Deficit Planner:** Combine rolling local load curves with clear-sky / Open-Meteo 48–72h PV forecasts to project *"Hours until Reserve SOC"* and *"Estimated next generator run"*.
  - **Off-Grid Hardware Health Diagnostics:** 30/90/365-day cell imbalance drift, cell voltage sag under heavy surge loads, real discharged Ah capacity calibration, MPPT string drop-off (MC4/fuse/shading) alerts, and heatsink thermal rise (clogged fan filter) alerts.
  - **100% Offline Encrypted USB/NAS Backups:** Scheduled `SQLite VACUUM INTO` + config + Ed25519 key snapshots written to a local USB thumb drive or LAN NAS with 1-click disaster restore onto a fresh SD card.

### Phase 6: Whole-Homestead Off-Grid OS, Hardware Resilience & Zero-Internet Alerting (Weeks 27–32)
- [ ] **Precision DC Shunt, External MPPT & Parallel Inverter Stack Fusion:**
  - Native **Victron SmartShunt / BMV-712 (`VE.Direct`)** coulomb-counter integration for drift-free SOC across mixed/DIY battery banks, plus standalone DC MPPT drivers (**Victron SmartSolar**, **EPEVER Tracer**, **MidNite Classic**) merged into live site PV totals.
  - **Parallel Stack Load-Sharing Diagnostics:** Monitor 2–6 parallel inverters (e.g., dual RUiXU RX-12K / dual EG4 12000XP) and alert when unit-to-unit load current diverges >15% (early warning for loose busbar lugs, failing breakers, or cable resistance mismatch).
- [ ] **Homestead Water, Fuel Tank & Environmental Sensors (100% Local):**
  - Local sensor adapters for **ultrasonic cistern water level**, **propane/diesel generator tank gauges**, **1-Wire `DS18B20`** battery-room temperature probes, **I2C `BME280`** barometer/temp, and local **ESPHome** HTTP endpoints.
  - Closed-loop integration with Phase 5: **Cistern-Aware Dump Loads** (only divert surplus PV to well pump while cistern `< 90%`) and **Tank-Aware AGS** (project *"Remaining Generator Runtime Hours"* from live fuel tank gallons and alert `< 20%`).
- [ ] **Zero-Internet Off-Grid Alerting (LoRa / Meshtastic, USB SMS Modem & Cabin Beacon):**
  - **Meshtastic / LoRa Bridge** (serial / local HTTP) broadcasting critical off-grid alarms (*Generator Failed to Start*, *Battery < 15%*, *Freezing Battery Room*, *Inverter Fault*) over 915/868 MHz mesh without internet or cell towers.
  - **USB Cellular SMS (`AT+CMGS`)** fallback + **Raspberry Pi GPIO Local Annunciator** (status LED / audible cabin buzzer with silence button).
- [ ] **Live `SocketCAN` (`AF_CAN`) Hardware Loop, Broadcom Watchdog & Low-Voltage Safe Shutdown:**
  - Native Linux `AF_CAN` (`can0`) 1 Hz transmitter & bus-off recovery loop pushing live Pylontech/Luxpower CAN frames (`0x351`/`0x355`/`0x356`/`0x359`/`0x35E`), plus live CAN bus frame sniffer in the Web UI.
  - **Hardware Watchdog (`/dev/watchdog`)** auto-recovery for hung Pis + **Critical Low-Voltage Safe Shutdown** (`SQLite WAL checkpoint` + clean poweroff before battery bank LVD blackout).
- [ ] **1-Click `.ospbak` Disaster Restore Wizard & Interactive Modbus Profile Studio:**
  - **1-Click Encrypted Backup Restore** in the Web UI and `oscli backup restore` to recover SQLite history, `AppConfig`, and Ed25519 `device.key` onto a fresh Raspberry Pi SD card in under 2 minutes.
  - **Interactive Modbus Profile Studio** turning live register scans into validated, PR-ready YAML profiles without hand-editing raw YAML.

---

## 13. Testing Strategy & Risk Mitigation

### 13.1 Automated Testing Layers
- **Protocol Golden Tests:** Unit tests against captured real-world Modbus RTU/TCP, Luxpower LAN, and BMS byte frames (CRC validation, signed/unsigned scaling, split-phase power sign conventions).
- **End-to-End Simulator CI:** Docker Compose stack running Edge Daemon + Virtual RX-12K & 12000XP + Mosquitto + Relay, testing 2s streaming, energy integration across simulated DST midnight, verified writes, automation triggers, and LAN ↔ Relay failover.
- **Pi Zero 2 W Endurance Soak:** 72-hour test verifying RSS memory stays <100 MB, SD writes remain minimal, and graceful recovery from USB unplugs, corrupted RS485 frames, and abrupt power loss.

### 13.2 Key Risks & Mitigations

| Risk | Impact | Mitigation |
| :--- | :--- | :--- |
| **RUiXU RX-12K / EG4 12000XP firmware register differences** | High | Read-only Phase 1 + built-in Modbus register scanner/dumper; firmware-version overrides in YAML profiles before enabling Phase 2 writes. |
| **RS485 bus collisions with factory Wi-Fi dongles** | High | Clear wiring docs per inverter + automatic collision/CRC-error detection + support for passive bus sniffing (RX-12K) and local LAN dongle TCP (12000XP). |
| **EEPROM wear from misconfigured automations** | Critical | Opt-in write gate, write-only-on-change diffing, per-register cooldowns, daily write caps, and read-after-write verification. |
| **SD card corruption on power loss** | High | Volatile `journald`, 60s batched SQLite WAL + Gorilla flushes, SD write monitoring, and scheduled backup export. |
| **512 MB RAM pressure on Pi Zero 2 W** | Medium | Single static Rust binary + embedded compressed TSDB + zero Grafana/InfluxDB; automated RSS regression checks in CI. |

---

## 14. Licensing & Open-Source Governance

- **Edge Daemon, HAL, Drivers, YAML Profiles, Simulators & `oscli` CLI:** **Apache-2.0** — permissive licensing to encourage community contributors, DIYers, and hardware vendors to contribute and maintain inverter/BMS profiles.
- **Remote Relay Server & Multi-Site Portal (`relay/`):** **AGPL-3.0** — 100% free to self-host and modify, while ensuring commercial hosted derivatives contribute improvements back to the open-source community.
