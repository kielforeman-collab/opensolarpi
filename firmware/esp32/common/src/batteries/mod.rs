//! Per-brand battery profiles: one module per battery brand the light
//! monitor can read, in the same style as `crate::inverters` (pub const
//! tables in flash — a brand's data costs flash, not RAM, and only the
//! installed battery's record is ever read).
//!
//! Source: the top-10 solar battery brands in Vancouver research
//! (researched 9–10 Dec 2026; `~/workspace/research_notes/
//! vancouver-bc-top-10-solar-battery-brands-20261210-0312/report.md` and
//! the `top-10-solar-battery-brands-in-vancouver` space page). Every
//! fact in a brand module comes from that research or from a vendor
//! document it cites; where no vendor Modbus map exists the module
//! says so and its register table is empty. **No register address in
//! here is invented.**
//!
//! Open-brands rule: only open brands get full support. The two closed
//! brands in the top 10 — Tesla (Powerwall 3, cloud/app-only, no local
//! port, no local API) and FranklinWH (aPower, app/aGate only, no
//! published map) — have NO module here, per the research's support
//! plan. They appear in the ranking for completeness only.
//!
//! Honest support levels (every brand carries one — see `Support`):
//! - `Documented`: vendor-published Modbus register map transcribed
//!   into `REGISTERS` (Sigenergy V1.7, SOK PACE-BMS V1.3, SunSpec
//!   common block for SolarEdge / Enphase). Unverified by live scan.
//! - `ViaInverter`: local CAN/RS485 closed-loop to a paired inverter,
//!   but no battery-direct Modbus map published — read it through the
//!   inverter, not by polling the BMS directly (EG4, RUiXU, Pytes,
//!   Fortress, EP Cube, Pylontech, MidNite, Discover, Canbat, BYD,
//!   HUBLiON rackmount, Rolls STACK-LV).
//! - `ChargeTable`: no bus at all — the published charge-voltage
//!   table IS the integration surface (Rolls lead-acid, HUBLiON
//!   enclosed, HubPower lead-acid lines).
//! - `Stub`: named placeholder — the interface or protocol status is
//!   unverified (Eguana; Victron lithium via GX, where the register
//!   range is documented but the per-register table still awaits
//!   transcription from Victron's Excel register list).
//!
//! The reference pack is the RUiXU RX-LFP48100 (5,120 Wh, 51.2 V
//! nominal) — 10 of them make the 51.2 kWh bank in `model::BANK_KWH`.
//! Its module (`ruixu`) is fully populated from the existing model
//! data plus the research (Cabin Depot section).
//!
//! The `Profile` struct is the uniform handle the scanner
//! (`crate::scanner`) and gateway (`crate::gateway`) look a brand up
//! by: register table, poll function code, pack-bus access, RTU
//! settings, and the headline addresses (SOC / voltage / current /
//! power / pack count) the gateway decodes into its single read-only
//! view. Brand modules additionally carry their own detailed consts
//! (models, capacities, charge tables) for the UI and docs.

pub mod byd;
pub mod canbat;
pub mod discover;
pub mod eg4;
pub mod eguana;
pub mod enphase;
pub mod epcube;
pub mod fortress;
pub mod hublion;
pub mod hubpower;
pub mod midnite;
pub mod pylontech;
pub mod pytes;
pub mod rolls;
pub mod ruixu;
pub mod sigenergy;
pub mod sok;
pub mod solaredge;
pub mod sunspec;
pub mod victron;

pub use crate::inverters::{RegKind, Register};

/// How far a brand's support has actually been verified. Every brand
/// module carries one as `SUPPORT`, with a `SUPPORT_NOTE` saying what
/// is still missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// Vendor-published Modbus register map transcribed into
    /// `REGISTERS`. Unverified by live scan.
    Documented,
    /// Local CAN/RS485 closed-loop to a paired inverter; no
    /// battery-direct Modbus map published. Read via the inverter.
    ViaInverter,
    /// No bus at all; the published charge-voltage table is the
    /// integration surface.
    ChargeTable,
    /// Named placeholder: interface or protocol status unverified.
    Stub,
}

