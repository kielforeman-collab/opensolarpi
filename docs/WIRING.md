# Hardware Wiring & Connection Guide

## 1. RUiXU RX-12K (11.4 kW Split-Phase Hybrid / SAJ H2)

- **Bus Architecture:** Both RJ45 Modbus ports on the RX-12K share the **same internal RS485 Modbus RTU bus** (`9600 8N1`).
- **Active Master Mode (Recommended — 1–2s Live Polling):**
  1. Unplug the factory Wi-Fi/Bluetooth dongle so the Raspberry Pi is the sole Modbus master.
  2. Connect a USB-RS485 adapter (FTDI / CH340 / CP2102) or a **Waveshare RS485-to-Ethernet** gateway to the RS485 port.
  3. Select the `ruixu_rx12k_saj_h2` profile in OpenSolarPi and run `oscli modbus-scan` to verify live registers on your firmware.
- **Passive Bus Sniffing Mode (Keep Factory Dongle):**
  - Wire a USB-RS485 adapter in parallel to the second RJ45 port and choose `passive_rs485` transport to listen without bus collisions (update rate follows the factory dongle).

## 2. EG4 12000XP (12 kW Split-Phase Off-Grid / Luxpower)

- **Direct RS485 Modbus RTU (Recommended — 1–2s Live Polling):**
  1. Unplug the factory Wi-Fi/Ethernet dongle (running both simultaneously causes RS485 master collisions).
  2. Connect your USB-RS485 adapter or Waveshare PoE RS485-to-Ethernet gateway to the internal RS485 RJ45 port:
     - **Pin 7:** RS485 B (−)
     - **Pin 8:** RS485 A (+)
     - Serial settings: `19200 8N1`, Unit ID `1`.
  3. Select the `eg4_12000xp_luxpower` profile in OpenSolarPi.

## 3. RUiXU SUNON 12 (12 kW Off-Grid / Sumry GES48120 family)

The SUNON 12 is a Sumry-family GES48120-platform machine (OEM Guangdong
Ruihan; Sumry/Easun/Anenji/RUiXU badges) — **not** a Deye. SolarAssistant
documents it connecting as "Sumry"; profile `sunon12_sumry_ges48120`
replaces the old Deye SG01LP1 proxy (every Deye address is wrong on this
hardware). Modbus RTU holding registers, FC 0x03, **9600 8N1, address
1**. Battery current/power are positive while charging. Read-only:
settings are display-only, and generator start/stop is a physical GEN
dry-contact relay driven by the inverter's EMS settings — there is no
Modbus generator register, and generator control stays locked. Every
register address is unverified until the live scan below runs on real
hardware.

Two connection options, identical metrics either way (SolarAssistant
documents RS485 cable, USB-B and WiFi dongle as providing the same
metrics/control on GES models):

- **USB-B (Pi daemon):** the SUNON's USB-B port is an internal **CH340T**
  USB-to-serial chip (manual §4.4.6 names it) presenting as a plain
  serial port (`/dev/ttyUSB*`, mainline `ch341` driver, VID:PID
  `1a86:7523`). This is the SolarAssistant-proven setup for a Pi in the
  same cabinet. Caveats: it is **not isolated** — USB ground ties the Pi
  ground to inverter comms ground — and it **conflicts with the WiFi
  dongle**: the manual warns to disconnect the WiFi module and battery
  comms while using USB (shared internal UART bus). Use the persistent
  `/dev/serial/by-id/...` symlink (§5) so the port survives reboots.
- **Isolated RS485 (ESP panels, or anything remote/separately
  earthed):** the COM port carries the identical Sumry Modbus map.
  Panels keep isolated RS485 — USB host + CH340 on the ESP32 would be
  non-isolated and is not supported.
  - **Pinout trap:** the SUNON COM port expects **CAN on pins 4/5** and
    **RS485 on the brown pair, pins 7/8** — but some RX-LFP battery
    batches put battery **CAN on pins 7/8** (with a labelled RUiXU
    cable for the battery link). Never assume the battery side matches
    the inverter side; check which cable/batch you have before wiring.

Per-leg L1/L2 splits, generator power/V/A/freq, smart-load, bus volts,
serial/versions, BMS limits and daily/total counters have no
documented register in open Sumry maps — those display slots show
honest dashes, never zeros, until a scan or a better map lands.

### One-pass live scan (Sumry vs Deye, hardware-gated)

9600 8N1, address 1, FC03, via USB-B (`ttyUSB`) or RS485; compare
against the inverter HMI values. Any three Sumry rows matching the HMI
kills the Deye hypothesis definitively; `691 = 12000` plus
`277 ≈ 512` (51.2 V) alone is near-proof. Also dump 200–720 to hunt
per-leg, generator, smart-load and counter registers against known
HMI values.

| Read | Sumry expectation | Deye expectation |
|---|---|---|
| 201 | operation mode 0–6 | control-mode setting value |
| 254–256 | load W / VA / % matching HMI | unassigned |
| 277–281 | batt V×10 / A×10 / W / SOC% / DCDC °C | unassigned |
| 351–353, 389–391 | PV1/PV2 V×10/A×10/W matching HMI | unassigned |
| 605–607 | output A×10 / V×10 / Hz×100 | unassigned |
| 691 | 12000 rated power | unassigned |
| 183/184/186/190/191 | silence/junk | batt V×100/SOC/PV1 W/batt W/A |
| 100–101 | fault bitmask (0 healthy) | total PV kWh low word |

## 4. Direct 16S LiFePO4 Battery BMS (Optional Cell-Level Monitoring)

Keep the primary **CAN** cable between your battery bank and inverter for closed-loop BMS control, and connect a second USB-RS485 cable from the Raspberry Pi to the open **RS485 monitoring port** on the master pack:
- **RUiXU Lithi2-16:** Profile `ruixu_lithi2_16` (`9600 8N1`).
- **RUiXU RX-LFP48100 (rack-mount):** Profile `ruixu_rxlfp48100` (`9600 8N1`) — register map inherited from the shared RUiXU 16S map, not yet bench-verified against this pack.
- **EG4 LL-S / LifePower4 v2 / WallMount:** Profile `eg4_lls_bms` (`9600 8N1`).

## 5. Persistent USB Device Naming on Raspberry Pi

Always configure serial devices using their persistent symlink under `/dev/serial/by-id/...` (shown automatically in **Modbus Scanner → Detected Serial Interfaces**) so USB ports never swap across Pi reboots.
