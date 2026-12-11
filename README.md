# OpenSolarPi

> **Open-source, local-first, real-time solar inverter & battery BMS monitoring and control for Raspberry Pi** — with installable remote PWA support, Home Assistant MQTT Auto-Discovery, and first-class US 120/240V split-phase support for **RUiXU RX-12K** and **EG4 12000XP**.

See [`plan.md`](./plan.md) for the full architecture and multi-phase roadmap.

## Install on a Raspberry Pi in 5 minutes

Two ways in — pick one. Both end at the same place: `http://opensolar.local:8080`.

**Option A — one command on an existing Raspberry Pi OS Lite 64-bit install:**

```bash
curl -fsSL https://raw.githubusercontent.com/kielforeman-collab/opensolarpi/main/install/install-pi.sh | sudo bash
```

It checks for 64-bit Pi OS, installs dependencies (Avahi for `opensolar.local`,
`curl`, `jq`, `udev`), downloads the latest `.deb` from GitHub Releases
(SHA-256 verified when the release publishes checksums), installs it, and
starts the service. Add `--with-mqtt` for a local Mosquitto broker, or
`--from-source` to build the `.deb` on the Pi instead (slow — 20+ min).

**Option B — flash the ready-made image:**

Flash the `opensolarpi-*.img.xz` from the latest GitHub Release with
Raspberry Pi Imager, boot, and open `http://opensolar.local:8080`.
See [`os-image/README.md`](./os-image/README.md) for first-boot notes.

**First run (both options):**

1. Open `http://opensolar.local:8080` (or `http://<pi-ip>:8080` — the
   image also serves `https://` on :443 with a self-signed certificate).
2. Create your admin password: on your home network within 24 h of first
   boot the first-run screen (`/setup`) lets you set it directly, no
   token needed — or use the one-time bootstrap token, valid 24 h:
   `/var/lib/opensolarpi/keys/admin.token` (one-command install) or
   `/opt/opensolar/data/keys/admin.token` (flashed image).
3. Add your inverter/BMS under Devices (19 built-in profiles). Writes stay
   **off** by default (`read_only_mode`) until you explicitly enable them.
4. If you flashed the image, change the well-known passwords in the
   guided setup wizard (step 2, “Secure your Pi”): OS user `opensolar`
   and the setup-hotspot password (SSH is off by default; `passwd` still
   works too).
5. No Ethernet/Wi-Fi? After 30 s the Pi opens the `OpenSolarPi-XXXX`
   setup hotspot (password `opensolarpi`) — join it, open
   `http://10.42.0.1:8080`, and configure Wi-Fi.

Logs: `journalctl -u opensolarpi.service -f`. Full install detail:
[`os-image/README.md`](./os-image/README.md) (image) and
[`install/install-pi.sh`](./install/install-pi.sh) (one-command installer).

## Key Capabilities (Phase 0 – Phase 6 Complete)

- **Whole-Homestead Off-Grid OS & Zero-Internet Resilience (`opensolar-offgrid`):**
  - **Smart Generator Auto-Start (AGS):** SOC/voltage/L1-L2 overload triggers, Quiet Hours with emergency SOC override, Bulk-Only Fuel Saver stop, warm-up/cool-down sequencing, exercise runs, oil-change hour-meter, and fuel `$/kWh` ledger.
  - **Virtual Closed-Loop CAN-Bus BMS (`can0`) & Hardware Guard:** Aggregates mixed RS485 BMS packs into live Pylontech/Luxpower CAN frames (`0x351`/`0x355`/`0x356`/`0x359`/`0x35E`) with dynamic cell-level charge tapering (`3.45V–3.55V`), `< 2°C` cold charge lockout, battery warming-pad hysteresis, live CAN sniffer, Broadcom `/dev/watchdog`, and low-voltage safe shutdown (`PRAGMA wal_checkpoint(TRUNCATE)`).
  - **Precision DC Shunt (`VE.Direct`) & Parallel Inverter Stack Diagnostics:** Victron SmartShunt / BMV-712 ASCII checksum parser, external DC MPPT support, and >15% parallel load-sharing divergence alerts.
  - **Homestead Sensors & Zero-Internet Alerting:** Local cistern water level (well-pump dump gate), propane/diesel tank runtime estimator, 1-Wire `DS18B20` battery-room probe, **Meshtastic / LoRa** mesh alerts, USB GSM SMS (`AT+CMGS`), and Raspberry Pi GPIO cabin beacon with silence control.
  - **Tiered SOC Load Shedding, Split-Phase Balancing & Opportunity Dump Loads:** Priority shedding with compressor-safe dwell timers, L1/L2 overload guard, and automatic surplus PV diversion (`SOC ≥ 92%`) to water heaters/cistern pumps.
  - **Days-of-Autonomy Forecaster, Offline Encrypted Backups & Profile Studio:** 48h projected SOC trajectory, cell sag/drift & MPPT drop-off alerts, HMAC-SHA256 encrypted `.ospbak` snapshots with 1-click UI/`oscli backup restore`, and an interactive YAML Modbus Profile Studio (`oscli profile validate`).
