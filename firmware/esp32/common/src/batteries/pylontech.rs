//! Pylontech US5000 — 48 V rack battery (honourable mention).
//!
//! Support level: `Support::ViaInverter` — CAN/RS485, Victron-tested,
//! proprietary Pylontech protocol, no public Modbus RTU register map
//! found. Monitor via the inverter / GX Modbus TCP.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/pylontech_us5000.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::pylontech::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Pylontech";
/// Model.
pub const MODEL: &str = "US5000";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 4.8;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 48.0;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";
