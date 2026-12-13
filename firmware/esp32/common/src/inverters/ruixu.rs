//! RUiXU RX-12K — the panel's designed-for inverter (SAJ H2 family).
//!
//! Support level: `Support::Documented` — the register map below is
//! transcribed from the stanus74 Home Assistant SAJ H2 integration
//! (github.com/stanus74/home-assistant-saj-h2-modbus, MIT:
//! `register_overview.md` + `modbus_readers.py` decode maps), but no
//! live scan has verified it against a real RX-12K, so it is
//! unverified. The SAJ vendor Modbus protocol PDF itself was not
//! publicly retrievable, so the integration is the best available
//! stand-in for its contents — a secondary source, not a vendor
//! document. See `~/workspace/ruixu-manuals/register-map-report.md` §3.
//!
//! This map REPLACES the previous state of this file (empty table, "no
//! address invented"): the repo's old YAML map conflicted with the SAJ
//! H2 map on nearly every address (old PV1 at 0x4006-0x4008 is a fault
//! message in the SAJ map; old "gen auto-start/stop SOC" at 0x3622/
//! 0x3623 are charge-schedule registers). Do NOT restore the old
//! addresses. Only a live scan settles which map the RX-12K's firmware
//! actually speaks.
//!
//! Caveat: the SAJ H2 units the community documents are the 3-6 kW EU
//! single-phase units (230 V, 2 MPPT, high-voltage battery); the RX-12K
//! is a 12 kW split-phase 120/240 V unit with a 48 V battery and 4
//! MPPTs. The protocol family is shared, but the exact firmware
//! variant is unconfirmed — hence every address here is "SAJ H2 proxy
//! — needs live-scan confirmation", not verified RUiXU fact.
//!
//! Generator: there is NO Modbus generator register in any document.
//! The RX-12K manual (§5.7, §6.4.7) describes generator start/stop as
//! a physical GEN dry-contact relay (NO/NC on the COM board) driven by
//! the inverter's own settings menu (Gen Charge Start/Stop SOC or
//! voltage). The compile-time lock in `model::safety::
//! GEN_CONTROL_VERIFIED` stays `false`; Start/Stop stays LOCKED. The
//! gateway never touches a generator register, because none exists.
//!
//! Open questions the live scan must settle (register-map-report.md §4):
//! - Baud: repo says 9600; one SAJ template says 115200. Try 9600 first.
//! - Battery current (0x406A) / power (0x406D, 0x40A6) sign: not printed
//!   in the integration. Direction flag 0x4096 (-1 = discharging) may
//!   disambiguate. The gateway decodes the values as-is; if the scan
//!   shows the sign is opposite to the +charging convention, the fix is
//!   a sign flip here, not a new address.
//! - Split-phase mapping: R ≈ L1, S ≈ L2; T-phase registers should read
//!   0xFFFF/absent. Verify live.
//! - PV current scale: the integration decodes PV1-4 current with
//!   factor 1 (raw amps); confirm against live data.
//! - RS485 pinout: the manual names the METER_RS485 port but prints no
//!   pinout. Read it off the physical comm PCB.
//!
//! Poll identity: the RX-12K is the inverter channel — Channel A
//! (UART1) on the P4 slint port, and slave `SLAVE_ID` on the single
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

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/inverters/ruixu_rx12k_saj_h2.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::inverters::ruixu::{
    INVERTER_ADDRS, NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "RUiXU";
/// Model.
pub const MODEL: &str = "RX-12K";
/// OEM family (the RX-12K is an SAJ H2).
pub const OEM: &str = "SAJ H2";
/// Continuous AC rating, kW.
pub const RATING_KW: f32 = 12.0;
/// DC bus class, V (48 V system; the pack nominal is 51.2 V).
pub const NOMINAL_V: f32 = 48.0;

/// Slave id of the RX-12K on the shared RS485 bus (S3 CrowPanel).
/// PLACEHOLDER from the build schematic — the Phase 3 scan confirms
/// it. (The P4 slint port polls the inverter on its own Channel A and
/// does not hardcode a slave id yet.)
pub const SLAVE_ID: u8 = 1;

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
