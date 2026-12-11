//! RUiXU RX-LFP48100 — the reference pack.
//!
//! Support level: `Support::Documented` — the register map below is
//! transcribed from the vendor-published PACE BMS Modbus Protocol for
//! RS485 V1.3 (2017-06-27), §4.1 "Data acquisition", but no live scan
//! has verified it against a real RX-LFP48100 pack, so it is unverified.
//! Whether the pack actually speaks standard PACE_MODBUS or a RUiXU
//! variant is unconfirmed (the Phase 3 live scan settles it).
//!
//! The reference install is 10 × RX-LFP48100 = 51.2 kWh at 51.2 V
//! nominal (`model::BANK_KWH`, `model::PACK_COUNT`). The model crate
//! already carries the pack voltage centre the UI minis use
//! (`PACK_MINI_CENTRE_V` = 53.0 V).
//!
//! Sources (cited, not invented):
//! - PACE BMS Modbus Protocol for RS485 V1.3 (2017-06-27), §4.1 —
//!   vendor-published. Transport: Modbus RTU, 9600 baud, 8N1, slave 1
//!   by default, 0-based addressing, FC 0x03 read. Pack current is
//!   POSITIVE while charging, negative while discharging (printed in
//!   the document — the opposite of the Deye battery-power convention).
//! - Cross-check: the repo's SOK profile (`sok.rs`) transcribes the
//!   same document and matches it exactly.
//! - RUiXU RX-LFP48100 Communication Guide (PDF),
//!   dealer.ruixubattery.com — DIP-selected protocols, charge voltages.
//! - Cabin Depot batteries collection (researched 10 Dec 2026) —
//!   pricing, heated variant, bundles, exclusive Canadian distributor.
//! - Top-10 research report §"RUiXU — RX-LFP48100 / Lithi2-16".
//!
//! The previous map in this file (voltage/current swapped, SOC scale
//! 0.1, cycles at 6, cell voltages at 16-31) conflicted with the vendor
//! document on every point that matters and was replaced 2026-12-10
//! (see register-map-report.md §5.1). Do NOT restore it.
//!
//! Pack access stays `ViaMaster`: the packs are polled through the
//! Pack 1 BMS master on the pack bus (per the firmware gateway design).
//! How the master exposes packs 1-10 (unit IDs / addressing) is not
//! printed in the PACE document's excerpts checked — the live scan
//! confirms it. The 150/160/170 string registers (version / serials)
//! in the SOK module are ESPHome-derived, not in the vendor doc
//! excerpt, so they are NOT in this table.

use super::{BusConfig, PackAccess, Parity, Profile, RegKind, Register, Support};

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

/// Honest support level: documented from the vendor protocol, unverified.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "register map from PACE-BMS-Modbus-Protocol-for-RS485-V1.3 §4.1 (vendor-published), unverified by live scan — pack may speak standard PACE or a RUiXU variant";

/// Read-only registers (FC03) from the PACE V1.3 protocol, §4.1.
/// "Len 2" in the doc is 2 bytes = 1 register; addresses are the
/// doc's own. Current is positive while charging.
pub const REGISTERS: &[super::Register] = &[
    Register {
        addr: 0,
        count: 1,
        kind: RegKind::I16,
        name: "Current",
        unit: "A",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 1,
        count: 1,
        kind: RegKind::U16,
        name: "Voltage of pack",
        unit: "V",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 2,
        count: 1,
        kind: RegKind::U16,
        name: "State of charge",
        unit: "%",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 3,
        count: 1,
        kind: RegKind::U16,
        name: "SOH",
        unit: "%",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 4,
        count: 1,
        kind: RegKind::U16,
        name: "Remain capacity",
        unit: "Ah",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 5,
        count: 1,
        kind: RegKind::U16,
        name: "Full capacity",
        unit: "Ah",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 6,
        count: 1,
        kind: RegKind::U16,
        name: "Design capacity",
        unit: "Ah",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 7,
        count: 1,
        kind: RegKind::U16,
        name: "Charging cycles count",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 9,
        count: 1,
        kind: RegKind::U16,
        name: "Warning flag",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 10,
        count: 1,
        kind: RegKind::U16,
        name: "Protection flag",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 11,
        count: 1,
        kind: RegKind::U16,
        name: "Status/Fault flag",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 12,
        count: 1,
        kind: RegKind::U16,
        name: "Balance status",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 15,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 1",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 16,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 2",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 17,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 3",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 18,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 4",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 19,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 5",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 20,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 6",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 21,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 7",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 22,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 8",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 23,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 9",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 24,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 10",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 25,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 11",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 26,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 12",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 27,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 13",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 28,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 14",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 29,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 15",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 16",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 31,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 1",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 32,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 2",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 33,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 3",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 34,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 4",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 35,
        count: 1,
        kind: RegKind::I16,
        name: "MOSFET temperature",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 36,
        count: 1,
        kind: RegKind::I16,
        name: "Environment temperature",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
];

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
    poll_fc: crate::modbus::FC_READ_HOLDING,
    pack_access: PackAccess::ViaMaster,
    rtu: Some(BusConfig {
        baud: 9600,
        parity: Parity::None,
        stop_bits: Some(1),
    }),
    charge: None,
    soc_addr: Some(2),
    voltage_addr: Some(1),
    current_addr: Some(0),
    power_addr: None,
    pack_count_addr: None,
    temp_addr: Some(31),
    cycles_addr: Some(7),
    inverter: None,
};
