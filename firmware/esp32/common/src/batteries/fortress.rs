//! Fortress Power — eFlex 5.4 / eForce / FlexTower (retail + installer).
//!
//! Support level: `Support::ViaInverter` — CAN and RS485 (Modbus) are
//! genuinely on the wire, but NO vendor-published Modbus register map
//! for direct third-party polling was found. Fortress publishes
//! inverter guides and protocol IDs, not a generic register map.
//!
//! What IS known (eFlex installation manual, Guardian hub manual):
//! "Using RS485 modbus and CAN communication", RJ45 pins 1–2 CAN1,
//! 4–5 CAN2, 7–8 RS485 A/B (Modbus); Sol-Ark / Fortress recommend CAN
//! mode, Modbus RS485 as the alternative; protocol IDs Modbus ID 5,
//! CAN ID 6; the Guardian hub lists 1× Modbus/TCP, 2× Modbus/RTU,
//! 2× CAN 2.0.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/fortress_eflex.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::fortress::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Fortress Power";
/// Models sold locally.
pub const MODELS: &[&str] = &[
    "eFlex 5.4 — 5.37 kWh, 51.2V/105Ah, rack/wall/floor-mount",
    "eForce 9.6 kWh",
    "FlexTower 16.2–21.6 kWh",
];
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.37;
/// Capacity, Ah.
pub const CAPACITY_AH: u16 = 105;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";

/// Modbus protocol ID (Fortress inverter guides).
pub const MODBUS_ID: u8 = 5;
/// CAN protocol ID (Fortress inverter guides).
pub const CAN_ID: u8 = 6;
/// RJ45 pinout: pins 1–2 CAN1, 4–5 CAN2, 7–8 RS485 A/B (Modbus).
pub const RJ45_PINS: &str = "1-2 CAN1, 4-5 CAN2, 7-8 RS485 A/B";
