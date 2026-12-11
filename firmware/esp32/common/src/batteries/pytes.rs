//! Pytes — V5° / V5+ / E-Box 48100R (retail).
//!
//! Support level: `Support::ViaInverter` — CAN / RS485 with
//! closed-loop CAN to Victron, Sol-Ark, Solis, Deye and others, but
//! NO vendor-published Modbus RTU register map or CAN protocol
//! document for direct third-party polling was found. Pytes publishes
//! inverter-specific CAN/RS485 wiring diagrams, not a generic Modbus
//! map. Monitoring is normally via the inverter or Pytes' Wi-Fi /
//! remote monitoring.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Pytes";
/// Models sold locally.
pub const MODELS: &[&str] = &[
    "V5° 5.12 kWh, 51.2V/100Ah, heated, rack-mount",
    "V5+ 5.12 kWh",
    "E-Box 48100R 5.12 kWh",
    "V16 / V12 / V10 and HV48100 high-voltage",
];
/// Full display name.
pub const NAME: &str = "Pytes V5° / V5+ / E-Box 48100R";
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Capacity, Ah.
pub const CAPACITY_AH: u16 = 100;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";

/// Closed-loop CAN partners the datasheet/manual names.
pub const CLOSED_LOOP: &[&str] = &["Victron", "Sol-Ark", "Solis", "Deye"];

/// Honest support level: physically connectable, officially undocumented.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "CAN/RS485 closed-loop to a paired inverter; no vendor-published Modbus register map — read via the inverter";

/// Register map: empty. No vendor Modbus register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "pytes",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_INPUT,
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
