//! SOK SK48V100 — 48 V rack battery with a PACE BMS.
//!
//! Support level: `Support::Documented` — the register map below is
//! transcribed from the published PACE-BMS Modbus protocol V1.3, but
//! no live scan has verified it against real hardware, so it is
//! unverified.
//!
//! Source: "PACE-BMS-Modbus-Protocol-for-RS485-V1.3-20170627.pdf", as
//! reproduced in the ESPHome PACE-BMS project README
//! (https://github.com/syssi/esphome-pace-bms/blob/main/README.md),
//! which verifies the SOK 100Ah 48V Server Rack (PACE BMS P16S100A)
//! with RS485 protocol `PACE_MODBUS`.
//!
//! Transport: Modbus RTU via RS485 — use the RS485 port next to the
//! CAN bus port, and enable the protocol with `PbmsTools.exe` (System
//! Config → Inverter protocol → RS485 Protocol). The ESPHome example
//! UART config uses 9600 baud. Reads are FC03 (holding registers) in
//! the ESPHome implementation of this protocol. Each pack is its own
//! Modbus slave: the module address is DIP-selected (0x00–0x0F,
//! module ID 0–15), so a stack of packs is swept, not read through a
//! master. RJ45: pin 1 B-, pin 2 A+, pin 3 GND, pin 7 A+, pin 8 B-.
//!
//! Omitted on purpose: the RW protection-threshold block (addresses
//! 60–114 — pack/cell over/under-voltage, over-current, over/under-
//! temperature limits, balance and sleep settings) is writable
//! configuration, not telemetry. The scanner and gateway are
//! read-only, so those registers are not in the table.

use super::{BusConfig, PackAccess, Parity, Profile, RegKind, Register, Support};

/// Brand name.
pub const BRAND: &str = "SOK";
/// Model.
pub const MODEL: &str = "SK48V100";
/// Full display name.
pub const NAME: &str = "SOK SK48V100";
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Capacity, Ah.
pub const CAPACITY_AH: u16 = 100;
/// BMS model (PACE).
pub const BMS: &str = "PACE BMS P16S100A";
/// RS485 protocol name to select in PbmsTools.
pub const RS485_PROTOCOL: &str = "PACE_MODBUS";
/// First DIP-selectable module address.
pub const FIRST_SLAVE: u8 = 0x00;
/// Last DIP-selectable module address.
pub const LAST_SLAVE: u8 = 0x0F;

/// Honest support level: documented from the vendor protocol, unverified.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "register map from PACE-BMS-Modbus-Protocol-for-RS485-V1.3 (via ESPHome PACE-BMS), unverified by live scan";

/// Read-only registers (FC03) from the PACE V1.3 protocol. "Len 2" in
/// the doc is 2 bytes = 1 register; addresses are the doc's own.
pub const REGISTERS: &[Register] = &[
    Register {
        addr: 0,
        count: 1,
        kind: RegKind::I16,
        name: "Current",
        unit: "A",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 1,
        count: 1,
        kind: RegKind::U16,
        name: "Voltage of pack",
        unit: "V",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 2,
        count: 1,
        kind: RegKind::U16,
        name: "State of charge",
        unit: "%",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 3,
        count: 1,
        kind: RegKind::U16,
        name: "SOH",
        unit: "%",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 4,
        count: 1,
        kind: RegKind::U16,
        name: "Remain capacity",
        unit: "Ah",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 5,
        count: 1,
        kind: RegKind::U16,
        name: "Full capacity",
        unit: "Ah",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 6,
        count: 1,
        kind: RegKind::U16,
        name: "Design capacity",
        unit: "Ah",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 7,
        count: 1,
        kind: RegKind::U16,
        name: "Charging cycles count",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 9,
        count: 1,
        kind: RegKind::U16,
        name: "Warning flag",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 10,
        count: 1,
        kind: RegKind::U16,
        name: "Protection flag",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 11,
        count: 1,
        kind: RegKind::U16,
        name: "Status/Fault flag",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 12,
        count: 1,
        kind: RegKind::U16,
        name: "Balance status",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 15,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 1",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 16,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 2",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 17,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 3",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 18,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 4",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 19,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 5",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 20,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 6",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 21,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 7",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 22,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 8",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 23,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 9",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 24,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 10",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 25,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 11",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 26,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 12",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 27,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 13",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 28,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 14",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 29,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 15",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30,
        count: 1,
        kind: RegKind::U16,
        name: "Cell voltage 16",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 31,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 1",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 32,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 2",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 33,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 3",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 34,
        count: 1,
        kind: RegKind::I16,
        name: "Battery temperature 4",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 35,
        count: 1,
        kind: RegKind::I16,
        name: "MOSFET temperature",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 36,
        count: 1,
        kind: RegKind::I16,
        name: "Environment temperature",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 150,
        count: 20,
        kind: RegKind::Str,
        name: "Version information",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 160,
        count: 20,
        kind: RegKind::Str,
        name: "Model SN (BMS manufacturer)",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 170,
        count: 20,
        kind: RegKind::Str,
        name: "PACK SN (pack manufacturer)",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "sok",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_HOLDING,
    pack_access: PackAccess::PerPackSlave { max_packs: 16 },
    rtu: Some(BusConfig {
        baud: 9600,
        parity: Parity::Unknown,
        stop_bits: None,
    }),
    charge: None,
    soc_addr: Some(2),
    voltage_addr: Some(1),
    current_addr: Some(0),
    power_addr: None,
    pack_count_addr: None,
    temp_addr: Some(31),
    cycles_addr: Some(7),
    inverter: None,
};
