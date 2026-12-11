//! Deye SUN-12K-SG01LP1 — the RUiXU SUNON 12's OEM proxy.
//!
//! Support level: `Support::Documented` — the register map below is
//! the Deye SG01LP1 single-phase map from community sources (see
//! below), but no live scan has verified it against a real SUNON 12,
//! so it is unverified. The Deye lineage itself is INFERRED, not
//! vendor-confirmed: the SUNON 12 manual tracks the Deye
//! SUN-12K-SG01LP1-EU manual section-for-section, and Deye units ship
//! with IGEN-Tech (Solarman) Wi-Fi loggers — the same logger ecosystem
//! as the SUNON 12. RUiXU has published no statement that the SUNON 12
//! is a Deye OEM, and no vendor-published SUNON 12 Modbus document was
//! found. See `~/workspace/ruixu-manuals/register-map-report.md` §6.
//!
//! Sources (cited, not invented — community, no vendor protocol PDF):
//! - Valtoris, "Deye / Sunsynk RS485 Modbus to MQTT: Register Map Guide".
//! - Svitgrid, "Deye Modbus: Solarman V5, RTU, and register map"
//!   (measured on real inverters).
//! - `sunsynk-modbus` PyPI library (map follows kellerza/sunsynk's
//!   single-phase definitions; sign conventions checked on a real
//!   3.6K-SG01LP1).
//! - RUiXU SUNON12 User Manual V1.2 (57 pp., via Cabin Depot) for the
//!   SUNON 12's identity and specs (12 kW split-phase 120/240 V, 2
//!   MPPT groups, 48 V battery).
//!
//! This is NOT the map in `edge/profiles/inverters/
//! deye_sunsynk_solark_15k.yaml` — that profile uses the 500-700
//! register space (three-phase SG04LP3 / Sol-Ark style). The SUNON 12
//! is single-phase SG01LP1: grid power at decimal 169, battery SOC at
//! 184, PV1 power at 186. Do not merge the two maps.
//!
//! Sign conventions (Deye, opposite to PACE): battery power (190) and
//! battery current (191) are POSITIVE while DISCHARGING, negative
//! while charging. The gateway decodes the values as the registers
//! report them; the daemon inverts them to its own convention
//! (positive = charging) via `invert_sign` in the YAML.
//!
//! Generator: there is NO Modbus generator register in any document.
//! The SUNON manual (§5.4.3.2) describes generator start/stop as a
//! physical GEN dry-contact relay (N-NO-NC terminals) driven by the
//! inverter's EMS settings (Gen Charge Start/Stop SOC or voltage).
//! The compile-time lock in `model::safety::GEN_CONTROL_VERIFIED`
//! stays `false`; Start/Stop stays LOCKED.
//!
//! What the proxy map does NOT yet cover: per-string PV
//! voltage/current (the single-phase family has PV1/PV2 channels; the
//! exact V/I registers were not established from the sources checked),
//! AC voltage/frequency, inverter temperature assignment (the
//! single-phase temperature block at 90/91 is not assigned), fault
//! codes, and per-pack battery detail (that comes from the BMS bus).
//! These need the live scan or the kellerza/sunsynk sensor definitions
//! pulled in full. Only PV1 power (186) is wired for solar — the panel
//! will show PV1 only until PV2 is established; it is NOT total PV.
//!
//! Transport: RS485, 9600 baud, 8N1, holding registers, FC 0x03.
//! Slave/unit ID is the Modbus SN field on the inverter screen
//! (default 01); address 00 is broadcast and the inverter never
//! answers on it; a firmware update can reset Modbus SN to 00, which
//! silences the unit entirely. RJ45 pinout (Deye/Sunsynk, mirrored):
//! pin 7 (mirrored pin 2) = A+, pin 8 (mirrored pin 1) = B-, pin 6
//! (or 3) = GND. Do not connect an external Modbus master to the
//! Meter port while the inverter polls an external meter — use the
//! dedicated Modbus/RS485 port.
//!
//! Live-scan test: read regs 169/183/184/186/190/191 at 9600 8N1,
//! slave 01. Sane values confirm the proxy; silence kills the Deye
//! hypothesis and the SUNON 12 has its own map.

use super::{RegKind, Register, Support};
use crate::batteries::{BusConfig, InverterAddrs, Parity};

