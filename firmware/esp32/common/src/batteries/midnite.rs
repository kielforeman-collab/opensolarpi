//! MidNite Solar Powerflo5 — 48 V rack battery (Cabin Depot).
//!
//! Support level: `Support::ViaInverter` — CAN + RS485 + RS232,
//! Pylontech-protocol closed-loop, published charge parameters, but
//! NO MidNite-published register map or CAN frame document found.
//! Pylontech's CAN protocol is widely implemented by third parties,
//! but that is not a vendor map for this battery.
//!
//! Published charge parameters (Cabin Depot listing): absorb 56.4 V,
//! float 54.0 V.

use super::{ChargeSetpoint, ChargeTable, PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "MidNite Solar";
/// Model.
pub const MODEL: &str = "Powerflo5";
/// Full display name.
pub const NAME: &str = "MidNite Solar Powerflo5";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 5.12;
/// Nominal voltage, V.
pub const NOMINAL_V: f32 = 51.2;
/// Chemistry.
pub const CHEMISTRY: &str = "LiFePO4";
/// Closed-loop protocol.
pub const CLOSED_LOOP: &str = "Pylontech-protocol closed-loop";

/// Published charge setpoints: absorb 56.4 V, float 54.0 V.
pub const CHARGE_TABLE: ChargeTable = ChargeTable {
    chemistry: "LiFePO4",
    temp_comp_mv_per_c_per_cell: 0.0,
    sets: &[ChargeSetpoint {
        bank_v: 51.2,
        bulk_v: 56.4,
        absorb_v: 56.4,
        float_v: 54.0,
        equalize_v: None,
    }],
};

/// Honest support level: closed-loop via inverter, no vendor map.
pub const SUPPORT: Support = Support::ViaInverter;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "CAN/RS485/RS232 Pylontech-protocol closed-loop, published absorb 56.4 V / float 54 V; no MidNite-published register map";

/// Register map: empty. No MidNite-published register map found.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "midnite",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_INPUT,
    pack_access: PackAccess::NotOnPackBus,
    rtu: None,
    charge: Some(&CHARGE_TABLE),
    soc_addr: None,
    voltage_addr: None,
    current_addr: None,
    power_addr: None,
    pack_count_addr: None,
    temp_addr: None,
    cycles_addr: None,
    inverter: None,
};