- **Raspberry Pi Zero 2 W – Pi 5 Ready:** Single Rust edge daemon (`opensolarpi`) using ~15–25 MB RAM with SD-card-safe 60s batched SQLite WAL persistence.
- **19 Built-In Declarative YAML Hardware Profiles (`edge/profiles/`):**
  - **12 Inverter & Standalone DC MPPT Families:** **RUiXU RX-12K** (SAJ H2), **EG4 12000XP**, **EG4 18kPV / 12kPV / FlexBOSS21 / 6000XP**, **Deye / SunSynk / Sol-Ark 15K**, **Growatt SPH/SPF**, **SRNE / PowMr / SunGoldPower**, **Voltronic / Axpert MAX**, **Solis S5/S6 Hybrid**, **GoodWe ET/EH/ES**, **Victron Venus OS / Cerbo GX**, **EPEVER Tracer AN/BN MPPT**, and **MidNite Solar Classic MPPT**.
  - **6 Direct BMS Families:** **RUiXU Lithi2-16**, **EG4 LL-S / WallMount**, **Pylontech US2000C–US5000**, **JK Inverter BMS**, **Seplos V2/V3**, and **JBD / Daly Smart BMS** (15S/16S cell voltages, imbalance mV, MOSFETs, NTC temps).
  - **Smart Meter Profile:** **Shelly Pro 3EM Modbus TCP**.
- **Verified Settings Write Pipeline (`opensolar-drivers` & `opensolar-hal`):**
  - Opt-in safety lock (`read_only_mode: true` by default) + per-device and per-interface gates (`UI`, `REST/WS/CLI`, `Automation`, `MQTT /set`).
  - Quiet-line `BusArbitrator` serializing polling and writes per physical bus, write-only-on-change diffing, per-register EEPROM cooldowns & daily write caps, write-then-read verification (`FC 0x06`/`0x10` → `FC 0x03`), and full SQLite audit logging.
- **Local Automation Rule Engine & PV Forecasting (`opensolar-automation`):**
  - 5-second on-device rule evaluation (zero cloud required) with AND/OR conditions (Time, US TOU period, SOC/Voltage/Temp, PV/Load/L1/L2, Grid Outage, PV Forecast), hysteresis bands, min-dwell timers, priority ordering, deduplicated enter/clear alerts, and dry-run simulation preview.
  - Per-MPPT **Open-Meteo** & **Solcast** tilted-array PV forecasting with automatic clear-sky solar-geometry offline fallback.
- **US Utility TOU, Net-Metering & EU/UK/AU Dynamic Spot Tariffs (`opensolar-plugins`):**
  - US TOU presets (PG&E E-TOU-C, SCE TOU-D-4-9PM, NEM 2.0 1:1, Zero Export), seasonal schedules, MTD/YTD rollups, **Resample Totals**, and CSV exports.
  - Dynamic spot market adapters for **NordPool**, **EPEX Spot**, **Octopus Agile**, and **Amber Electric** (with deterministic offline duck-curve fallback).
