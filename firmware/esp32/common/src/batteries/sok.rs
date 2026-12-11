//! SOK SK48V100 — 48 V rack battery with a PACE BMS.
//!
//! Support level: `Support::Documented` — the register map below is
//! transcribed from the published PACE-BMS Modbus protocol V1.3, but
//! no live scan has verified it against real hardware, so it is
//! unverified.
//!
//! Source: "PACE-BMS-Modbus-Protocol-for-RS485-V1.3-20170627.pdf", as
//! reproduced in the ESPHome PACE-BMS project README
//! (https://github.com/syssi/esphome-pace-bms/blob/main/README.md),
//! which verifies the SOK 100Ah 48V Server Rack (PACE BMS P16S100A)
//! with RS485 protocol `PACE_MODBUS`.
//!
//! Transport: Modbus RTU via RS485 — use the RS485 port next to the
//! CAN bus port, and enable the protocol with `PbmsTools.exe` (System
//! Config → Inverter protocol → RS485 Protocol). The ESPHome example
//! UART config uses 9600 baud. Reads are FC03 (holding registers) in
//! the ESPHome implementation of this protocol. Each pack is its own
//! Modbus slave: the module address is DIP-selected (0x00–0x0F,
//! module ID 0–15), so a stack of packs is swept, not read through a
//! master. RJ45: pin 1 B-, pin 2 A+, pin 3 GND, pin 7 A+, pin 8 B-.
//!
//! Omitted on purpose: the RW protection-threshold block (addresses
//! 60–114 — pack/cell over/under-voltage, over-current, over/under-
//! temperature limits, balance and sleep settings) is writable
//! configuration, not telemetry. The scanner and gateway are
//! read-only, so those registers are not in the table.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/sok_pace_bms.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::sok::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "SOK";
/// Model.
pub const MODEL: &str = "SK48V100";
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Capacity, Ah.
pub const CAPACITY_AH: u16 = 100;
/// BMS model (PACE).
pub const BMS: &str = "PACE BMS P16S100A";
/// RS485 protocol name to select in PbmsTools.
pub const RS485_PROTOCOL: &str = "PACE_MODBUS";
/// First DIP-selectable module address.
pub const FIRST_SLAVE: u8 = 0x00;
/// Last DIP-selectable module address.
pub const LAST_SLAVE: u8 = 0x0F;
