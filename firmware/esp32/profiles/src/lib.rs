//! Generated inverter/battery register tables for the OpenSolarPi
//! ESP32 light monitor.
//!
//! The YAML profiles under `edge/profiles/` are the single source of
//! truth — the same files the Pi daemon polls with. `build.rs`
//! generates every table in this crate from them at build time; no
//! hand-maintained register table lives here or in
//! `open-solar-esp32-common`. Touch a YAML and the panel tables
//! follow on the next build (cargo reruns the generator only when a
//! profile YAML changes).
//!
//! What gets generated: one module per profile that carries a
//! `firmware.brand_key` (plus `sunspec_common`), under `batteries::`
//! or `inverters::` by kind — `NAME`, `SUPPORT`, `SUPPORT_NOTE`,
//! `REGISTERS`, `PROFILE`, charge tables, and `INVERTER_ADDRS` where
//! the YAML declares them. Profiles without a brand key are
//! daemon-only until the panel adopts them (add a brand key, and a
//! `panel_battery_order` to join the battery registry, a
//! `panel_inverter_order` to join the inverter registry — the two
//! registries are the settings brand picker's lists).
//!
//! The panel's view can honestly differ from the daemon's, and the
//! difference is declared in the YAML `firmware:` block, not in Rust:
//! `panel_support` / `panel_support_note` / `panel_pack_access`
//! override the daemon-facing fields, `panel_registers: none` keeps
//! a daemon-polled map off the panel (battery read via its paired
//! inverter), `panel_registers: sunspec_common` shares the SunSpec
//! probe block, and `panel_exclude_fields` trims daemon-only metrics
//! (device-info blocks) out of the panel table. See
//! `opensolar-core`'s `FirmwareMeta` for the full schema.
//!
//! Generation rules worth knowing:
//! - Register name = `panel_label`, else `label`, else the field
//!   name. Unit/scale/offset/count come straight from the metric.
//! - `invert_sign` IS applied on the panel too (Dec 13, 2026 fix):
//!   the YAML declares the canonical convention (battery power
//!   positive = charging), so a register that reports positive
//!   while discharging is negated in `Register::decode`, exactly as
//!   the daemon does. Panel scales stay positive; `invert` carries
//!   the flip. (The SUNON 12 Sumry map needs no flip: Sumry battery
//!   power/current are already positive while charging.)
//! - Little-endian 32-bit metrics (`u32_le`/`i32_le`) cannot be
//!   represented in the panel table (the gateway combines high word
//!   first). Including one in a panel table fails the build with a
//!   clear message instead of generating a silently wrong decode.
//! - A `verified` support level fails the build: no brand is
//!   live-scan verified yet, and the panel enums have no such
//!   variant. Add the variant deliberately when a scan earns it.
//! - Schema drift fails the build: unknown `firmware:`/metric keys,
//!   duplicate brand keys or registry orders, exclude-fields that
//!   match no metric, headline addresses outside the generated
//!   table, and duplicate register addresses are all build errors
//!   naming the YAML file.
//!
//! Read-only throughout: these are read tables and poll identities.
//! There is no write path anywhere in this crate, and the generator
//! stays locked (no Modbus generator register exists on either
//! designed-for inverter — see the YAML provenance notes).

/// How far a battery brand's support has actually been verified.
/// Every generated battery module carries one as `SUPPORT`, with a
/// `SUPPORT_NOTE` saying what is still missing.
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

/// How far an inverter brand's support has actually been verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InverterSupport {
    /// The panel is built for this inverter (the designed-for brand),
    /// but its register map is not yet transcribed and the UI runs on
    /// demo data only. (No brand is at this level today.)
    DesignedFor,
    /// Register map implemented from cited vendor documentation, but
    /// no live scan has verified it against real hardware.
    Documented,
    /// A named placeholder only: no vendor register map could be
    /// found, so there is nothing to implement yet. Needs a vendor
    /// doc or a live scan before any register goes in.
    Stub,
    /// Register map confirmed by a live scan on real hardware.
    Verified,
}

