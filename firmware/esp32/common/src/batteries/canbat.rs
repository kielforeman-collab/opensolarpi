//! Canbat CLI100-48LT — heated 48 V rack battery (honourable mention).
//!
//! Support level: `Support::ViaInverter` — CAN/RS485, UL1973 /
//! UL9540A, sold direct and via Modern Outpost. Niche
//! commercial/telecom positioning; no BC Hydro listing found, and no
//! vendor-published Modbus register map found.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Canbat";
/// Model.
pub const MODEL: &str = "CLI100-48LT";
/// Full display name.
pub const NAME: &str = "Canbat CLI100-48LT";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4 (heated)";
/// Maker: Vancouver, BC company (1285 W Broadway).
pub const HQ: &str = "Vancouver, BC (1285 W Broadway)";

/// Honest support level: CAN/RS485, no published map.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "CAN/RS485; no vendor-published Modbus register map found";

/// Register map: empty. No vendor Modbus register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "canbat",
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
