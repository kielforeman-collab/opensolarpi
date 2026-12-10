//! Schneider Electric Conext XW series — XW 6048 as the named
//! reference model.
//!
//! Support level: `Support::Documented` — the register map below is
//! implemented from Schneider's own Modbus map, but no live scan has
//! verified it against real hardware, so it is unverified.
//!
//! Sources (cited, not invented):
//! - Schneider "Modbus Map: Conext XW/XW+ 503-0246-01-01 Revision
//!   A.3" — the device Modbus map for the Conext XW/XW+ family.
//!   Applicable products include 865-1000 Conext XW 6048-120/240-60
//!   (the named reference model), 865-1005 XW 4548, 865-1010 XW 4024
//!   and the XW+ 6848/7048. (Also distributed in Schneider's "Conext
//!   Gateway / InsightHome / InsightFacility Modbus Maps" pack,
//!   solar.se.com.)
//!
//! Transport quirk — the XW itself does NOT speak Modbus. It speaks
//! Xanbus (Schneider's proprietary bus) to a Conext Gateway / ComBox
//! / InsightHome, and THAT box presents the XW's registers over
//! Modbus TCP. The panel would talk Modbus TCP to the gateway, not
//! RS485 to the inverter: ComBox default port 502, InsightHome /
//! Gateway port 503. The Unit/slave id is assigned by the gateway
//! (read it from the gateway's Modbus Address List) — it is not a
//! fixed number in the map, and the map prints no function code;
//! the gateway's string registers are written with function code
//! 0x10, so these are holding registers.
//!
//! Addresses below are the map's own numbers (0-based wire
//! addresses, as printed — 0x0000 is register 0). Decoded value =
//! `raw * scale + offset`. Battery temperature is Kelvin in the
//! register (scale 0.01, offset -273). The map's identity block is
//! Device Name (str16) at 0, FGA Number (str20) at 10, Unique ID
//! Number (str20) at 20, Firmware Version (str20) at 30.

use super::{RegKind, Register, Support};

/// Brand name.
pub const BRAND: &str = "Schneider Electric";
/// Family.
pub const FAMILY: &str = "Conext XW";
/// Named reference model (product 865-1000, XW 6048-120/240-60).
pub const MODEL: &str = "XW 6048";
/// Full display name.
pub const NAME: &str = "Schneider Conext XW 6048";
/// Continuous AC rating, kW (6048 = 6 kW).
pub const RATING_KW: f32 = 6.0;
/// DC bus class, V (48 V system).
pub const NOMINAL_V: f32 = 48.0;
/// Modbus TCP port on the Conext ComBox (default).
pub const MODBUS_TCP_PORT_COMBOX: u16 = 502;
/// Modbus TCP port on the Conext Gateway / InsightHome.
pub const MODBUS_TCP_PORT_GATEWAY: u16 = 503;

/// Honest support level: documented from Schneider's map, unverified.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "register map from Schneider Conext XW Modbus Map 503-0246-01-01 Rev A.3, unverified by live scan";

/// Device registers (Conext XW/XW+ Modbus Map 503-0246-01-01 Rev
/// A.3). Addresses are the map's own 0-based numbers.
pub const REGISTERS: &[Register] = &[
    Register { addr: 0, count: 8, kind: RegKind::Str, name: "Device Name", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 10, count: 10, kind: RegKind::Str, name: "FGA Number", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 20, count: 10, kind: RegKind::Str, name: "Unique ID Number", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 30, count: 10, kind: RegKind::Str, name: "Firmware Version", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 40, count: 1, kind: RegKind::U16, name: "Modbus Address", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 41, count: 1, kind: RegKind::U16, name: "Device Number", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 42, count: 1, kind: RegKind::U16, name: "System Instance", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 43, count: 10, kind: RegKind::Str, name: "Hardware Serial Number", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 64, count: 1, kind: RegKind::U16, name: "Device State (see Conext XW Operating State table)", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 71, count: 1, kind: RegKind::U16, name: "Inverter Enabled (0 Disabled, 1 Enabled)", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 80, count: 2, kind: RegKind::U32, name: "Battery Voltage", unit: "V", scale: 0.001, offset: 0.0 },
    Register { addr: 82, count: 2, kind: RegKind::I32, name: "Battery Current", unit: "A", scale: 0.001, offset: 0.0 },
    Register { addr: 84, count: 2, kind: RegKind::I32, name: "Battery Power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 86, count: 1, kind: RegKind::U16, name: "Battery Temperature", unit: "°C", scale: 0.01, offset: -273.0 },
    Register { addr: 371, count: 1, kind: RegKind::U16, name: "Battery Type (see map section 19)", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 372, count: 2, kind: RegKind::U32, name: "Nominal Battery Voltage (24000 = 24 V, 48000 = 48 V)", unit: "V", scale: 0.001, offset: 0.0 },
    Register { addr: 374, count: 1, kind: RegKind::U16, name: "Battery Bank Capacity", unit: "Ah", scale: 1.0, offset: 0.0 },
];
