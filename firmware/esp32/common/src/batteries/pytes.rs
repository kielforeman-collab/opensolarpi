//! Pytes — V5° / V5+ / E-Box 48100R (retail).
//!
//! Support level: `Support::ViaInverter` — CAN / RS485 with
//! closed-loop CAN to Victron, Sol-Ark, Solis, Deye and others, but
//! NO vendor-published Modbus RTU register map or CAN protocol
//! document for direct third-party polling was found. Pytes publishes
//! inverter-specific CAN/RS485 wiring diagrams, not a generic Modbus
//! map. Monitoring is normally via the inverter or Pytes' Wi-Fi /
//! remote monitoring.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/pytes.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::pytes::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Pytes";
/// Models sold locally.
pub const MODELS: &[&str] = &[
    "V5° 5.12 kWh, 51.2V/100Ah, heated, rack-mount",
    "V5+ 5.12 kWh",
    "E-Box 48100R 5.12 kWh",
    "V16 / V12 / V10 and HV48100 high-voltage",
];
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Capacity, Ah.
pub const CAPACITY_AH: u16 = 100;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";

/// Closed-loop CAN partners the datasheet/manual names.
pub const CLOSED_LOOP: &[&str] = &["Victron", "Sol-Ark", "Solis", "Deye"];
