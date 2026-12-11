//! EG4 — LifePower4 / LL-S / PowerPro (retail + installer).
//!
//! Support level: `Support::ViaInverter` — CAN and RS485 are on the
//! battery with selectable closed-loop protocols, but EG4 does NOT
//! publish a battery Modbus register map, so the battery is read
//! through a paired inverter, not polled directly.
//!
//! What IS known (research, citing vendor/forum sources): CAN and
//! RS485 on the battery; selectable closed-loop protocols (P01-EG4
//! RS485, EG4/LUX CAN, P03-SLK Sol-Ark, etc.; master address 1,
//! protocol change at address 64); RS485 Modbus at 9600 baud is
//! documented for battery-to-battery / inverter comms. The published
//! Modbus document found is for the *inverter* (EG4 18kPV-12LV Modbus
//! RTU Protocol), not the battery BMS — EG4 treats the battery
//! registers as unpublished. Cabin Depot research confirms the same
//! split: local CAN/RS485 closed-loop plus PC "BMS Tools" over RS485,
//! with the vendor Modbus document covering EG4/LuxPower inverters.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

use super::{BusConfig, PackAccess, Parity, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "EG4";
/// Models sold locally.
pub const MODELS: &[&str] = &[
    "LifePower4 48V 100Ah (5.12 kWh) rack",
    "LL-S 48V 100Ah rack",
    "PowerPro / WallMount 280Ah 14.3 kWh (Indoor and All-Weather)",
    "WallMount Indoor 100Ah 5.12 kWh",
];
/// Full display name.
pub const NAME: &str = "EG4 LifePower4 / LL-S / PowerPro";
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Rack capacity, kWh.
pub const RACK_KWH: f32 = 5.12;
/// Wall-mount capacity, kWh.
pub const WALLMOUNT_KWH: f32 = 14.3;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";

/// Closed-loop protocol ids the battery offers (P01-EG4 RS485,
/// EG4/LUX CAN, P03-SLK Sol-Ark, ...).
pub const PROTOCOLS: &[&str] = &["P01-EG4 RS485", "EG4/LUX CAN", "P03-SLK Sol-Ark"];
/// Master address for the battery link.
pub const MASTER_ADDRESS: u8 = 1;
/// Address at which the closed-loop protocol is changed.
pub const PROTOCOL_CHANGE_ADDRESS: u8 = 64;
/// RS485 Modbus baud documented for battery/inverter comms.
pub const RS485_BAUD: u32 = 9600;

/// Honest support level: ports present, no battery map.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "CAN/RS485 closed-loop to a paired inverter; EG4 publishes no battery Modbus register map — read via the inverter";

/// Register map: empty. EG4 publishes no battery Modbus register map.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "eg4",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_INPUT,
    pack_access: PackAccess::NotOnPackBus,
    rtu: Some(BusConfig {
        baud: RS485_BAUD,
        parity: Parity::Unknown,
        stop_bits: None,
    }),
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
