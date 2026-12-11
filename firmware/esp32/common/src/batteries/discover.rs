//! Discover Helios ESS — 51.2 V lithium (honourable mention).
//!
//! Support level: `Support::ViaInverter` — CAN/RS485 closed-loop via
//! the LYNK gateway; no public Modbus register map found.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/discover_helios_ess.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::discover::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Discover";
/// Model.
pub const MODEL: &str = "Helios ESS";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 16.08;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Maker HQ: Richmond, BC.
pub const HQ: &str = "Richmond, BC";
