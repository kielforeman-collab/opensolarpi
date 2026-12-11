//! Rolls Battery Engineering (Surrette Battery Co., Springhill, Nova
//! Scotia — Canadian-made since 1935) — flooded, AGM & gel lead-acid,
//! plus the separate S48 LFP STACK-LV line.
//!
//! Support level: `Support::ChargeTable` — lead-acid flooded/AGM/gel
//! cells have NO BMS, no CAN bus, no RS485, no Modbus RTU/TCP, and no
//! register map or CAN protocol document exists or could exist for
//! them. Third-party monitoring is at system level only: the
//! inverter/charger plus an external shunt / battery monitor measuring
//! bank voltage, current and temperature, plus (flooded)
//! specific-gravity readings with a hydrometer and electrolyte-level
//! checks. The published charge-voltage tables below ARE the
//! integration surface: the values a charger profile has to implement.
//!
//! Sources (cited, opened 2026-12-10):
//! - Rolls Flooded Battery Maintenance Log Book (Series 4000/4500/
//!   5000 charging tables):
//!   rollsbattery.com/wp-content/uploads/2019/10/Surrette-Maintenance-LogBook_Web.pdf
//! - Rolls AGM Charging Parameters:
//!   rollsbattery.com/wp-content/uploads/2019/11/AGM-Charging-Parameters.pdf
//! - Surrette OPzV gel datasheets (S2-450GEL, S2-825GEL) + Rolls
//!   Battery Manual gel quick-reference.
//!
//! All values at 25 °C, with 5 mV/°C/cell temperature compensation;
//! full 0–40 °C tables are in the Rolls documents. 48 V banks are
//! built, not bought: 8 × 6 V in series (8× S6 L16-HC = 48 V 445 Ah,
//! ~21.4 kWh nominal; 8× S6-460AGM-RE = 48 V 415 Ah, ~19.9 kWh).
//! Gel banks are 24 × 2 V cells in series.
//!
//! The S48-100LFP STACK-LV is a DIFFERENT line (lithium, with a BMS
//! and CAN/RS485 closed-loop) — it is covered at the bottom of this
//! module as `STACK_LV`, support `ViaInverter`. Do not confuse the two.
//!
//! Known discrepancy (research): the legacy S-605 is quoted at 468 Ah
//! @20h (Solacity) while some retailers list the current S6 L16-SC at
//! 487 Ah @20h — verify against the current Rolls datasheet before
//! quoting either figure.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/rolls.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::rolls::PROFILE_AGM as AGM;
pub use open_solar_esp32_profiles::batteries::rolls::PROFILE_FLOODED as FLOODED;
pub use open_solar_esp32_profiles::batteries::rolls::PROFILE_GEL as GEL;
pub use open_solar_esp32_profiles::batteries::rolls::{
    AGM_TABLE, FLOODED_BACKUP_TABLE, FLOODED_TABLE, GEL_TABLE,
};
pub use open_solar_esp32_profiles::batteries::rolls::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Rolls Battery Engineering";
/// Maker.
pub const MAKER: &str = "Surrette Battery Co., Springhill, Nova Scotia (since 1935)";

/// Flooded models (Series 4000 / 4500 / 5000).
pub const FLOODED_MODELS: &[&str] = &[
    "S6 L16-HC (was S-550) — 6V, 445 Ah @20h / 512 Ah @100h",
    "S6 L16-SC (was S-605) — rating discrepancy, see module docs",
    "S6 L16 — 390 Ah @20h",
    "S2 L16 (2V) — 1169 Ah @20h",
    "S12 24/27/31, S12 185 — 210 Ah",
    "S6 L16-EX (Series 4500) — 371 Ah @20h",
    "6 CS 17P 546 Ah, 6 CS 21P 683 Ah, 6 CS 25P 820 Ah, 6 CS 27P 893 Ah @20h (Series 5000)",
    "2 KS 33P 1766 Ah @20h; 8 CH 33PR (8V) 681 Ah",
];
/// AGM models (sealed, AGM-S / AGM-R).
pub const AGM_MODELS: &[&str] = &[
    "S6-460AGM-RE — 6V, 415 Ah @20h / 460 Ah @100h",
    "S6-370AGM-RE — 335 Ah",
    "S6-245AGM-RE — 220 Ah",
    "S12-230AGM-RE",
    "S2-1275AGM-RE (2V) — 1150 Ah @20h",
];
/// Gel models (OPzV VRLA, 2 V cells).
pub const GEL_MODELS: &[&str] = &["S2-450GEL", "S2-825GEL", "S12-200GEL"];
/// S6 L16-HC datasheet: recommended charge 50 A, max 85 A.
pub const S6_L16_HC_CHARGE_A: (u16, u16) = (50, 85);
/// S6-460AGM-RE datasheet: recommended charge 85 A, max 125 A.
pub const S6_460AGM_CHARGE_A: (u16, u16) = (85, 125);

/// The Rolls S48-100LFP STACK-LV is a separate lithium line: CAN +
/// RS485 closed-loop, protocol set via Rolls LFP Desktop V2 (PC,
/// RS-485-to-USB) or the LFP Connect App — configured for Victron via
/// CAN by default. Published installation guide, inverter
/// compatibility list and charge voltages (55.2–57.6 V, recommended
/// 56.0 V). Stackable to 8 per stack / 40.96 kWh. No public Modbus
/// register map or CAN frame document found.
pub mod stack_lv {
    /// Model.
    pub const MODEL: &str = "S48-100LFP STACK-LV";
    /// Capacity, kWh.
    pub const CAPACITY_KWH: f32 = 5.12;
    /// Charge voltage range, V (recommended 56.0 V).
    pub const CHARGE_V: (f32, f32, f32) = (55.2, 57.6, 56.0);
    /// Max packs per stack.
    pub const MAX_PER_STACK: u8 = 8;
    /// Max stack energy, kWh.
    pub const MAX_STACK_KWH: f32 = 40.96;
}
