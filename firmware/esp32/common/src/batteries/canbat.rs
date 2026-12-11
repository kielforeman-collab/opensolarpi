//! Canbat CLI100-48LT — heated 48 V rack battery (honourable mention).
//!
//! Support level: `Support::ViaInverter` — CAN/RS485, UL1973 /
//! UL9540A, sold direct and via Modern Outpost. Niche
//! commercial/telecom positioning; no BC Hydro listing found, and no
//! vendor-published Modbus register map found.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/canbat_cli100_48lt.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::canbat::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Canbat";
/// Model.
pub const MODEL: &str = "CLI100-48LT";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4 (heated)";
/// Maker: Vancouver, BC company (1285 W Broadway).
pub const HQ: &str = "Vancouver, BC (1285 W Broadway)";
