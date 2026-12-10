//! Victron Energy — GX system view over Modbus TCP.
//!
//! Support level: `Support::Documented` — the register map below is
//! implemented from Victron's own documentation, but no live scan has
//! verified it against real hardware, so it is unverified.
//!
//! Sources (cited, not invented):
//! - Victron GX Modbus-TCP Manual,
//!   https://www.victronenergy.com/live/ccgx:modbustcp_faq
//!   (unit-ID mapping, system service, register-list pointer).
//! - Victron Modbus-TCP register list (Excel, Whitepapers section on
//!   victronenergy.com) — the system registers below, unit-ID 100.
//!
//! Transport quirk — this brand is NOT RS485. A Victron system is
//! reached through its GX device (Cerbo GX, Venus GX, Ekrano GX, or
//! the GX built into a MultiPlus-II), which acts as a Modbus TCP
//! gateway to everything behind it: inverter/chargers, solar
//! chargers, batteries, meters. The panel would talk to the GX over
//! Ethernet (it has PoE Ethernet), Modbus TCP port 502, function
//! codes 3 or 4 (Victron says there is no difference). Modbus TCP is
//! DISABLED by default on the GX — enable it in Settings ->
//! Integrations -> Modbus TCP server.
//!
//! Poll identity: the Unit-ID picks the device. Unit-ID 100 is
//! `com.victronenergy.system` — the whole-system values, which is
//! what this table is (battery, PV, consumption, grid, active
//! input). The VE.Bus inverter/charger itself (MultiPlus/Quattro)
//! is a different Unit-ID (227 on a Cerbo GX VE.Bus port, 228 on a
//! MultiPlus-II GX, 242 Venus GX, 246 Color Control GX). Since Venus
//! OS 2.60 Unit-IDs are assigned dynamically — the GX's "Available
//! services" list is the truth, not this file.
//!
//! No single rating: the system rating is whatever VE.Bus
//! inverter/charger is connected (MultiPlus/Quattro family), so
//! there is no `RATING_KW` here. The battery voltage/current/power
//! sign convention: positive current/power = charging, negative =
//! discharging. 32-bit variants of the power registers exist at
//! 884-906 (the 16-bit ones saturate above 65 kW).

use super::{RegKind, Register, Support};

/// Brand name.
pub const BRAND: &str = "Victron Energy";
/// What this module talks to: the GX device, not one inverter model.
pub const NAME: &str = "Victron GX system (Cerbo GX / MultiPlus)";
/// Modbus TCP port on the GX device.
pub const MODBUS_TCP_PORT: u16 = 502;
/// Unit-ID for the whole-system values (`com.victronenergy.system`).
pub const UNIT_SYSTEM: u8 = 100;
/// Unit-ID for the VE.Bus inverter/charger on a Cerbo GX.
pub const UNIT_VEBUS_CERBO: u8 = 227;

/// Honest support level: documented from Victron's docs, unverified.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "register map from Victron GX Modbus-TCP Manual, unverified by live scan";

/// System registers (Unit-ID 100), from the Victron Modbus-TCP
/// register list. Addresses are the wire addresses (0-based) as
/// Victron numbers them; scale is "multiply the raw value by this".
pub const REGISTERS: &[Register] = &[
    Register { addr: 808, count: 1, kind: RegKind::U16, name: "PV AC-coupled on output L1", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 809, count: 1, kind: RegKind::U16, name: "PV AC-coupled on output L2", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 810, count: 1, kind: RegKind::U16, name: "PV AC-coupled on output L3", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 817, count: 1, kind: RegKind::U16, name: "AC consumption L1", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 818, count: 1, kind: RegKind::U16, name: "AC consumption L2", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 819, count: 1, kind: RegKind::U16, name: "AC consumption L3", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 820, count: 1, kind: RegKind::I16, name: "Grid L1 (+ import, - export)", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 821, count: 1, kind: RegKind::I16, name: "Grid L2 (+ import, - export)", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 822, count: 1, kind: RegKind::I16, name: "Grid L3 (+ import, - export)", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 826, count: 1, kind: RegKind::U16, name: "Active input source (0 unknown, 1 grid, 2 generator, 3 shore, 240 none)", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 834, count: 1, kind: RegKind::U16, name: "GX firmware major version (hex, e.g. 0x0324 = v3.24)", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 840, count: 1, kind: RegKind::U16, name: "Battery voltage", unit: "V", scale: 0.1, offset: 0.0 },
    Register { addr: 841, count: 1, kind: RegKind::I16, name: "Battery current (+ charging)", unit: "A", scale: 0.1, offset: 0.0 },
    Register { addr: 842, count: 1, kind: RegKind::I16, name: "Battery power (+ charging)", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 843, count: 1, kind: RegKind::U16, name: "Battery state of charge", unit: "%", scale: 1.0, offset: 0.0 },
    Register { addr: 844, count: 1, kind: RegKind::U16, name: "Battery state (0 idle, 1 charging, 2 discharging)", unit: "", scale: 1.0, offset: 0.0 },
    Register { addr: 850, count: 1, kind: RegKind::U16, name: "PV DC-coupled power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 851, count: 1, kind: RegKind::I16, name: "PV DC-coupled current", unit: "A", scale: 0.1, offset: 0.0 },
    Register { addr: 860, count: 1, kind: RegKind::I16, name: "DC system power", unit: "W", scale: 1.0, offset: 0.0 },
];
