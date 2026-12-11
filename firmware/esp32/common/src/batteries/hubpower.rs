//! HubPower lead-acid lines — HUB Carbon, HUB AGM, US Battery, HUB
//! Tubular (Burnaby, BC).
//!
//! Support level: `Support::ChargeTable` — no BMS or comms electronics
//! at all; charge voltages are published in HubPower's FAQ Q13, and
//! any voltage-based monitoring (shunt) works. The HUBLiON lithium
//! line lives in `hublion`; the Victron lithium HubPower carries lives
//! in `victron`.
//!
//! Sources (researched 10 Dec 2026, HubPower / hubpower.ca):
//! - HubPower FAQs — charger-settings table (Q13) and model tables.
//! - HUB Carbon HC6-420 product page.
//!
//! Models: HUB Carbon lead-carbon AGM (11) — HC6-220, HC6-240,
//! HC6-420 (6 V); HC12-30, HC12-50, HC12-75, HC12-100, HC12-115,
//! HC12-140, HC12-250 (12 V); HC2-1000 (2 V, 1000 Ah). Activated
//! carbon + graphene, >2,000 cycles @ 80% DOD, built for
//! partial-state-of-charge solar use. HUB AGM sealed deep-cycle (7) —
//! HBGC2-220, HBGC2-170, HBL16-420, HB27-100, HB31-120, HB4D-200,
//! HB8D-260. US Battery flooded golf-cart / deep-cycle — US8VGC-UTL
//! (8 V, 170 Ah), US8VGCHC-UTL (8 V, 183 Ah). HUB Tubular 2 V flooded
//! deep-cycle — 5 products in category (individual model names were
//! not listed in the catalogue research). Sealed AGM / Dry Cell — 87
//! products (incl. HP-series starters, Odyssey 34-78-PC1500), covered
//! as a generic AGM category — individual SKUs were not enumerated.

use super::{ChargeSetpoint, ChargeTable, PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "HubPower (HUB lead-acid)";
/// Full display name.
pub const NAME: &str = "HubPower HUB lead-acid lines";

/// HUB Carbon lead-carbon AGM models (11).
pub const CARBON_MODELS: &[&str] = &[
    "HC6-220", "HC6-240", "HC6-420", "HC12-30", "HC12-50", "HC12-75", "HC12-100", "HC12-115",
    "HC12-140", "HC12-250", "HC2-1000",
];
/// HUB AGM sealed deep-cycle models (7).
pub const AGM_MODELS: &[&str] = &[
    "HBGC2-220",
    "HBGC2-170",
    "HBL16-420",
    "HB27-100",
    "HB31-120",
    "HB4D-200",
    "HB8D-260",
];
/// US Battery flooded models (verified examples).
pub const US_BATTERY_MODELS: &[&str] = &["US8VGC-UTL (8V, 170Ah)", "US8VGCHC-UTL (8V, 183Ah)"];

/// Honest support level: no comms electronics — charge tables only.
pub const SUPPORT: Support = Support::ChargeTable;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "no BMS or comms electronics; charge voltages published in HubPower FAQ Q13 — voltage-based (shunt) monitoring only";

/// HUB Carbon lead-carbon AGM charge table (FAQ Q13: 12 V bulk/abs
/// 14.6 V, float 13.7 V).
pub const CARBON_TABLE: ChargeTable = ChargeTable {
    chemistry: "lead-carbon AGM",
    temp_comp_mv_per_c_per_cell: 0.0,
    sets: &[ChargeSetpoint {
        bank_v: 12.0,
        bulk_v: 14.6,
        absorb_v: 14.6,
        float_v: 13.7,
        equalize_v: None,
    }],
};
/// HUB AGM sealed deep-cycle charge table (FAQ Q13: 12 V bulk/abs
/// 14.7 V, float 13.6 V).
pub const AGM_TABLE: ChargeTable = ChargeTable {
    chemistry: "AGM lead-acid (sealed)",
    temp_comp_mv_per_c_per_cell: 0.0,
    sets: &[ChargeSetpoint {
        bank_v: 12.0,
        bulk_v: 14.7,
        absorb_v: 14.7,
        float_v: 13.6,
        equalize_v: None,
    }],
};

/// Register map: empty. No bus exists.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway (carbon table).
pub const PROFILE: Profile = Profile {
    brand: "hubpower",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_INPUT,
    pack_access: PackAccess::NotOnPackBus,
    rtu: None,
    charge: Some(&CARBON_TABLE),
    soc_addr: None,
    voltage_addr: None,
    current_addr: None,
    power_addr: None,
    pack_count_addr: None,
    temp_addr: None,
    cycles_addr: None,
    inverter: None,
};
