//! Discover Helios ESS — 51.2 V lithium (honourable mention).
//!
//! Support level: `Support::ViaInverter` — CAN/RS485 closed-loop via
//! the LYNK gateway; no public Modbus register map found.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Discover";
/// Model.
pub const MODEL: &str = "Helios ESS";
/// Full display name.
pub const NAME: &str = "Discover Helios ESS";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 16.08;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Maker HQ: Richmond, BC.
pub const HQ: &str = "Richmond, BC";

/// Honest support level: closed-loop via LYNK gateway, no map.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "CAN/RS485 closed-loop via LYNK gateway; no public Modbus register map found";

/// Register map: empty. No public Modbus register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "discover",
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
