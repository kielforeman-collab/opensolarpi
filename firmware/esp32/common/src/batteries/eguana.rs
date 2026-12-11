//! Eguana Evolve LFP / Max — AC-coupled, made in Calgary (honourable
//! mention).
//!
//! Support level: `Support::Stub` — Peak Saver tier (up to $5,000 BC
//! Hydro rebate, with SolarEdge), but no named Metro Vancouver
//! installer or retailer was found in the research, and comms are not
//! publicly documented as Modbus (RS485 energy meter; IEEE 2030.5 in
//! utility testing only). Nothing to implement yet.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/eguana_evolve.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::eguana::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Eguana";
/// Family.
pub const FAMILY: &str = "Evolve LFP / Max";
/// Capacities, kWh.
pub const CAPACITIES_KWH: &[f32] = &[14.0, 28.0];
/// Maker: Calgary.
pub const HQ: &str = "Calgary, AB";
