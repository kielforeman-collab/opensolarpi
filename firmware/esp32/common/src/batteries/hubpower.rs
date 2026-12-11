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

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/hubpower.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::hubpower::{AGM_TABLE, CARBON_TABLE};
pub use open_solar_esp32_profiles::batteries::hubpower::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "HubPower (HUB lead-acid)";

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
