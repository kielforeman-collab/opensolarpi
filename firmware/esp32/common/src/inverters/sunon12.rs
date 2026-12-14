//! RUiXU SUNON 12 — Sumry-family GES48120 platform.
//!
//! Support level: `Support::Documented` — the register map is the
//! Sumry-family map from open sources (see below), but no live scan
//! has verified it against a real SUNON 12, so it is unverified.
//!
//! Identity (Dec 13, 2026 audit, superseding the Dec 10 Deye proxy):
//! SolarAssistant's official docs list the SUNON 7.2 / SUNON 12 as
//! connecting via USB type B selecting "Sumry" as the inverter model,
//! and the SUNON 12 datasheet matches the GES48120M250-500XP(-PLUS)
//! family point for point while contradicting the Deye
//! SUN-12K-SG01LP1 on phase topology, MPPT count, charge current, IP
//! rating, weight and ports. GES48 manufacturer of record is
//! Guangdong Ruihan Electronics; Sumry/Easun/Anenji/POWLAND/Tingen/
//! RUiXU are badges on the same platform/protocol family. The old
//! 69-metric Deye SG01LP1 proxy map would read garbage or silence on
//! this hardware and is gone; actual Deye support remains the daemon
//! profile `deye_sunsynk_solark_15k.yaml` (no panel Deye brand until
//! real Deye hardware verifies one). Panels that stored the old
//! picker key `"deye"` migrate to `"sunon12"` in
//! `selection::BrandSelection::from_keys`.
//!
//! Sources (cited, not invented — open/community, no vendor protocol
//! PDF): SolarAssistant RUiXU SUNON USB-B + POWLAND/Tingen GES-500
//! pages; RUiXU SUNON12 User Manual V1.2 (identity/specs, CH340T
//! USB-B, dry-contact generator); robgt978 + ogry Easun-SMG-II-11Kw
//! forks (dual-MPPT map: load 254-256, battery 277-281, PV1 351-353,
//! PV2 389-391, output 605-607, settings 601-707, rated 691);
//! syssi/esphome-smg-ii (SMG II map: AC/PV charge current 233/234);
//! GridEon Easun/Sumry/Anenji guide (9600 8N1, address 1, FC03).
//! Full provenance + per-metric generation/collision flags live in
//! the YAML header — the YAML is the source of truth.
//!
//! Sign conventions (Sumry): battery power (279) and battery current
//! (278) are POSITIVE while CHARGING — the canonical convention
//! directly, so the YAML carries no `invert_sign` (the Deye proxy
//! needed it; that sign-bug class is gone with it).
//!
//! Honest dashes: no documented register exists in open Sumry maps
//! for per-leg L1/L2 splits, generator power/V/A/freq, smart-load,
//! bus volts, serial/versions, BMS limits or daily/total counters
//! (702's scale/unit is unclear, so it is not a metric) — those
//! slots stay "—", never zeros. Settings are documented registers
//! only, read-only display; there is no write path.
//!
//! Generator: there is NO Modbus generator register in any document.
//! The SUNON manual (§5.4.3.2) describes generator start/stop as a
//! physical GEN dry-contact relay driven by the inverter's EMS
//! settings. The compile-time lock in
//! `model::safety::GEN_CONTROL_VERIFIED` stays `false`; Start/Stop
//! stays LOCKED.
//!
//! Transport: Modbus RTU, 9600 8N1, address 1, holding registers,
//! FC 0x03. Pi daemon via USB-B (internal CH340T ttyUSB, NOT
//! isolated, conflicts with the WiFi dongle — manual warns to
//! disconnect WiFi + battery comms); panels via isolated RS485 on
//! the COM port (brown pair pins 7/8, CAN on 4/5 — but some RX-LFP
//! batches put battery CAN on 7/8, never assume the battery side).
//! RS485 and USB-B carry identical metrics per SolarAssistant.
//! See docs/WIRING.md for the connection guide + live-scan table.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/inverters/sunon12_sumry_ges48120.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::inverters::sunon12::{
    INVERTER_ADDRS, NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name (the badge on the unit).
pub const BRAND: &str = "RUiXU";
/// Model (Sumry-family GES48120 platform).
pub const MODEL: &str = "SUNON 12";
/// Continuous AC rating, kW.
pub const RATING_KW: f32 = 12.0;
/// DC bus class, V (48 V system; the pack nominal is 51.2 V).
pub const NOMINAL_V: f32 = 48.0;

/// Slave id of the SUNON 12 on the RS485 bus: Modbus address 1 per
/// the Sumry sources. The live scan confirms it before trusting it.
pub const SLAVE_ID: u8 = 1;

/// Inverter card title on the clean-room UI.
pub const INVERTER_CARD_TITLE: &str = "INVERTER - SUNON 12";
/// Inverter subscreen header on the wireframe UI.
pub const INVERTER_HEADER: &str = "INVERTER · SUNON 12";
/// "SUMRY GES48120 · 12 KW" — inverter subscreen model line.
pub const OEM_RATING: &str = "SUMRY GES48120 · 12 KW";
/// "SUMRY GES48120 FAMILY · 12 KW" — inverter subscreen family line.
pub const OEM_FAMILY_RATING: &str = "SUMRY GES48120 FAMILY · 12 KW";
