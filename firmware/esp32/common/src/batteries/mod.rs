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
//! view.
//!
//! The register tables, profiles, support levels and charge tables
//! are GENERATED from the canonical YAML in `edge/profiles/` by the
//! `open-solar-esp32-profiles` crate's build.rs — edit the YAML
//! (including its `panel_*` firmware fields), never a table here.
//! The brand modules below carry only what the YAML does not: models,
//! capacities, protocol quirks and provenance docs for the UI.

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

pub use open_solar_esp32_profiles::{
    batteries::{profile, BRANDS, PROFILES},
    BusConfig, ChargeSetpoint, ChargeTable, InverterAddrs, PackAccess, Parity, Profile,
    PvStringAddrs, RegKind, Register, Support,
};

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
