//! BYD Battery-Box HVL / APX (honourable mention).
//!
//! Support level: `Support::ViaInverter` — BC Hydro-listed; CAN/RS485
//! via a compatible inverter (SolarEdge etc.). No named Vancouver
//! retail or installer channel was found in the research, and no
//! vendor-published battery Modbus register map was found.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/byd_battery_box.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::byd::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "BYD";
/// Family.
pub const FAMILY: &str = "Battery-Box HVL / APX";