- **Smart Meters & Excess Solar EV Charging (`opensolar-plugins`):**
  - Local HTTP/ESPHome adapters for **Shelly Pro 3EM**, **Shelly EM**, and **Emporia Vue**.
  - **OpenEVSE**, **OCPP 1.6J**, and **V2C Trydan** EV charger control with automatic 6A–32A **Excess Solar EV Charging** current modulation protecting battery reserve SOC.
- **Remote Access — Tailscale primary (`opensolar-core` identity + providers):**
  - Offline **Pairing QR Code** + Claim Code (first-boot onboarding, LAN/SoftAP only), **1-click Tailscale / Headscale** join (interactive QR login, no auth key to paste), and **automatic 400ms LAN ↔ tailnet failover** in the PWA. The old self-hosted relay, Cloudflare Tunnel mode, and multi-site portal were removed in Phase 1c — there is no hosted fallback.
- **Native Web, iOS & Android Apps (`web/` & `mobile/`):**
  - Offline-bundled Svelte 5 + uPlot canvas dashboard (~83 kB gzipped) with Live Power Flow SVG, drag-to-inspect kWh charts, 16S cell chart, Power & Control, Automations, Forecast & TOU, Remote Portal, **Ecosystem & Pi** appliance control, and Modbus Scanner.
  - **Capacitor iOS & Android wrapper (`mobile/`)** with APNs/FCM push, mDNS LAN discovery, BLE GATT Wi-Fi provisioning, biometric write lock, and native home-screen widgets (iOS WidgetKit + Android AppWidget).
- **Flashable 64-bit Pi OS Appliance Image, `.deb` & Signed OTA (`opensolar-sys`, `os-image/`, `.github/workflows/`):**
  - CI-automated 64-bit `pi-gen` Raspberry Pi OS Lite image (`os-image/`) with volatile RAM `journald` (32 MB), Avahi `_opensolar._tcp` mDNS, zero-SSH `OpenSolarPi-XXXX` Wi-Fi SoftAP onboarding, HDMI output switcher (`disabled` / `console` / touchscreen `kiosk`), and Ed25519-signed atomic OTA updates with a 60s auto-rollback watchdog & 1-click UI restore.
- **Home Assistant, Self-Hosted Alerts & CLI (`oscli`):** Embedded Mosquitto MQTT with Home Assistant Auto-Discovery (+ opt-in `/set`), **ntfy/Gotify/Telegram/Discord/Webhook** alerting, and `oscli` local-Pi commands (LAN / tailnet URL).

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

## Raspberry Pi Self-Hosting (Docker Compose)

```bash
# Raspberry Pi Edge Appliance
cd deploy && docker compose up -d --build

```

For native systemd installation on Raspberry Pi OS Lite (`arm64`), use the
one-command installer above (`install/install-pi.sh`) — it installs the
`.deb`, which ships [`deploy/opensolarpi.service`](./deploy/opensolarpi.service)
and [`deploy/99-opensolarpi.rules`](./deploy/99-opensolarpi.rules) and creates
the `opensolar` service user. Manual install: `./deploy/build-deb.sh` then
`sudo dpkg -i dist/opensolarpi_*_arm64.deb`.

## Licensing

- **Edge Daemon, HAL, Drivers, YAML Profiles, Simulators & `oscli`:** Apache-2.0

## Credits

OpenSolarPi's LCARS themes and layouts stand on the work of the LCARS
community:

- **[TheLCARS.com](https://www.thelcars.com/)** by Jim Robertus — the
  Version 26 theme specifications. The LCARS theme palettes in
  `web/src/lib/themes/` (Classic, Picard, Voyager, Lower Decks, Lower
  Decks PADD, Nemesis Blue) use the colour values from the v26 themes,
  and the LCARS layout geometry follows the v26 specs.
- **[LCARdS Studio](https://github.com/kielforeman-collab/lcars-gui-designer)**
  — the layout designer the bundled LCARS layouts were built with; its
  own credits cover the LCARdS and lcarsde geometry references behind it.

LCARS and Star Trek are trademarks of CBS Studios Inc. OpenSolarPi is an
unofficial fan-made project, not affiliated with or endorsed by CBS or
Paramount.
