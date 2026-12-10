//! RUiXU RX-12K — the panel's designed-for inverter (SAJ H2 family).
//!
//! Support level: `Support::DesignedFor` — this is the inverter the
//! light monitor is built for, but its register map is UNVERIFIED and
//! the UI runs on demo data only. Nothing in here is a live reading.
//!
//! Register map: UNKNOWN until the Phase 3 live scan (PLAN.md §8).
//! `REGISTERS` is deliberately empty — no address in this file is
//! invented, and no register goes in until the scan records the real
//! map in the repo (PLAN.md Q5). The generator start/stop registers
//! are unknown too (PLAN.md Q4): the compile-time lock in
//! `model::safety::GEN_CONTROL_VERIFIED` stays `false` until the scan
//! proves them, so Start/Stop stays LOCKED.
//!
//! Poll identity: the RX-12K is the inverter channel — Channel A
//! (UART1) on the P4 muse port, and slave `SLAVE_ID` on the single
//! shared RS485 bus on the S3 CrowPanel. The slave id is a
//! placeholder from the build schematic, not a scanned fact: the
//! Phase 3 scan confirms it (the S3 probe tries 1 first, then falls
//! back to a full scan).
//!
//! The demo ticker (`crate::demo`) produces sample data for this
//! system — solar, load, battery and generator values shaped like a
//! 12 kW RX-12K install — so the screens show plausible numbers
//! until live data exists. The labels below are the display strings
//! the Rust screens use for this inverter (the Slint screens carry
//! the same strings as literals — Slint cannot import Rust consts).

use super::{Register, Support};

/// Brand name.
pub const BRAND: &str = "RUiXU";
/// Model.
pub const MODEL: &str = "RX-12K";
/// OEM family (the RX-12K is an SAJ H2).
pub const OEM: &str = "SAJ H2";
/// Full display name.
pub const NAME: &str = "RUiXU RX-12K";
/// Continuous AC rating, kW.
pub const RATING_KW: f32 = 12.0;
/// DC bus class, V (48 V system; the pack nominal is 51.2 V).
pub const NOMINAL_V: f32 = 48.0;

/// Honest support level: designed-for, register map unverified.
pub const SUPPORT: Support = Support::DesignedFor;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "designed-for, register map unverified, demo data only — needs Phase 3 live scan";

/// Slave id of the RX-12K on the shared RS485 bus (S3 CrowPanel).
/// PLACEHOLDER from the build schematic — the Phase 3 scan confirms
/// it. (The P4 muse port polls the inverter on its own Channel A and
/// does not hardcode a slave id yet.)
pub const SLAVE_ID: u8 = 1;

/// Register map: unknown until the Phase 3 live scan. Empty on
/// purpose — no invented addresses (PLAN.md Q5).
pub const REGISTERS: &[Register] = &[];

// Display strings the Rust screens use for this inverter. These are
// the exact strings the screens showed before the move — the move
// changes where the string lives, not what the screen shows.

/// Inverter card title on the clean-room UI (AGC + S3 CrowPanel).
pub const INVERTER_CARD_TITLE: &str = "INVERTER - RX-12K";
/// Inverter subscreen header on the wireframe UI.
pub const INVERTER_HEADER: &str = "INVERTER · RX-12K";
/// "SAJ H2 · 12 KW" — inverter subscreen model line.
pub const OEM_RATING: &str = "SAJ H2 · 12 KW";
/// "SAJ H2 FAMILY · 12 KW" — inverter subscreen family line.
pub const OEM_FAMILY_RATING: &str = "SAJ H2 FAMILY · 12 KW";