/// One published charge-voltage setpoint set for a bank voltage.
/// `bulk_v` / `absorb_v` are the bulk and absorption voltages; for
/// Rolls flooded they are the same row of the published table. Where
/// the vendor publishes a range (HUBLiON 14.5–14.6 V), bulk is the low
/// end and absorb the high end — see the brand module's docs.
/// `equalize_v` is a (low, high) range when the vendor publishes one,
/// `None` when the vendor gives no equalization voltage (AGM, gel).
#[derive(Clone, Copy, Debug)]
pub struct ChargeSetpoint {
    /// Bank voltage this setpoint is for (12.0, 24.0, 48.0, 51.2).
    pub bank_v: f32,
    /// Bulk voltage, V.
    pub bulk_v: f32,
    /// Absorption voltage, V.
    pub absorb_v: f32,
    /// Float voltage, V.
    pub float_v: f32,
    /// Equalization voltage range, V — `None` if the vendor publishes none.
    pub equalize_v: Option<(f32, f32)>,
}

/// A published charge-voltage table: one chemistry, one temperature
/// compensation, one setpoint set per bank voltage.
#[derive(Clone, Copy, Debug)]
pub struct ChargeTable {
    /// Chemistry this table is for ("flooded lead-acid", ...).
    pub chemistry: &'static str,
    /// Temperature compensation, mV/°C/cell (Rolls: 5.0).
    pub temp_comp_mv_per_c_per_cell: f32,
    /// Setpoint sets, one per bank voltage.
    pub sets: &'static [ChargeSetpoint],
}

impl ChargeTable {
    /// The setpoint set for a bank voltage, if the table has one.
    pub const fn for_bank(self, bank_v: f32) -> Option<&'static ChargeSetpoint> {
        let mut i = 0;
        while i < self.sets.len() {
            if self.sets[i].bank_v == bank_v {
                return Some(&self.sets[i]);
            }
            i += 1;
        }
        None
    }
}

/// How the panel reaches the packs on the pack bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackAccess {
    /// The Pack 1 BMS master aggregates all packs — poll the master,
    /// never assume a direct per-pack connection.
    ViaMaster,
    /// Each pack is its own Modbus slave (DIP-selected address, e.g.
    /// PACE 0x00–0x0F) — sweep slaves `0..max_packs`.
    PerPackSlave {
        /// How many pack slaves to sweep (DIP address space).
        max_packs: u8,
    },
    /// No pack-bus access: the battery is read via the inverter
    /// (closed-loop) or has no bus at all (charge table).
    NotOnPackBus,
}

/// Parity for a Modbus RTU bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parity {
    /// No parity (8N1 etc.).
    None,
    /// Even parity.
    Even,
    /// Odd parity.
    Odd,
    /// The vendor doc does not state the parity — not assumed.
    Unknown,
}

/// RS485 RTU settings for a bus, when the vendor publishes them.
/// `None` parity / stop bits means the doc does not state them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusConfig {
    /// Baud rate.
    pub baud: u32,
    /// Parity.
    pub parity: Parity,
    /// Stop bits (1 or 2); `None` when the doc does not state it.
    pub stop_bits: Option<u8>,
}

