//! MidNite Solar Powerflo5 — 48 V rack battery (Cabin Depot).
//!
//! Support level: `Support::ViaInverter` — CAN + RS485 + RS232,
//! Pylontech-protocol closed-loop, published charge parameters, but
//! NO MidNite-published register map or CAN frame document found.
//! Pylontech's CAN protocol is widely implemented by third parties,
//! but that is not a vendor map for this battery.
//!
//! Published charge parameters (Cabin Depot listing): absorb 56.4 V,
//! float 54.0 V.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/midnite_battery.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::midnite::CHARGE_TABLE;
pub use open_solar_esp32_profiles::batteries::midnite::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "MidNite Solar";
/// Model.
pub const MODEL: &str = "Powerflo5";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";
/// Closed-loop protocol.
pub const CLOSED_LOOP: &str = "Pylontech-protocol closed-loop";
