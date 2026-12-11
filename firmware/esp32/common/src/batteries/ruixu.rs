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

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/ruixu_rxlfp48100.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::ruixu::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "RUiXU";
/// Model.
pub const MODEL: &str = "RX-LFP48100";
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
