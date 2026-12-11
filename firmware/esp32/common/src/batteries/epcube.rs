//! Canadian Solar EP Cube — modular all-in-one with Smart Gateway.
//!
//! Support level: `Support::ViaInverter` — the datasheet lists Wi-Fi,
//! Ethernet, RS485, CAN, IO and the Smart Gateway spec lists Modbus
//! RTU/TCP, RS485, CAN, but NO vendor-published Modbus register map
//! for third-party monitoring was found. The gateway is the monitoring
//! path (EP Cube app / cloud). Treat "Modbus" here as gateway/inverter
//! interfacing, not a published open map.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Canadian Solar";
/// Family.
pub const FAMILY: &str = "EP Cube";
/// Full display name.
pub const NAME: &str = "Canadian Solar EP Cube";
/// Models sold locally.
pub const MODELS: &[&str] = &[
    "EP Cube (Hybrid NA) 9.9–19.9 kWh",
    "EP Cube 2.0 (UL-S-*G) 5–40 kWh, modular 5 kWh blocks",
];
/// Chemistry.
pub const CHEMISTRY: &str = "LFP";

/// Honest support level: gateway speaks Modbus on paper, no map.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "Smart Gateway lists Modbus RTU/TCP; no vendor-published register map — watch this one, the hardware path exists";

/// Register map: empty. No vendor Modbus register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "epcube",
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
