//! RUiXU RX-LFP48100 — the reference pack.
//!
//! Support level: `Support::ViaInverter` — CAN + RS485 closed-loop to
//! a paired inverter, but NO battery-direct Modbus register map or CAN
//! frame list is published, so the pack is read through the inverter,
//! not polled directly. This module is fully populated from the
//! existing model data plus the research (Cabin Depot section, which
//! cites the RUiXU RX-LFP48100 Communication Guide).
//!
//! The reference install is 10 × RX-LFP48100 = 51.2 kWh at 51.2 V
//! nominal (`model::BANK_KWH`, `model::PACK_COUNT`). The model crate
//! already carries the pack voltage centre the UI minis use
//! (`PACK_MINI_CENTRE_V` = 53.0 V).
//!
//! Sources (cited, not invented):
//! - RUiXU RX-LFP48100 Communication Guide (PDF),
//!   dealer.ruixubattery.com — DIP-selected protocols, charge voltages.
//! - Cabin Depot batteries collection (researched 10 Dec 2026) —
//!   pricing, heated variant, bundles, exclusive Canadian distributor.
//! - Top-10 research report §"RUiXU — RX-LFP48100 / Lithi2-16".

use super::{PackAccess, Profile, Support};

/// Brand name.
pub const BRAND: &str = "RUiXU";
/// Model.
pub const MODEL: &str = "RX-LFP48100";
/// Full display name.
pub const NAME: &str = "RUiXU RX-LFP48100";
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Capacity, Ah.
pub const CAPACITY_AH: u16 = 100;
/// Packs in the reference install (10 × 5.12 kWh = 51.2 kWh).
pub const PACKS_PER_SYSTEM: usize = 10;
/// Heated variant: charges to −25 °C.
pub const HEATED_MODEL: &str = "RX-LFP48100-H";
/// Wall/floor-mount sibling: 16 kWh / 314 Ah, touchscreen.
pub const LITHI2_MODEL: &str = "Lithi2-16";
/// Lithi2-16 capacity, kWh.
pub const LITHI2_KWH: f32 = 16.0;
/// Lithi2-16 capacity, Ah.
pub const LITHI2_AH: u16 = 314;

/// Honest support level: closed-loop via inverter, no battery map.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "CAN/RS485 closed-loop to a paired inverter; no CAN frame list or Modbus register map published — monitor via the inverter";

/// Register map: empty on purpose. No vendor Modbus register map for
/// the battery itself could be found — the published Communication
/// Guide covers DIP-selected inverter protocols and charge voltages,
/// not a polling map. Do NOT fill this in from a community protocol
/// without a cited vendor doc or a live scan.
pub const REGISTERS: &[super::Register] = &[];

/// Inverter protocols selectable by DIP switch (18+; the guide names
/// Sol-Ark, Victron, EG4, Schneider, SMA, Luxpower, Growatt and
/// more). The Lithi2-16 manual lists CAN for Victron/SMA/Sol-Ark/
/// Solis/Deye/Growatt/Schneider and RS485 for MPP/Voltronic/OutBack.
pub const DIP_PROTOCOLS: &[&str] = &[
    "Sol-Ark",
    "Victron",
    "EG4",
    "Schneider",
    "SMA",
    "Luxpower",
    "Growatt",
    "Solis",
    "Deye",
    "MPP",
    "Voltronic",
    "OutBack",
];

/// Published charge voltages for the Sol-Ark pairing (RUiXU
/// Communication Guide, via the Cabin Depot research): float 54.6 V,
/// absorption 56.0 V. No equalization voltage is published for
/// LiFePO4 (there is none — equalization is a lead-acid stage).
pub const CHARGE_FLOAT_V: f32 = 54.6;
/// Absorption voltage, V (Sol-Ark pairing).
pub const CHARGE_ABSORB_V: f32 = 56.0;

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "ruixu",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_INPUT,
    pack_access: PackAccess::ViaMaster,
    rtu: None,
    charge: None,
    soc_addr: None,
    voltage_addr: None,
    current_addr: None,
    power_addr: None,
    pack_count_addr: None,
    temp_addr: None,
    cycles_addr: None,
};
