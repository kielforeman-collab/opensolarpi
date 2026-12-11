//! BYD Battery-Box HVL / APX (honourable mention).
//!
//! Support level: `Support::ViaInverter` — BC Hydro-listed; CAN/RS485
//! via a compatible inverter (SolarEdge etc.). No named Vancouver
//! retail or installer channel was found in the research, and no
//! vendor-published battery Modbus register map was found.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "BYD";
/// Family.
pub const FAMILY: &str = "Battery-Box HVL / APX";
/// Full display name.
pub const NAME: &str = "BYD Battery-Box HVL / APX";

/// Honest support level: via a compatible inverter, no battery map.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "CAN/RS485 via a compatible inverter; no vendor-published battery Modbus register map found";

/// Register map: empty. No vendor Modbus register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "byd",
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
