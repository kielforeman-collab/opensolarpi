//! Enphase IQ Battery 5P — AC-coupled LFP modules (installer-only).
//!
//! Support level: `Support::Documented` — the battery is read through
//! the IQ Gateway's SunSpec Modbus, but no live scan has verified it
//! against real hardware, so it is unverified.
//!
//! Transport: the battery itself has no CAN / RS485 / Modbus port for
//! owners — it talks to the IQ Gateway / Envoy. Third-party monitoring
//! is via the gateway: Modbus TCP (SunSpec, port 502, usually unit 1),
//! but ONLY on Envoy-S Metered / IQ Gateway Metered, and ONLY after
//! Enphase Support enables it remotely — disabled by default, can
//! take up to 10 business days, and may need re-enabling after
//! firmware updates. A local Envoy REST API (token via Enlighten)
//! also exists. Enphase publishes no battery-level register map; the
//! SunSpec model is the public standard, and the battery model (802)
//! sits at a chain-discovered offset (see `crate::batteries::sunspec`).
//!
//! `REGISTERS` is the SunSpec Common Model block — the probe/identity
//! block, transcribed from the SolarEdge Technical Note v3.2 (the
//! SunSpec common block is the same standard on every SunSpec
//! device). The battery values themselves are read through the SunSpec
//! chain walk, not a fixed table.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/enphase_iq_battery_5p.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::enphase::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Enphase";
/// Model.
pub const MODEL: &str = "IQ Battery 5P";
/// Capacity per module, kWh.
pub const CAPACITY_KWH: f32 = 5.0;
/// Continuous power per module, kW.
pub const POWER_KW: f32 = 3.84;
/// Chemistry.
pub const CHEMISTRY: &str = "LFP";
/// Larger sibling, kWh.
pub const MODEL_10C_KWH: f32 = 10.0;

/// Modbus TCP port on the IQ Gateway.
pub const MODBUS_TCP_PORT: u16 = 502;
/// Usual Modbus unit id on the gateway.
pub const MODBUS_TCP_UNIT: u8 = 1;
/// Gateway hardware the Modbus path needs.
pub const GATEWAY_REQUIRED: &str = "Envoy-S Metered / IQ Gateway Metered";