/// The shape of one Modbus value in a brand's register map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegKind {
    /// Unsigned 16-bit, one register.
    U16,
    /// Signed 16-bit, one register.
    I16,
    /// Unsigned 32-bit, two registers (high word first).
    U32,
    /// Signed 32-bit, two registers (high word first).
    I32,
    /// Packed ASCII string, `count` registers, two chars each.
    Str,
}

/// One read-only Modbus register (or register pair/string) a brand
/// exposes, as printed in the vendor's own register map. `addr` is
/// the wire address (0-based) exactly as the vendor doc numbers it.
/// Decoded value = `raw * scale + offset`, where `raw` is the
/// register value (for 32-bit kinds, the two registers combined high
/// word first). For `Str` kinds `scale`/`offset` are meaningless.
#[derive(Clone, Copy, Debug)]
pub struct Register {
    /// Wire address (0-based), as the vendor doc numbers it.
    pub addr: u16,
    /// Registers to read (1, 2 for 32-bit, 8/10 for strings).
    pub count: u8,
    /// Value shape.
    pub kind: RegKind,
    /// What it is, in the vendor doc's own words.
    pub name: &'static str,
    /// Unit ("V", "A", "W", "%", "°C", "" for unitless/strings).
    pub unit: &'static str,
    /// Multiply the raw value by this.
    pub scale: f32,
    /// Add this after scaling (Kelvin-to-Celsius is -273).
    pub offset: f32,
    /// Negate after scaling+offset (YAML `invert_sign`): the device
    /// reports the opposite sign to the canonical convention.
    pub invert: bool,
}

impl Register {
    /// Decode a raw (already combined for 32-bit kinds) value.
    pub const fn decode(self, raw: i32) -> f32 {
        let v = raw as f32 * self.scale + self.offset;
        if self.invert {
            -v
        } else {
            v
        }
    }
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

/// The uniform handle for one brand: what the scanner and gateway
/// look up. Brand modules in `open-solar-esp32-common` additionally
/// carry their own detailed consts (models, capacities, quirks).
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
    /// Total grid power, W (+ importing).
    pub grid_power: Option<u16>,
    /// Generator/AUX port power, W.
    pub gen_power: Option<u16>,
    /// Per-string PV addresses, in string order (empty where the map
    /// does not establish per-string V/I/P).
    pub pv_strings: &'static [PvStringAddrs],
}

