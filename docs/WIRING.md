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

## 3. Direct 16S LiFePO4 Battery BMS (Optional Cell-Level Monitoring)

Keep the primary **CAN** cable between your battery bank and inverter for closed-loop BMS control, and connect a second USB-RS485 cable from the Raspberry Pi to the open **RS485 monitoring port** on the master pack:
- **RUiXU Lithi2-16:** Profile `ruixu_lithi2_16` (`9600 8N1`).
- **RUiXU RX-LFP48100 (rack-mount):** Profile `ruixu_rxlfp48100` (`9600 8N1`) — register map inherited from the shared RUiXU 16S map, not yet bench-verified against this pack.
- **EG4 LL-S / LifePower4 v2 / WallMount:** Profile `eg4_lls_bms` (`9600 8N1`).

## 4. Persistent USB Device Naming on Raspberry Pi

Always configure serial devices using their persistent symlink under `/dev/serial/by-id/...` (shown automatically in **Modbus Scanner → Detected Serial Interfaces**) so USB ports never swap across Pi reboots.