/// The uniform handle for one battery brand: what the scanner and
/// gateway look up. Brand modules additionally carry their own
/// detailed consts (models, capacities, charge tables).
#[derive(Clone, Copy, Debug)]
pub struct Profile {
    /// Registry key (module name, e.g. `"ruixu"`).
    pub brand: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Honest support level.
    pub support: Support,
    /// Read-only register table (empty where no vendor map exists).
    pub registers: &'static [Register],
    /// Modbus function code to poll with (FC03 holding / FC04 input).
    pub poll_fc: u8,
    /// How the packs are reached on the pack bus.
    pub pack_access: PackAccess,
    /// RTU settings when the vendor publishes them.
    pub rtu: Option<BusConfig>,
    /// Published charge-voltage table, if the brand has one.
    pub charge: Option<&'static ChargeTable>,
    /// Headline addresses the gateway decodes into its view, where
    /// the brand's map has them. `None` = not in the published map.
    /// SOC, %.
    pub soc_addr: Option<u16>,
    /// Pack/bus voltage, V.
    pub voltage_addr: Option<u16>,
    /// Pack current, A (+ charging).
    pub current_addr: Option<u16>,
    /// Pack/battery power, W (+ charging).
    pub power_addr: Option<u16>,
    /// Number of packs in the stack, if the map reports it.
    pub pack_count_addr: Option<u16>,
    /// First pack temperature, °C (per-pack slots).
    pub temp_addr: Option<u16>,
    /// Charge-cycle count (per-pack slots).
    pub cycles_addr: Option<u16>,
    /// Inverter-domain headline addresses (solar / load / AC), for
    /// profiles that ARE an inverter (or expose inverter registers).
    /// `None` for pure battery profiles. The gateway decodes these
    /// into its view; `apply_to_state` maps them into `SystemState`.
    pub inverter: Option<&'static InverterAddrs>,
}

/// (voltage, current, power) register addresses for one PV string,
/// in string order. The gateway decodes them into `SystemState.strings`.
#[derive(Clone, Copy, Debug)]
pub struct PvStringAddrs {
    /// String voltage register, V.
    pub volts: u16,
    /// String current register, A.
    pub amps: u16,
    /// String power register, W.
    pub power: u16,
}

/// Headline addresses for the inverter domain: the registers the
/// gateway decodes into solar / load / AC readings. Every address is
/// `Option` — `None` means the brand's map does not report that value
/// (the reading stays "—", never synthesized).
#[derive(Clone, Copy, Debug)]
pub struct InverterAddrs {
    /// Total PV power, W.
    pub solar_power: Option<u16>,
    /// Today's PV energy, kWh.
    pub solar_today: Option<u16>,
    /// Total load power, W.
    pub load_power: Option<u16>,
    /// Today's load energy, kWh.
    pub load_today: Option<u16>,
    /// AC output voltage, V (off-grid output R-phase where the map has one).
    pub ac_voltage: Option<u16>,
    /// AC output frequency, Hz.
    pub ac_freq: Option<u16>,
    /// Inverter (sink) temperature, °C.
    pub inverter_temp: Option<u16>,
    /// Per-string PV addresses, in string order (empty where the map
    /// does not establish per-string V/I/P).
    pub pv_strings: &'static [PvStringAddrs],
}

/// Registry keys, one per brand module.
pub const BRANDS: &[&str] = &[
    "ruixu",
    "sigenergy",
    "solaredge",
    "enphase",
    "eg4",
    "pytes",
    "fortress",
    "epcube",
    "rolls",
    "sok",
    "pylontech",
    "midnite",
    "discover",
    "canbat",
    "byd",
    "eguana",
    "hublion",
    "hubpower",
    "victron",
];

/// Every brand profile, in registry order.
pub const PROFILES: &[&Profile] = &[
    &ruixu::PROFILE,
    &sigenergy::PROFILE,
    &solaredge::PROFILE,
    &enphase::PROFILE,
    &eg4::PROFILE,
    &pytes::PROFILE,
    &fortress::PROFILE,
    &epcube::PROFILE,
    &rolls::PROFILE,
    &sok::PROFILE,
    &pylontech::PROFILE,
    &midnite::PROFILE,
    &discover::PROFILE,
    &canbat::PROFILE,
    &byd::PROFILE,
    &eguana::PROFILE,
    &hublion::PROFILE,
    &hubpower::PROFILE,
    &victron::PROFILE,
];

