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

use super::{sunspec, PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Enphase";
/// Model.
pub const MODEL: &str = "IQ Battery 5P";
/// Full display name.
pub const NAME: &str = "Enphase IQ Battery 5P";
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

/// Honest support level: documented SunSpec-via-gateway, unverified.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "SunSpec via IQ Gateway (port 502, unit 1); gateway Modbus must be enabled remotely by Enphase Support; battery model 802 at chain-discovered offset; unverified by live scan";

/// Register table: the SunSpec Common Model block (see `sunspec`).
pub const REGISTERS: &[Register] = sunspec::COMMON_REGISTERS;

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "enphase",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_HOLDING,
    pack_access: PackAccess::NotOnPackBus,
    rtu: None,
    charge: None,
    soc_addr: None,
    voltage_addr: None,
    current_addr: None,
    power_addr: None,
    pack_count_addr: None,
    temp_addr: None,
    cycles_addr: None,
    inverter: None,
};
