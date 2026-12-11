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

use super::{RegKind, Register, Support};
use crate::batteries::{BusConfig, InverterAddrs, Parity, PvStringAddrs};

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

/// Honest support level: SAJ H2 proxy map from the community
/// integration, unverified by live scan.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "SAJ H2 proxy map from the stanus74 Home Assistant integration (SAJ vendor protocol PDF not publicly retrievable), unverified by live scan — needs Phase 3 live scan";

/// Slave id of the RX-12K on the shared RS485 bus (S3 CrowPanel).
/// PLACEHOLDER from the build schematic — the Phase 3 scan confirms
/// it. (The P4 muse port polls the inverter on its own Channel A and
/// does not hardcode a slave id yet.)
pub const SLAVE_ID: u8 = 1;

/// Register map: SAJ H2 proxy (see module docs). Addresses are the
/// 0-based holding-register addresses as printed in the stanus74
/// integration's `register_overview.md` / `modbus_readers.py`.
/// 32-bit values are high word first, matching the integration's
/// pymodbus UINT32 decode and the daemon's `u32be`.
/// Scope: this table covers the 0x4000 realtime block (through the
/// 0x40FD energy counters) plus the 0xA000 head registers (count,
/// capacity, online). The device-info block (0x8F00) and the 0x3600
/// settings block live in the YAML profile only — the daemon reads
/// device-info once during detection and never writes settings from
/// firmware. The per-battery 0xA000 entries (SOC/SOH/V/I/temp/cycles
/// for batteries 1-4) are likewise YAML-only; per-pack detail comes
/// from the BMS bus, not the inverter block.
pub const REGISTERS: &[Register] = &[
    // Working mode + fault message + temperatures (0x4004-0x4016).
    Register { addr: 0x4004, count: 1, kind: RegKind::U16, name: "Inverter working mode", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4005, count: 2, kind: RegKind::U32, name: "Fault message 1", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4007, count: 2, kind: RegKind::U32, name: "Fault message 2", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4009, count: 2, kind: RegKind::U32, name: "Fault message 3", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x400F, count: 1, kind: RegKind::U16, name: "Error count", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4010, count: 1, kind: RegKind::I16, name: "Inverter temperature", unit: "°C", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4011, count: 1, kind: RegKind::I16, name: "Environment temperature", unit: "°C", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4012, count: 1, kind: RegKind::U16, name: "GFCI", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4013, count: 1, kind: RegKind::U16, name: "PV1 isolation resistance", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4014, count: 1, kind: RegKind::U16, name: "PV2 isolation resistance", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4015, count: 1, kind: RegKind::U16, name: "PV3 isolation resistance", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4016, count: 1, kind: RegKind::U16, name: "PV4 isolation resistance", unit: "", scale: 1.0, offset: 0.0 },
    // Grid R-phase (0x4031-0x4037).
    Register { addr: 0x4031, count: 1, kind: RegKind::U16, name: "Grid R voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4032, count: 1, kind: RegKind::I16, name: "Grid R current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4033, count: 1, kind: RegKind::U16, name: "Grid R frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4034, count: 1, kind: RegKind::I16, name: "Grid R DC component", unit: "A", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4035, count: 1, kind: RegKind::I16, name: "Grid R power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4036, count: 1, kind: RegKind::U16, name: "Grid R apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4037, count: 1, kind: RegKind::I16, name: "Grid R power factor", unit: "", scale: 1.0, offset: 0.0 },
    // Grid S-phase (0x4038-0x403E).
    Register { addr: 0x4038, count: 1, kind: RegKind::U16, name: "Grid S voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4039, count: 1, kind: RegKind::I16, name: "Grid S current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x403A, count: 1, kind: RegKind::U16, name: "Grid S frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x403B, count: 1, kind: RegKind::I16, name: "Grid S DC component", unit: "A", scale: 1.0, offset: 0.0 },
    Register { addr: 0x403C, count: 1, kind: RegKind::I16, name: "Grid S power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x403D, count: 1, kind: RegKind::U16, name: "Grid S apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x403E, count: 1, kind: RegKind::I16, name: "Grid S power factor", unit: "", scale: 1.0, offset: 0.0 },
    // Grid T-phase (0x403F-0x4045) — expected 0xFFFF/absent on split-phase.
    Register { addr: 0x403F, count: 1, kind: RegKind::U16, name: "Grid T voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4040, count: 1, kind: RegKind::I16, name: "Grid T current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4041, count: 1, kind: RegKind::U16, name: "Grid T frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4042, count: 1, kind: RegKind::I16, name: "Grid T DC component", unit: "A", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4043, count: 1, kind: RegKind::I16, name: "Grid T power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4044, count: 1, kind: RegKind::U16, name: "Grid T apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4045, count: 1, kind: RegKind::I16, name: "Grid T power factor", unit: "", scale: 1.0, offset: 0.0 },
    // Inverter output R/S/T (0x4046-0x4054).
    Register { addr: 0x4046, count: 1, kind: RegKind::U16, name: "Inverter R voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4047, count: 1, kind: RegKind::I16, name: "Inverter R current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4048, count: 1, kind: RegKind::U16, name: "Inverter R frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4049, count: 1, kind: RegKind::I16, name: "Inverter R power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x404A, count: 1, kind: RegKind::U16, name: "Inverter R apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x404B, count: 1, kind: RegKind::U16, name: "Inverter S voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x404C, count: 1, kind: RegKind::I16, name: "Inverter S current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x404D, count: 1, kind: RegKind::U16, name: "Inverter S frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x404E, count: 1, kind: RegKind::I16, name: "Inverter S power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x404F, count: 1, kind: RegKind::U16, name: "Inverter S apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4050, count: 1, kind: RegKind::U16, name: "Inverter T voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4051, count: 1, kind: RegKind::I16, name: "Inverter T current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4052, count: 1, kind: RegKind::U16, name: "Inverter T frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4053, count: 1, kind: RegKind::I16, name: "Inverter T power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4054, count: 1, kind: RegKind::U16, name: "Inverter T apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    // Off-grid output R/S/T (0x4055-0x4066) — the load the house sees off-grid.
    Register { addr: 0x4055, count: 1, kind: RegKind::U16, name: "Off-grid R voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4056, count: 1, kind: RegKind::U16, name: "Off-grid R current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4057, count: 1, kind: RegKind::U16, name: "Off-grid R frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4058, count: 1, kind: RegKind::I16, name: "Off-grid R DVI", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4059, count: 1, kind: RegKind::U16, name: "Off-grid R power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x405A, count: 1, kind: RegKind::U16, name: "Off-grid R apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x405B, count: 1, kind: RegKind::U16, name: "Off-grid S voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x405C, count: 1, kind: RegKind::U16, name: "Off-grid S current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x405D, count: 1, kind: RegKind::U16, name: "Off-grid S frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x405E, count: 1, kind: RegKind::I16, name: "Off-grid S DVI", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x405F, count: 1, kind: RegKind::U16, name: "Off-grid S power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4060, count: 1, kind: RegKind::U16, name: "Off-grid S apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4061, count: 1, kind: RegKind::U16, name: "Off-grid T voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4062, count: 1, kind: RegKind::U16, name: "Off-grid T current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4063, count: 1, kind: RegKind::U16, name: "Off-grid T frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4064, count: 1, kind: RegKind::I16, name: "Off-grid T DVI", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4065, count: 1, kind: RegKind::U16, name: "Off-grid T power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4066, count: 1, kind: RegKind::U16, name: "Off-grid T apparent power", unit: "VA", scale: 1.0, offset: 0.0 },
    // DC bus + inverter-side battery telemetry (0x4067-0x406F).
    Register { addr: 0x4067, count: 1, kind: RegKind::U16, name: "DC bus voltage (master)", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4068, count: 1, kind: RegKind::U16, name: "DC bus voltage (slave)", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4069, count: 1, kind: RegKind::U16, name: "Battery voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x406A, count: 1, kind: RegKind::I16, name: "Battery current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x406B, count: 1, kind: RegKind::I16, name: "Battery current 1", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x406C, count: 1, kind: RegKind::I16, name: "Battery current 2", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x406D, count: 1, kind: RegKind::I16, name: "Battery power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x406E, count: 1, kind: RegKind::I16, name: "Battery temperature", unit: "°C", scale: 0.1, offset: 0.0 },
    Register { addr: 0x406F, count: 1, kind: RegKind::U16, name: "Battery energy percent (SOC)", unit: "%", scale: 1.0, offset: 0.0 },
    // PV strings (0x4071-0x407C). Current decoded x1 as in the integration.
    Register { addr: 0x4071, count: 1, kind: RegKind::U16, name: "PV1 voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4072, count: 1, kind: RegKind::U16, name: "PV1 total current", unit: "A", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4073, count: 1, kind: RegKind::U16, name: "PV1 power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4074, count: 1, kind: RegKind::U16, name: "PV2 voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4075, count: 1, kind: RegKind::U16, name: "PV2 total current", unit: "A", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4076, count: 1, kind: RegKind::U16, name: "PV2 power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4077, count: 1, kind: RegKind::U16, name: "PV3 voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4078, count: 1, kind: RegKind::U16, name: "PV3 total current", unit: "A", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4079, count: 1, kind: RegKind::U16, name: "PV3 power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x407A, count: 1, kind: RegKind::U16, name: "PV4 voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x407B, count: 1, kind: RegKind::U16, name: "PV4 total current", unit: "A", scale: 1.0, offset: 0.0 },
    Register { addr: 0x407C, count: 1, kind: RegKind::U16, name: "PV4 power", unit: "W", scale: 1.0, offset: 0.0 },
    // On-grid output (0x408D-0x4094). R has V/I/f/P; S and T have V/P only.
    Register { addr: 0x408D, count: 1, kind: RegKind::U16, name: "R-phase on-grid output voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x408E, count: 1, kind: RegKind::U16, name: "R-phase on-grid output current", unit: "A", scale: 0.01, offset: 0.0 },
    Register { addr: 0x408F, count: 1, kind: RegKind::U16, name: "R-phase on-grid output frequency", unit: "Hz", scale: 0.01, offset: 0.0 },
    Register { addr: 0x4090, count: 1, kind: RegKind::U16, name: "R-phase on-grid output power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4091, count: 1, kind: RegKind::U16, name: "S-phase on-grid output voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4092, count: 1, kind: RegKind::U16, name: "S-phase on-grid output power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4093, count: 1, kind: RegKind::U16, name: "T-phase on-grid output voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 0x4094, count: 1, kind: RegKind::U16, name: "T-phase on-grid output power", unit: "W", scale: 1.0, offset: 0.0 },
    // Direction flags (0x4095-0x4098). Battery: -1 = discharging.
    Register { addr: 0x4095, count: 1, kind: RegKind::U16, name: "Direction PV", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4096, count: 1, kind: RegKind::I16, name: "Direction battery", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4097, count: 1, kind: RegKind::I16, name: "Direction grid", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0x4098, count: 1, kind: RegKind::U16, name: "Direction output", unit: "", scale: 1.0, offset: 0.0 },
    // Totals (0x40A0-0x40AD).
    Register { addr: 0x40A0, count: 1, kind: RegKind::I16, name: "Total load power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A1, count: 1, kind: RegKind::I16, name: "CT grid power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A2, count: 1, kind: RegKind::I16, name: "CT grid power VA", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A3, count: 1, kind: RegKind::I16, name: "CT PV power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A4, count: 1, kind: RegKind::I16, name: "CT PV power VA", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A5, count: 1, kind: RegKind::I16, name: "PV power (total)", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A6, count: 1, kind: RegKind::I16, name: "Battery power (total)", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A7, count: 1, kind: RegKind::I16, name: "Total grid power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A8, count: 1, kind: RegKind::I16, name: "Total grid power VA", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40A9, count: 1, kind: RegKind::I16, name: "Inverter power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40AA, count: 1, kind: RegKind::I16, name: "Total inverter power VA", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40AB, count: 1, kind: RegKind::U16, name: "Backup total load power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40AC, count: 1, kind: RegKind::U16, name: "Backup total load power VA", unit: "VA", scale: 1.0, offset: 0.0 },
    Register { addr: 0x40AD, count: 1, kind: RegKind::I16, name: "Grid load power", unit: "W", scale: 1.0, offset: 0.0 },
    // Energy counters (0x40BF-0x40FD), 32-bit, x0.01 kWh.
    Register { addr: 0x40BF, count: 2, kind: RegKind::U32, name: "PV energy today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40C1, count: 2, kind: RegKind::U32, name: "PV energy month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40C3, count: 2, kind: RegKind::U32, name: "PV energy year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40C5, count: 2, kind: RegKind::U32, name: "PV energy total", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40C7, count: 2, kind: RegKind::U32, name: "Battery charge today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40C9, count: 2, kind: RegKind::U32, name: "Battery charge month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40CB, count: 2, kind: RegKind::U32, name: "Battery charge year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40CD, count: 2, kind: RegKind::U32, name: "Battery charge total", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40CF, count: 2, kind: RegKind::U32, name: "Battery discharge today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40D1, count: 2, kind: RegKind::U32, name: "Battery discharge month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40D3, count: 2, kind: RegKind::U32, name: "Battery discharge year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40D5, count: 2, kind: RegKind::U32, name: "Battery discharge total", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40D7, count: 2, kind: RegKind::U32, name: "Inverter generation today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40D9, count: 2, kind: RegKind::U32, name: "Inverter generation month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40DB, count: 2, kind: RegKind::U32, name: "Inverter generation year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40DD, count: 2, kind: RegKind::U32, name: "Inverter generation total", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40DF, count: 2, kind: RegKind::U32, name: "Load energy today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40E1, count: 2, kind: RegKind::U32, name: "Load energy month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40E3, count: 2, kind: RegKind::U32, name: "Load energy year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40E5, count: 2, kind: RegKind::U32, name: "Load energy total", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40E7, count: 2, kind: RegKind::U32, name: "Backup load today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40E9, count: 2, kind: RegKind::U32, name: "Backup load month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40EB, count: 2, kind: RegKind::U32, name: "Backup load year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40ED, count: 2, kind: RegKind::U32, name: "Backup load total", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40EF, count: 2, kind: RegKind::U32, name: "Sell today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40F1, count: 2, kind: RegKind::U32, name: "Sell month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40F3, count: 2, kind: RegKind::U32, name: "Sell year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40F5, count: 2, kind: RegKind::U32, name: "Sell total", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40F7, count: 2, kind: RegKind::U32, name: "Feed-in today", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40F9, count: 2, kind: RegKind::U32, name: "Feed-in month", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40FB, count: 2, kind: RegKind::U32, name: "Feed-in year", unit: "kWh", scale: 0.01, offset: 0.0 },
    Register { addr: 0x40FD, count: 2, kind: RegKind::U32, name: "Feed-in total", unit: "kWh", scale: 0.01, offset: 0.0 },
    // Inverter's own view of the packs (0xA000 block, batteries 1-4
    // only — per-pack detail comes from the BMS bus, not here).
    Register { addr: 0xA000, count: 1, kind: RegKind::U16, name: "Number of batteries", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0xA001, count: 1, kind: RegKind::U16, name: "Battery capacity", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 0xA00B, count: 1, kind: RegKind::U16, name: "Battery online", unit: "", scale: 1.0, offset: 0.0 },
];

/// Inverter-domain headline addresses the gateway decodes into
/// solar / load / AC readings. AC voltage/frequency are the off-grid
/// output R-phase (the load the house sees off-grid); solar power is
/// the totals-block PV power (0x40A5), solar today the 0x40BF counter.
pub const INVERTER_ADDRS: InverterAddrs = InverterAddrs {
    solar_power: Some(0x40A5),
    solar_today: Some(0x40BF),
    load_power: Some(0x40A0),
    load_today: Some(0x40DF),
    ac_voltage: Some(0x4055),
    ac_freq: Some(0x4057),
    inverter_temp: Some(0x4010),
    pv_strings: &[
        PvStringAddrs {
            volts: 0x4071,
            amps: 0x4072,
            power: 0x4073,
        },
        PvStringAddrs {
            volts: 0x4074,
            amps: 0x4075,
            power: 0x4076,
        },
        PvStringAddrs {
            volts: 0x4077,
            amps: 0x4078,
            power: 0x4079,
        },
        PvStringAddrs {
            volts: 0x407A,
            amps: 0x407B,
            power: 0x407C,
        },
    ],
};

/// Uniform profile handle for the scanner/gateway. The battery
/// headline addresses are the inverter-side measurements (0x4069-
/// 0x406F); the pack bus (PACE map, `batteries::ruixu`) is the
/// authoritative battery source and wins in `apply_to_state`.
/// Battery current/power sign is UNVERIFIED (see module docs).
pub const PROFILE: crate::batteries::Profile = crate::batteries::Profile {
    brand: "ruixu",
    name: NAME,
    support: crate::batteries::Support::Documented,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_HOLDING,
    pack_access: crate::batteries::PackAccess::NotOnPackBus,
    rtu: Some(BusConfig {
        baud: 9600,
        parity: Parity::Unknown,
        stop_bits: None,
    }),
    charge: None,
    soc_addr: Some(0x406F),
    voltage_addr: Some(0x4069),
    current_addr: Some(0x406A),
    power_addr: Some(0x406D),
    pack_count_addr: Some(0xA000),
    temp_addr: Some(0x406E),
    cycles_addr: None,
    inverter: Some(&INVERTER_ADDRS),
};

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
