//! Pylontech US5000 — 48 V rack battery (honourable mention).
//!
//! Support level: `Support::ViaInverter` — CAN/RS485, Victron-tested,
//! proprietary Pylontech protocol, no public Modbus RTU register map
//! found. Monitor via the inverter / GX Modbus TCP.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Pylontech";
/// Model.
pub const MODEL: &str = "US5000";
/// Full display name.
pub const NAME: &str = "Pylontech US5000";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 4.8;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 48.0;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";

/// Honest support level: proprietary protocol, read via the inverter.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "CAN/RS485, Victron-tested; proprietary Pylontech protocol, no public Modbus RTU register map — monitor via inverter / GX Modbus TCP";

/// Register map: empty. No public Modbus register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "pylontech",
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