/// Brand name (the OEM whose map this is).
pub const BRAND: &str = "Deye";
/// Model (the Deye unit the SUNON 12 is inferred to be).
pub const MODEL: &str = "SUN-12K-SG01LP1";
/// Full display name.
pub const NAME: &str = "Deye SUN-12K-SG01LP1 (RUiXU SUNON 12 proxy)";
/// Continuous AC rating, kW.
pub const RATING_KW: f32 = 12.0;
/// DC bus class, V (48 V system; the pack nominal is 51.2 V).
pub const NOMINAL_V: f32 = 48.0;

/// Honest support level: Deye SG01LP1 proxy map from community
/// sources, unverified by live scan.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "Deye SG01LP1 proxy map from community sources (Valtoris, Svitgrid, sunsynk-modbus); Deye lineage inferred, unverified by live scan";

/// Slave id of the SUNON 12 on the shared RS485 bus: the Modbus SN
/// field on the inverter screen (default 01). A firmware update can
/// reset Modbus SN to 00, which silences the unit — the live scan
/// confirms the SN before trusting it.
pub const SLAVE_ID: u8 = 1;

/// Register map: Deye SG01LP1 single-phase proxy (see module docs).
/// Addresses are DECIMAL, base-0, as the community sources number
/// them (add +1 for base-1 tools).
pub const REGISTERS: &[Register] = &[
    Register { addr: 76, count: 1, kind: RegKind::U16, name: "Daily grid import", unit: "kWh", scale: 0.1, offset: 0.0 },
    Register { addr: 84, count: 1, kind: RegKind::U16, name: "Daily load", unit: "kWh", scale: 0.1, offset: 0.0 },
    Register { addr: 108, count: 1, kind: RegKind::U16, name: "Daily PV generation", unit: "kWh", scale: 0.1, offset: 0.0 },
    Register { addr: 169, count: 1, kind: RegKind::I16, name: "Total active grid power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 183, count: 1, kind: RegKind::U16, name: "Battery voltage", unit: "V", scale: 0.01, offset: 0.0 },
    Register { addr: 184, count: 1, kind: RegKind::U16, name: "Battery SOC", unit: "%", scale: 1.0, offset: 0.0 },
    Register { addr: 186, count: 1, kind: RegKind::I16, name: "PV1 power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 190, count: 1, kind: RegKind::I16, name: "Battery output power", unit: "W", scale: 1.0, offset: 0.0 },
    Register { addr: 191, count: 1, kind: RegKind::I16, name: "Battery output current", unit: "A", scale: 0.01, offset: 0.0 },
];

/// Inverter-domain headline addresses the gateway decodes. Solar is
/// PV1 power ONLY (186) — PV2 / PV total were not established from
/// the sources checked, so the panel shows PV1 until the live scan
/// pins the rest down. No AC voltage/frequency, load power, or
/// inverter temperature registers are established for this map.
pub const INVERTER_ADDRS: InverterAddrs = InverterAddrs {
    solar_power: Some(186),
    solar_today: Some(108),
    load_power: None,
    load_today: Some(84),
    ac_voltage: None,
    ac_freq: None,
    inverter_temp: None,
    pv_strings: &[],
};

/// Uniform profile handle for the scanner/gateway. Battery power and
/// current are positive while DISCHARGING (Deye convention, opposite
/// to PACE); the gateway decodes them as reported and the daemon
/// inverts them to its own convention.
pub const PROFILE: crate::batteries::Profile = crate::batteries::Profile {
    brand: "deye",
    name: NAME,
    support: crate::batteries::Support::Documented,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_HOLDING,
    pack_access: crate::batteries::PackAccess::NotOnPackBus,
    rtu: Some(BusConfig {
        baud: 9600,
        parity: Parity::None,
        stop_bits: Some(1),
    }),
    charge: None,
    soc_addr: Some(184),
    voltage_addr: Some(183),
    current_addr: Some(191),
    power_addr: Some(190),
    pack_count_addr: None,
    temp_addr: None,
    cycles_addr: None,
    inverter: Some(&INVERTER_ADDRS),
};

/// Inverter card title on the clean-room UI.
pub const INVERTER_CARD_TITLE: &str = "INVERTER - SUNON 12";
/// Inverter subscreen header on the wireframe UI.
pub const INVERTER_HEADER: &str = "INVERTER · SUNON 12";
/// "DEYE SG01LP1 · 12 KW" — inverter subscreen model line.
pub const OEM_RATING: &str = "DEYE SG01LP1 · 12 KW";
/// "DEYE SG01LP1 FAMILY · 12 KW" — inverter subscreen family line.
pub const OEM_FAMILY_RATING: &str = "DEYE SG01LP1 FAMILY · 12 KW";
