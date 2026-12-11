//! Sigenergy SigenStor — modular high-voltage stack (installer-only).
//!
//! Support level: `Support::Documented` — the register map below is
//! transcribed from Sigenergy's own "Sigenergy Modbus Protocol" V1.7
//! (2024-04-09), but no live scan has verified it against real
//! hardware, so it is unverified.
//!
//! Source: https://github.com/user-attachments/files/18277239/Modbus.pdf
//! ("Sigenergy Modbus Protocol" V1.7).
//!
//! Transport (doc §3): Modbus TCP port 502, plant slave 247; Modbus
//! RTU over RS485, 9600 bps (default), 1 start bit, 8 data bits, no
//! parity, 1 stop bit, half duplex. Read-only registers use function
//! code 0x04; interaction timeout 1000 ms. Plant registers are only
//! accessible at slave 247; per-inverter registers at the inverter's
//! own slave id (1–246).
//!
//! Gain semantics: the doc's "Gain" column is a DIVISOR (value = raw
//! / Gain). The `scale` in this crate's `Register` is a multiplier, so
//! scale = 1 / Gain (Gain 1000 → 0.001, Gain 10 → 0.1, Gain 100 →
//! 0.01). The doc's "Add." numbers are used as-is for the wire
//! address; the Phase 3 scan confirms the base.
//!
//! Omitted on purpose: the U64 lifetime-energy accumulators (30556
//! accumulated export, 30568 accumulated charge, 30574 accumulated
//! discharge — 4 registers each) have no `RegKind` in this crate, and
//! the RW plant-setting registers (40000–40036, incl. Start/Stop at
//! 40000 and the inverter Start/Stop at 40500) are writes — the
//! scanner and gateway are read-only, so they are not in the table.

use super::{BusConfig, PackAccess, Parity, Profile, RegKind, Register, Support};

/// Brand name.
pub const BRAND: &str = "Sigenergy";
/// Family.
pub const FAMILY: &str = "SigenStor";
/// Full display name.
pub const NAME: &str = "Sigenergy SigenStor";
/// Battery modules, kWh class.
pub const MODULE_KWH: &str = "5.12 / 8.06 kWh modules";
/// System size range on the BC Hydro list, kWh.
pub const SYSTEM_KWH: &str = "6.02–54.24 kWh";

/// Modbus TCP port (doc §3.2).
pub const MODBUS_TCP_PORT: u16 = 502;
/// Plant slave address (doc §4.1).
pub const SLAVE_PLANT: u8 = 247;
/// Per-inverter slave address range: 1–246 (doc §4.1).
pub const SLAVE_INVERTER_FIRST: u8 = 1;
/// Per-inverter slave address range: 1–246 (doc §4.1).
pub const SLAVE_INVERTER_LAST: u8 = 246;

/// Honest support level: documented from the vendor protocol, unverified.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "register map from Sigenergy Modbus Protocol V1.7 (2024-04-09), unverified by live scan";

/// Plant + hybrid-inverter ESS registers, read-only (FC04), from the
/// V1.7 doc §5.1 (plant) and §5.3 (hybrid inverter). "Gain" in the doc
/// is a divisor — scale here is its reciprocal.
pub const REGISTERS: &[Register] = &[
    // Plant running information (slave 247).
    Register {
        addr: 30005,
        count: 2,
        kind: RegKind::I32,
        name: "Grid active power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30014,
        count: 1,
        kind: RegKind::U16,
        name: "Energy storage system SOC",
        unit: "%",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 30035,
        count: 2,
        kind: RegKind::I32,
        name: "Photovoltaic power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30037,
        count: 2,
        kind: RegKind::I32,
        name: "ESS power (<0 discharging, >0 charging)",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30047,
        count: 2,
        kind: RegKind::U32,
        name: "Available max charging power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30049,
        count: 2,
        kind: RegKind::U32,
        name: "Available max discharging power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30068,
        count: 2,
        kind: RegKind::U32,
        name: "Rated ESS charging power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30070,
        count: 2,
        kind: RegKind::U32,
        name: "Rated ESS discharging power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    // Hybrid inverter running information (per-inverter slave).
    Register {
        addr: 30500,
        count: 15,
        kind: RegKind::Str,
        name: "Model type",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 30515,
        count: 10,
        kind: RegKind::Str,
        name: "Serial number",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 30525,
        count: 15,
        kind: RegKind::Str,
        name: "Machine firmware version",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 30540,
        count: 2,
        kind: RegKind::U32,
        name: "Rated active power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30548,
        count: 2,
        kind: RegKind::U32,
        name: "Rated battery capacity",
        unit: "kWh",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 30550,
        count: 2,
        kind: RegKind::U32,
        name: "[ESS] Rated charge power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30552,
        count: 2,
        kind: RegKind::U32,
        name: "[ESS] Rated discharge power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30554,
        count: 2,
        kind: RegKind::U32,
        name: "Daily export energy",
        unit: "kWh",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 30566,
        count: 2,
        kind: RegKind::U32,
        name: "Battery charge energy daily",
        unit: "kWh",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 30572,
        count: 2,
        kind: RegKind::U32,
        name: "Battery discharge energy daily",
        unit: "kWh",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 30578,
        count: 1,
        kind: RegKind::U16,
        name: "Running state",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 30587,
        count: 2,
        kind: RegKind::I32,
        name: "Active power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30589,
        count: 2,
        kind: RegKind::I32,
        name: "Reactive power",
        unit: "kVar",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30591,
        count: 2,
        kind: RegKind::U32,
        name: "[ESS] Max battery charge power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30593,
        count: 2,
        kind: RegKind::U32,
        name: "[ESS] Max battery discharge power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30595,
        count: 2,
        kind: RegKind::U32,
        name: "[ESS] Available battery charge energy",
        unit: "kWh",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 30597,
        count: 2,
        kind: RegKind::U32,
        name: "[ESS] Available battery discharge energy",
        unit: "kWh",
        scale: 0.01,
        offset: 0.0,
    },
    Register {
        addr: 30599,
        count: 2,
        kind: RegKind::I32,
        name: "[ESS] Battery charge/discharge power",
        unit: "kW",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 30601,
        count: 1,
        kind: RegKind::U16,
        name: "[ESS] Battery SOC",
        unit: "%",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 30602,
        count: 1,
        kind: RegKind::U16,
        name: "[ESS] Battery SOH",
        unit: "%",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 30603,
        count: 1,
        kind: RegKind::I16,
        name: "[ESS] Average cell temperature",
        unit: "°C",
        scale: 0.1,
        offset: 0.0,
    },
    Register {
        addr: 30604,
        count: 1,
        kind: RegKind::U16,
        name: "[ESS] Average cell voltage",
        unit: "V",
        scale: 0.001,
        offset: 0.0,
    },
    Register {
        addr: 31024,
        count: 1,
        kind: RegKind::U16,
        name: "PACK count",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "sigenergy",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_INPUT,
    pack_access: PackAccess::ViaMaster,
    rtu: Some(BusConfig {
        baud: 9600,
        parity: Parity::None,
        stop_bits: Some(1),
    }),
    charge: None,
    soc_addr: Some(30014),
    voltage_addr: None,
    current_addr: None,
    power_addr: Some(30037),
    pack_count_addr: Some(31024),
    temp_addr: None,
    cycles_addr: None,
    inverter: None,
};
