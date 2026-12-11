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

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Eguana";
/// Family.
pub const FAMILY: &str = "Evolve LFP / Max";
/// Full display name.
pub const NAME: &str = "Eguana Evolve LFP / Max";
/// Capacities, kWh.
pub const CAPACITIES_KWH: &[f32] = &[14.0, 28.0];
/// Maker: Calgary.
pub const HQ: &str = "Calgary, AB";

/// Honest support level: stub — comms undocumented.
pub const SUPPORT: Support = Support::Stub;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "comms not publicly documented as Modbus (RS485 energy meter; IEEE 2030.5 in utility testing only) — needs vendor doc or live scan";

/// Register map: empty. No vendor Modbus register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "eguana",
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
