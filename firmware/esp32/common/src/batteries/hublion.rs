//! HUBLiON — HubPower's own lithium line (Burnaby, BC).
//!
//! Support level: `Support::ViaInverter` for the rackmount (CAN/RS485
//! fitted, closed-loop available, no published map) and
//! `Support::ChargeTable` in practice for the enclosed models
//! (Bluetooth app only — the published charge values below are the
//! integration surface). One module, one headline level: the 48 V
//! rackmount is the panel-relevant model, so the headline is
//! `ViaInverter` and the enclosed charge table rides along.
//!
//! Sources (researched 10 Dec 2026, HubPower / hubpower.ca):
//! - HUB-51.2V-100-LFP-RMH datasheet (PDF) — CAN/RS485 fitted.
//! - HUBLiON Installation & Operation Manual v2 (Dec 2025) — charge
//!   settings: 12.8 V bulk/abs 14.5–14.6 V, float 13.7 V; 25.6 V
//!   29.0–29.2 V, float 27.4 V; 51.2 V 58.0–58.4 V, float 54.8 V.
//!   The manual itself recommends a shunt-based monitor for SOC.
//! - HubPower FAQs — Bluetooth app, charger-settings table.
//!
//! Discrepancy (research): the FAQ Q13 table gives HUB LION 51 V as
//! bulk 56.8 V / absorption 58.4 V / float 57.6 V — the manual's
//! values are used here, and the research recommends confirming with
//! HubPower.
//!
//! RMH detail: 51.2 V, 100 Ah, 5.12 kWh, 19″ × 20.9″ × 5.5″, 97 lbs,
//! Tier-1 LFP prismatic cells, ≥6,000 cycles @ 90% DOD, 10–15 yr
//! design life, embedded heating, UL1973 and UL9540A, 10-year
//! warranty, parallel up to 16 modules per string (up to 7 strings).
//! CAN + RS485 hardware exists (plus RS-232C, external CAN port,
//! cascade terminals, dry contact, IoT port, remote upgrade
//! capability) and "closed loop communications available" — but the
//! datasheet gives no pinout, baud rate, CAN IDs or register table,
//! and no Modbus register map or CAN protocol document was found on
//! hubpower.ca or via web search. A buyer needing third-party
//! monitoring must request the protocol document from HubPower before
//! purchase; it may exist behind a dealer/support request — not
//! confirmed either way.
//!
//! Register map: empty on purpose — nothing to implement until a
//! vendor doc is found and cited or a live scan records the real map.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/hublion.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::hublion::ENCLOSED_TABLE as ENCLOSED_CHARGE_TABLE;
pub use open_solar_esp32_profiles::batteries::hublion::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "HUBLiON (HubPower)";
/// Rackmount model.
pub const MODEL_RMH: &str = "HUB-51.2V-100-LFP-RMH";
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Capacity, Ah.
pub const CAPACITY_AH: u16 = 100;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";
/// Max modules in parallel per string.
pub const MAX_PER_STRING: u8 = 16;
/// Max strings.
pub const MAX_STRINGS: u8 = 7;

/// Enclosed HUBLiON models (Bluetooth app only — charge table).
pub const ENCLOSED_MODELS: &[&str] = &[
    "HUB-51.2V-100-LFP-8D (48V 100Ah enclosed 8D case, heated)",
    "HUB-51.2V-105-LFP (48V 105Ah golf cart, heated)",
    "HUB-25.6V-200-LFP-8D (24V enclosed 8D case)",
    "HUB-12.8V-20-LFP",
    "HUB-12.8V-30-LFP-U1",
    "HUB-12.8V-40-LFP-U1",
    "HUB-12.8V-50-LFP-22NF",
    "HUB-12.8V-100-LFP-24",
    "HUB-12.8V-100-LFP-CT",
    "HUB-12.8V-150-LFP-31",
    "HUB-12.8V-200-LFP",
    "HUB-12.8V-314-LFP",
    "HUB-12.8V-300-LFP-8D",
    "HUB-12.8V-400-LFP-TUV",
    "HUB-12.8V-400-LFP-8D",
];