/// Look a brand profile up by registry key. `None` for an unknown
/// brand (including the closed ones — Tesla and FranklinWH have no
/// profile by design).
pub fn profile(brand: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.brand == brand).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modbus::{FC_READ_HOLDING, FC_READ_INPUT};

    fn assert_table_well_formed(regs: &[Register]) {
        // No duplicate addresses; count matches kind; every entry named.
        for (i, r) in regs.iter().enumerate() {
            for other in &regs[i + 1..] {
                assert_ne!(r.addr, other.addr, "duplicate register {}", r.addr);
            }
            match r.kind {
                RegKind::U16 | RegKind::I16 => assert_eq!(r.count, 1, "{}", r.name),
                RegKind::U32 | RegKind::I32 => assert_eq!(r.count, 2, "{}", r.name),
                RegKind::Str => assert!(r.count >= 1, "{}", r.name),
            }
            assert!(r.scale > 0.0, "{}", r.name);
            assert!(!r.name.is_empty(), "register at {} has no name", r.addr);
        }
    }

    #[test]
    fn registry_resolves_every_brand() {
        assert_eq!(BRANDS.len(), PROFILES.len());
        for key in BRANDS {
            assert!(profile(key).is_some(), "brand {key} has no profile");
        }
        for p in PROFILES {
            assert!(
                BRANDS.contains(&p.brand),
                "profile {} not in BRANDS",
                p.brand
            );
            assert!(p.poll_fc == FC_READ_HOLDING || p.poll_fc == FC_READ_INPUT);
        }
        // No duplicate keys.
        for (i, a) in BRANDS.iter().enumerate() {
            for b in &BRANDS[i + 1..] {
                assert_ne!(a, b);
            }
        }
        // The closed brands have no profile, by design.
        assert!(profile("tesla").is_none());
        assert!(profile("franklinwh").is_none());
    }

    #[test]
    fn register_tables_are_well_formed() {
        for p in PROFILES {
            assert_table_well_formed(p.registers);
        }
    }

    #[test]
    fn support_levels_are_honest() {
        for p in PROFILES {
            match p.support {
                // A documented map means a real transcribed table.
                Support::Documented => {
                    assert!(
                        !p.registers.is_empty(),
                        "{} is Documented but has no register table",
                        p.brand
                    );
                }
                // A charge-table brand means a real published table.
                Support::ChargeTable => {
                    assert!(
                        p.charge.is_some(),
                        "{} is ChargeTable but has no charge table",
                        p.brand
                    );
                }
                // A stub has nothing to implement yet.
                Support::Stub => {
                    assert!(
                        p.registers.is_empty(),
                        "{} is a Stub but carries registers",
                        p.brand
                    );
                    assert!(
                        p.charge.is_none(),
                        "{} is a Stub but carries a charge table",
                        p.brand
                    );
                }
                Support::ViaInverter => {}
            }
        }
        // Spot-check the levels themselves.
        assert_eq!(ruixu::SUPPORT, Support::Documented);
        assert_eq!(sigenergy::SUPPORT, Support::Documented);
        assert_eq!(sok::SUPPORT, Support::Documented);
        assert_eq!(solaredge::SUPPORT, Support::Documented);
        assert_eq!(enphase::SUPPORT, Support::Documented);
        assert_eq!(rolls::SUPPORT, Support::ChargeTable);
        assert_eq!(hubpower::SUPPORT, Support::ChargeTable);
        assert_eq!(eguana::SUPPORT, Support::Stub);
        assert_eq!(victron::SUPPORT, Support::Stub);
    }

    #[test]
    fn ruixu_reference_pack_matches_model() {
        // The reference pack: 5,120 Wh, 51.2 V nominal, 100 Ah.
        assert!((ruixu::CAPACITY_KWH - 5.12).abs() < 0.001);
        assert!((ruixu::NOMINAL_V - 51.2).abs() < 0.001);
        assert_eq!(ruixu::CAPACITY_AH, 100);
        // 10 packs make the bank the model crate already describes.
        assert_eq!(ruixu::PACKS_PER_SYSTEM, open_solar_esp32_model::PACK_COUNT);
        assert!(
            (ruixu::PACKS_PER_SYSTEM as f32 * ruixu::CAPACITY_KWH
                - open_solar_esp32_model::BANK_KWH)
                .abs()
                < 0.001
        );
    }

    #[test]
    fn rolls_charge_tables_match_published_values() {
        // Flooded, regular cycling, 48 V: 60.00 bulk/absorb, 54.00
        // float, 62.4–63.6 equalize (Rolls Flooded Maintenance Log Book).
        let flooded = rolls::FLOODED.charge.unwrap();
        let reg = flooded.for_bank(48.0).unwrap();
        assert!((reg.bulk_v - 60.00).abs() < 0.01);
        assert!((reg.absorb_v - 60.00).abs() < 0.01);
        assert!((reg.float_v - 54.00).abs() < 0.01);
        assert_eq!(reg.equalize_v, Some((62.4, 63.6)));
        // AGM, 48 V: 58.80 charge, 55.20 float, no equalize (Rolls AGM
        // Charging Parameters).
        let agm = rolls::AGM.charge.unwrap();
        let a48 = agm.for_bank(48.0).unwrap();
        assert!((a48.bulk_v - 58.80).abs() < 0.01);
        assert!((a48.float_v - 55.20).abs() < 0.01);
        assert_eq!(a48.equalize_v, None);
        // Gel, 48 V: 57.12 charge, 54.72 float (Surrette OPzV datasheets).
        let gel = rolls::GEL.charge.unwrap();
        let g48 = gel.for_bank(48.0).unwrap();
        assert!((g48.bulk_v - 57.12).abs() < 0.01);
        assert!((g48.float_v - 54.72).abs() < 0.01);
        assert_eq!(g48.equalize_v, None);
    }

    #[test]
    fn hublion_enclosed_charge_matches_manual_v2() {
        // HUBLiON Manual v2 (Dec 2025): 51.2 V bulk/abs 58.0–58.4 V,
        // float 54.8 V. Stored as bulk 58.0 / absorb 58.4.
        let table = hublion::PROFILE.charge.unwrap();
        let s = table.for_bank(51.2).unwrap();
        assert!((s.bulk_v - 58.0).abs() < 0.01);
        assert!((s.absorb_v - 58.4).abs() < 0.01);
        assert!((s.float_v - 54.8).abs() < 0.01);
    }

    #[test]
    fn headline_addresses_are_in_the_table() {
        // Every headline address a profile claims must actually be in
        // its register table — otherwise the gateway would poll for a
        // value the brand never publishes.
        for p in PROFILES {
            for addr in [
                p.soc_addr,
                p.voltage_addr,
                p.current_addr,
                p.power_addr,
                p.pack_count_addr,
                p.temp_addr,
                p.cycles_addr,
            ]
            .into_iter()
            .flatten()
            {
                assert!(
                    p.registers.iter().any(|r| r.addr == addr),
                    "{} headline address {addr} is not in its table",
                    p.brand
                );
            }
            // Same rule for the inverter-domain addresses.
            if let Some(inv) = p.inverter {
                for addr in [
                    inv.solar_power,
                    inv.solar_today,
                    inv.load_power,
                    inv.load_today,
                    inv.ac_voltage,
                    inv.ac_freq,
                    inv.inverter_temp,
                ]
                .into_iter()
                .flatten()
                {
                    assert!(
                        p.registers.iter().any(|r| r.addr == addr),
                        "{} inverter address {addr} is not in its table",
                        p.brand
                    );
                }
                for s in inv.pv_strings {
                    for addr in [s.volts, s.amps, s.power] {
                        assert!(
                            p.registers.iter().any(|r| r.addr == addr),
                            "{} PV string address {addr} is not in its table",
                            p.brand
                        );
                    }
                }
            }
        }
    }
}
