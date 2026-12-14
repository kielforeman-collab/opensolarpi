//! Per-brand inverter modules: one file per inverter brand the light
//! monitor can talk to.
//!
//! Each brand module is the single home for that brand's facts: name,
//! rating, register map, poll identity (which channel/slave/unit and
//! which transport), and protocol quirks. The shared Modbus
//! frame/transport layer stays in `crate::modbus` (function codes,
//! frame building, transact, read_registers, `UartIo`) — it is
//! transport, not brand-specific — and the per-variant channel shapes
//! (which UART, which pins, which bus) stay in their crates.
//!
//! Honest support levels (every brand carries one — see `Support`):
//! - RUiXU RX-12K: the panel's designed-for inverter; its register map
//!   is the SAJ H2 proxy from the community integration, unverified by
//!   live scan.
//! - RUiXU SUNON 12 (Sumry-family GES48120): Sumry map from open
//!   sources, unverified by live scan. (The Dec 10 Deye SG01LP1
//!   proxy was wrong hardware identity and is gone.)
//! - Victron, Schneider: register map implemented from cited vendor
//!   documentation, but no live scan has verified it on hardware.
//! - EG4: a clearly-marked stub — no vendor register map could be
//!   found, so there is nothing to implement yet.
//!
//! No register address in here is invented. A map entry cites the
//! vendor document it came from in its module docs; where no vendor
//! doc exists the module says so and its register table is empty.
//! A live Phase 3 scan (PLAN.md §8) is what promotes a brand from
//! `Documented` to `Verified` — and what fills in a stub.
//!
//! The scanner and gateway look an inverter brand up through
//! `profile()` here (same uniform `batteries::Profile` handle the
//! battery brands use, so one decode path serves both buses). Brands
//! whose inverter tables still live in the batteries registry
//! (Sigenergy, SolarEdge — their battery modules hold the plant
//! registers) resolve through the fallback there.
//!
//! The register tables and profiles are GENERATED from the canonical
//! YAML in `edge/profiles/inverters/` by the
//! `open-solar-esp32-profiles` crate's build.rs — edit the YAML
//! (including its `panel_*` firmware fields), never a table here.
//! The brand modules below carry only what the YAML does not: display
//! strings, slave ids, transport quirks and provenance docs.

pub mod sunon12;
pub mod eg4;
pub mod ruixu;
pub mod schneider;
pub mod victron;

pub use open_solar_esp32_profiles::{
    inverters::{profile, BRANDS, PROFILES},
    InverterSupport as Support, RegKind, Register,
};

#[cfg(test)]
mod tests {
    use super::*;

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
    fn register_tables_are_well_formed() {
        assert_table_well_formed(ruixu::REGISTERS);
        assert_table_well_formed(sunon12::REGISTERS);
        assert_table_well_formed(victron::REGISTERS);
        assert_table_well_formed(eg4::REGISTERS);
        assert_table_well_formed(schneider::REGISTERS);
    }

    #[test]
    fn decode_applies_scale_and_offset() {
        // Victron battery voltage: raw 526 -> 52.6 V.
        let v = victron::REGISTERS.iter().find(|r| r.addr == 840).unwrap();
        assert!((v.decode(526) - 52.6).abs() < 0.001);
        // Schneider battery voltage: raw 53100 -> 53.1 V.
        let v = schneider::REGISTERS.iter().find(|r| r.addr == 80).unwrap();
        assert!((v.decode(53100) - 53.1).abs() < 0.001);
        // Schneider battery temperature: raw 29615 -> 23.15 C (K - 273).
        let t = schneider::REGISTERS.iter().find(|r| r.addr == 86).unwrap();
        assert!((t.decode(29615) - 23.15).abs() < 0.01);
    }

    #[test]
    fn support_levels_are_honest() {
        assert_eq!(ruixu::SUPPORT, Support::Documented);
        assert_eq!(sunon12::SUPPORT, Support::Documented);
        assert_eq!(victron::SUPPORT, Support::Documented);
        assert_eq!(eg4::SUPPORT, Support::Stub);
        assert_eq!(schneider::SUPPORT, Support::Documented);
        // The stub has no register map to implement — nothing invented.
        assert!(eg4::REGISTERS.is_empty());
        // The documented brands have a real map.
        assert!(!ruixu::REGISTERS.is_empty());
        assert!(!sunon12::REGISTERS.is_empty());
        assert!(!victron::REGISTERS.is_empty());
        assert!(!schneider::REGISTERS.is_empty());
    }

    #[test]
    fn inverter_profile_headlines_are_in_the_table() {
        // Every headline address an inverter profile claims must
        // actually be in its register table — same rule as the battery
        // registry (see batteries::tests::headline_addresses_are_in_the_table).
        for p in [profile("ruixu").unwrap(), profile("sunon12").unwrap()] {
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

    #[test]
    fn profile_falls_back_to_battery_registry() {
        // Sigenergy/SolarEdge inverter tables still live in the
        // batteries registry — the fallback keeps them resolving.
        assert_eq!(profile("sigenergy").unwrap().brand, "sigenergy");
        assert_eq!(profile("solaredge").unwrap().brand, "solaredge");
        // The inverter registry wins for brands it owns.
        assert_eq!(profile("ruixu").unwrap().brand, "ruixu");
        assert_eq!(profile("sunon12").unwrap().brand, "sunon12");
        assert!(profile("nope").is_none());
    }
}