// Generated from edge/profiles/*.yaml by build.rs — do not edit.
include!(concat!(env!("OUT_DIR"), "/generated.rs"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_resolves_every_brand() {
        assert_eq!(batteries::BRANDS.len(), batteries::PROFILES.len());
        for key in batteries::BRANDS {
            assert!(
                batteries::profile(key).is_some(),
                "brand {key} has no profile"
            );
        }
        // The closed brands have no profile, by design.
        assert!(batteries::profile("tesla").is_none());
        assert!(batteries::profile("franklinwh").is_none());
    }

    #[test]
    fn generated_tables_are_well_formed() {
        for p in batteries::PROFILES {
            for (i, r) in p.registers.iter().enumerate() {
                for other in &p.registers[i + 1..] {
                    assert_ne!(r.addr, other.addr, "{} duplicate {}", p.brand, r.addr);
                }
                assert!(r.scale > 0.0, "{} {}", p.brand, r.name);
                assert!(
                    !r.name.is_empty(),
                    "{} register {} unnamed",
                    p.brand,
                    r.addr
                );
            }
            // Headline addresses must be in the generated table.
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
                    "{} headline {addr} not in table",
                    p.brand
                );
            }
        }
    }

    #[test]
    fn reference_pack_matches_model() {
        // 10 x RX-LFP48100 (5,120 Wh) = the 51.2 kWh bank.
        assert_eq!(10, open_solar_esp32_model::PACK_COUNT);
        assert!((10.0 * 5.12 - open_solar_esp32_model::BANK_KWH).abs() < 0.001);
        let p = batteries::profile("ruixu").unwrap();
        assert_eq!(p.support, Support::Documented);
        assert!(!p.registers.is_empty());
    }

    #[test]
    fn panel_view_matches_declared_scope() {
        // Registry size and the designed-for tables' scope, as
        // declared by the YAML panel_* fields.
        assert_eq!(batteries::BRANDS.len(), 19);
        assert_eq!(inverters::ruixu::REGISTERS.len(), 148); // 158 metrics - 10 device-info
        assert_eq!(inverters::sunon12::REGISTERS.len(), 38); // 29 live + 9 read-only settings, all panel-visible
        assert_eq!(inverters::victron::REGISTERS.len(), 19); // gen_power excluded
        assert_eq!(inverters::eg4::REGISTERS.len(), 0); // panel_registers: none
        assert_eq!(batteries::eg4::REGISTERS.len(), 0); // read via inverter
        assert_eq!(batteries::pylontech::REGISTERS.len(), 0);
        assert_eq!(batteries::enphase::REGISTERS.len(), 8); // SunSpec common block
        assert_eq!(batteries::solaredge::REGISTERS.len(), 8);
        assert_eq!(batteries::ruixu::REGISTERS.len(), 34);
        assert_eq!(batteries::sok::REGISTERS.len(), 37);
        assert_eq!(batteries::sigenergy::REGISTERS.len(), 31);
    }

    #[test]
    fn sunon12_sumry_map_shape_sign_and_dashes() {
        // SUNON 12 = Sumry GES48120 (Dec 13, 2026): 38 registers,
        // battery +charging with NO sign flip anywhere, and no
        // invented per-leg/gen/counter registers (honest dashes).
        let regs = inverters::sunon12::REGISTERS;
        assert_eq!(regs.len(), 38);
        assert!(regs.iter().all(|r| !r.invert), "Sumry needs no invert_sign");
        let addrs: Vec<u16> = regs.iter().map(|r| r.addr).collect();
        for want in [
            100, 201, 233, 234, 254, 277, 278, 279, 280, 351, 389, 605, 606, 607, 691,
        ] {
            assert!(addrs.contains(&want), "missing Sumry register {want}");
        }
        // Old Deye proxy headline addresses are gone.
        for gone in [169, 183, 184, 186, 190, 191] {
            assert!(!addrs.contains(&gone), "Deye register {gone} survived");
        }
        // Battery power/current decode +charging straight off the wire.
        let batt_w = regs.iter().find(|r| r.addr == 279).unwrap();
        assert_eq!(batt_w.decode(3180), 3180.0);
        assert_eq!(batt_w.decode(-1200), -1200.0);
        let p = inverters::profile("sunon12").unwrap();
        let inv = p.inverter.unwrap();
        assert_eq!(inv.solar_power, Some(302));
        assert_eq!(inv.load_power, Some(254));
        assert_eq!(inv.gen_power, None);
        assert_eq!(inv.solar_today, None);
        assert_eq!(inv.load_today, None);
        assert_eq!(inv.pv_strings.len(), 2);
    }

    #[test]
    fn inverter_lookup_resolves_designed_for_brands() {
        assert_eq!(inverters::profile("ruixu").unwrap().brand, "ruixu");
        assert_eq!(inverters::profile("sunon12").unwrap().brand, "sunon12");
        // Battery-registry fallback for SunSpec plant brands.
        assert_eq!(inverters::profile("sigenergy").unwrap().brand, "sigenergy");
        assert!(inverters::profile("nope").is_none());
    }

    #[test]
    fn inverter_registry_is_the_picker_list() {
        // Designed-for brands first, then the honest stubs / no-RTU
        // brands — each resolving to its OWN profile, never to a
        // same-keyed battery table.
        assert_eq!(
            inverters::BRANDS,
            &["ruixu", "sunon12", "eg4", "victron", "schneider"]
        );
        assert_eq!(inverters::BRANDS.len(), inverters::PROFILES.len());
        for key in inverters::BRANDS {
            assert!(inverters::profile(key).is_some(), "brand {key}");
        }
        let eg4 = inverters::profile("eg4").unwrap();
        assert_eq!(eg4.support, Support::Stub);
        assert!(eg4.registers.is_empty());
        // Victron/Schneider are Modbus-TCP brands: documented tables,
        // no RTU settings the panel could poll with.
        for key in ["victron", "schneider"] {
            let p = inverters::profile(key).unwrap();
            assert!(!p.registers.is_empty(), "{key}");
            assert!(p.rtu.is_none(), "{key}");
        }
    }
}
