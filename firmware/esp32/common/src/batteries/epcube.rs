//! Canadian Solar EP Cube — modular all-in-one with Smart Gateway.
//!
//! Support level: `Support::ViaInverter` — the datasheet lists Wi-Fi,
//! Ethernet, RS485, CAN, IO and the Smart Gateway spec lists Modbus
//! RTU/TCP, RS485, CAN, but NO vendor-published Modbus register map
//! for third-party monitoring was found. The gateway is the monitoring
//! path (EP Cube app / cloud). Treat "Modbus" here as gateway/inverter
//! interfacing, not a published open map.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/canadian_solar_ep_cube.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::epcube::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Canadian Solar";
/// Family.
pub const FAMILY: &str = "EP Cube";
/// Models sold locally.
pub const MODELS: &[&str] = &[
    "EP Cube (Hybrid NA) 9.9–19.9 kWh",
    "EP Cube 2.0 (UL-S-*G) 5–40 kWh, modular 5 kWh blocks",
];
/// Chemistry.
pub const CHEMISTRY: &str = "LFP";
