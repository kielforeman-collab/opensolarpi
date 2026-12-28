//! Generates the panel register tables from `edge/profiles/*.yaml`.
//!
//! The YAML is the single source of truth (the daemon polls from the
//! same files). This generator is deliberately strict: unknown
//! `firmware:`/metric keys, duplicate brand keys or registry orders,
//! exclude-fields matching no metric, headline addresses outside the
//! generated table, duplicate register addresses, non-positive
//! scales, little-endian 32-bit metrics in a panel table, and a
//! `verified` support level all fail the build naming the YAML file,
//! rather than generating silently wrong tables. See `src/lib.rs`
//! for the panel-view rules (`panel_*` fields).
//!
//! Heliograph-style discipline for *every* profile (not just the
//! panel-adopted set): `validate_all` also fails the build on
//! duplicate profile ids, a missing/unknown support grade, a missing
//! `source_reference` citation, duplicate metric fields or
//! (space, address) pairs, insane scales, and overlapping or
//! oversized `read_blocks`. CI runs this crate's host tests on every
//! PR (the `esp32-profiles` job), so a bad profile fails CI before
//! it can reach a panel or the daemon.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
struct YamlProfile {
    id: String,
    vendor: String,
    model: String,
    kind: String,
    #[serde(default)]
    firmware: Option<Firmware>,
    #[serde(default)]
    source_reference: Option<String>,
    #[serde(default)]
    read_blocks: Vec<ReadBlock>,
    #[serde(default)]
    metrics: Vec<Metric>,
}

#[derive(Debug, Deserialize)]
struct ReadBlock {
    name: String,
    space: String,
    start: u32,
    count: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // nominal_v/capacity_*/rating_kw are schema, not table inputs
struct Firmware {
    #[serde(default)]
    support: Option<String>,
    #[serde(default)]
    support_note: Option<String>,
    #[serde(default)]
    brand_key: Option<String>,
    #[serde(default)]
    panel_name: Option<String>,
    #[serde(default)]
    panel_support: Option<String>,
    #[serde(default)]
    panel_support_note: Option<String>,
    #[serde(default)]
    panel_registers: Option<String>,
    #[serde(default)]
    panel_exclude_fields: Vec<String>,
    #[serde(default)]
    panel_pack_access: Option<String>,
    #[serde(default)]
    panel_battery_order: Option<u16>,
    #[serde(default)]
    panel_inverter_order: Option<u16>,
    #[serde(default)]
    panel_profile_lookup: bool,
    #[serde(default)]
    poll_fc: Option<String>,
    #[serde(default)]
    pack_access: Option<String>,
    #[serde(default)]
    pack_max_slaves: Option<u8>,
    #[serde(default)]
    rtu: Option<Rtu>,
    #[serde(default)]
    no_rtu: bool,
    #[serde(default)]
    nominal_v: Option<f32>,
    #[serde(default)]
    capacity_kwh: Option<f32>,
    #[serde(default)]
    capacity_ah: Option<u16>,
    #[serde(default)]
    rating_kw: Option<f32>,
    #[serde(default)]
    charge_tables: Vec<ChargeTable>,
    #[serde(default)]
    headline: Option<Headline>,
    #[serde(default)]
    inverter_addrs: Option<InverterAddrs>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rtu {
    baud: u32,
    #[serde(default)]
    parity: Option<String>,
    #[serde(default)]
    stop_bits: Option<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChargeTable {
    name: String,
    #[serde(default)]
    primary: bool,
    chemistry: String,
    temp_comp_mv_per_c_per_cell: f32,
    sets: Vec<ChargeSetpoint>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChargeSetpoint {
    bank_v: f32,
    bulk_v: f32,
    absorb_v: f32,
    float_v: f32,
    #[serde(default)]
    equalize_v: Option<(f32, f32)>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Headline {
    #[serde(default)]
    soc: Option<u16>,
    #[serde(default)]
    voltage: Option<u16>,
    #[serde(default)]
    current: Option<u16>,
    #[serde(default)]
    power: Option<u16>,
    #[serde(default)]
    pack_count: Option<u16>,
    #[serde(default)]
    temp: Option<u16>,
    #[serde(default)]
    cycles: Option<u16>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct InverterAddrs {
    #[serde(default)]
    solar_power: Option<u16>,
    #[serde(default)]
    solar_today: Option<u16>,
    #[serde(default)]
    load_power: Option<u16>,
    #[serde(default)]
    load_today: Option<u16>,
    #[serde(default)]
    ac_voltage: Option<u16>,
    #[serde(default)]
    ac_freq: Option<u16>,
    #[serde(default)]
    inverter_temp: Option<u16>,
    #[serde(default)]
    grid_power: Option<u16>,
    #[serde(default)]
    gen_power: Option<u16>,
    #[serde(default)]
    pv_strings: Vec<PvString>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PvString {
    volts: u16,
    amps: u16,
    power: u16,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metric {
    field: String,
    space: String,
    address: u16,
    #[serde(default = "default_data_type")]
    data_type: String,
    #[serde(default = "default_scale")]
    scale: f64,
    #[serde(default)]
    offset: f64,
    // Daemon convention flip; deliberately not applied to the panel
    // table (see lib.rs). Parsed so the key is known, then ignored.
    #[serde(default)]
    #[allow(dead_code)]
    invert_sign: bool,
    #[serde(default)]
    #[allow(dead_code)]
    enum_map: BTreeMap<u16, String>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    panel_label: Option<String>,
    #[serde(default)]
    count: Option<u8>,
}

fn default_data_type() -> String {
    "u16".into()
}
fn default_scale() -> f64 {
    1.0
}

struct Loaded {
    file: String,
    profile: YamlProfile,
}

fn fail(file: &str, msg: String) -> ! {
    panic!("profiles codegen: {file}: {msg}");
}

fn rust_str(s: &str) -> String {
    format!("{s:?}")
}

fn rust_f32(v: f64) -> String {
    // Shortest round-trip-ish form; YAML scales are short decimals.
    let s = format!("{}", v as f32);
    if s.contains('.') || s.contains('e') {
        s
    } else {
        format!("{s}.0")
    }
}

fn opt_u16(v: Option<u16>) -> String {
    match v {
        Some(a) => format!("Some({a})"),
        None => "None".into(),
    }
}

/// Battery-registry support variant for a YAML support string.
fn battery_support(file: &str, support: &str) -> &'static str {
    match support {
        "documented" | "unverified_map" => "Support::Documented",
        "via_inverter" => "Support::ViaInverter",
        "charge_table" => "Support::ChargeTable",
        "stub" => "Support::Stub",
        "verified" => fail(
            file,
            "support `verified` has no panel variant yet — add it deliberately \
             when a live scan earns it"
                .into(),
        ),
        other => fail(file, format!("unknown support level `{other}`")),
    }
}

/// Inverter-module support variant for a YAML support string.
fn inverter_support(file: &str, support: &str) -> &'static str {
    match support {
        "documented" | "unverified_map" => "InverterSupport::Documented",
        "stub" => "InverterSupport::Stub",
        "verified" => "InverterSupport::Verified",
        other => fail(
            file,
            format!("support `{other}` is not an inverter support level"),
        ),
    }
}

fn pack_access(file: &str, fw: &Firmware) -> String {
    let access = fw
        .panel_pack_access
        .as_deref()
        .or(fw.pack_access.as_deref())
        .unwrap_or("not_on_pack_bus");
    match access {
        "via_master" => "PackAccess::ViaMaster".into(),
        "not_on_pack_bus" => "PackAccess::NotOnPackBus".into(),
        "per_pack_slave" => {
            let max = fw
                .pack_max_slaves
                .unwrap_or_else(|| fail(file, "per_pack_slave needs pack_max_slaves".into()));
            format!("PackAccess::PerPackSlave {{ max_packs: {max} }}")
        }
        other => fail(file, format!("unknown pack_access `{other}`")),
    }
}

fn poll_fc(file: &str, fw: &Firmware, metrics: &[Metric]) -> u8 {
    if let Some(fc) = &fw.poll_fc {
        return match fc.as_str() {
            "holding" => 3,
            "input" => 4,
            other => fail(file, format!("unknown poll_fc `{other}`")),
        };
    }
    let mut spaces = BTreeSet::new();
    for m in metrics {
        spaces.insert(m.space.as_str());
    }
    match spaces.len() {
        0 => 4, // mapless convention: FC04 placeholder, never polled
        1 => match spaces.iter().next().unwrap() {
            &"holding" => 3,
            &"input" => 4,
            other => fail(file, format!("unknown metric space `{other}`")),
        },
        _ => fail(
            file,
            "metrics span holding+input; set firmware.poll_fc explicitly".into(),
        ),
    }
}

fn rtu(file: &str, fw: &Firmware) -> String {
    if fw.no_rtu {
        if fw.rtu.is_some() {
            fail(file, "no_rtu and rtu are both set".into());
        }
        return "None".into();
    }
    match &fw.rtu {
        None => "None".into(),
        Some(r) => {
            let parity = match r.parity.as_deref().unwrap_or("unknown") {
                "none" => "Parity::None",
                "even" => "Parity::Even",
                "odd" => "Parity::Odd",
                "unknown" => "Parity::Unknown",
                other => fail(file, format!("unknown parity `{other}`")),
            };
            let stop = match r.stop_bits {
                Some(s) => format!("Some({s})"),
                None => "None".into(),
            };
            format!(
                "Some(BusConfig {{ baud: {}, parity: {parity}, stop_bits: {stop} }})",
                r.baud
            )
        }
    }
}

/// The generated register rows for one profile, as Rust source, plus
/// the address set for headline validation.
fn registers(file: &str, fw: &Firmware, metrics: &[Metric]) -> (String, BTreeSet<u16>) {
    let mode = fw
        .panel_registers
        .as_deref()
        .unwrap_or(if metrics.is_empty() {
            "none"
        } else {
            "metrics"
        });
    match mode {
        "none" => ("&[]".into(), BTreeSet::new()),
        "sunspec_common" => (
            "crate::inverters::sunspec_common::REGISTERS".into(),
            BTreeSet::new(), // headline validation skipped: shared block
        ),
        "metrics" => {
            let exclude: BTreeSet<&str> =
                fw.panel_exclude_fields.iter().map(|s| s.as_str()).collect();
            for name in &exclude {
                if !metrics.iter().any(|m| m.field == *name) {
                    fail(
                        file,
                        format!("panel_exclude_fields names `{name}`, which is not a metric field"),
                    );
                }
            }
            let mut out = String::from("&[\n");
            let mut addrs = BTreeSet::new();
            // Canonical panel order is address order, whatever order
            // the YAML lists metrics in (daemon grouping vs table).
            let mut sorted: Vec<&Metric> = metrics.iter().collect();
            sorted.sort_by_key(|m| m.address);
            for m in sorted {
                if exclude.contains(m.field.as_str()) {
                    continue;
                }
                if !addrs.insert(m.address) {
                    fail(file, format!("duplicate register address {}", m.address));
                }
                let (kind, default_count) = match m.data_type.as_str() {
                    "u16" => ("RegKind::U16", 1),
                    "i16" => ("RegKind::I16", 1),
                    "u32_be" => ("RegKind::U32", 2),
                    "i32_be" => ("RegKind::I32", 2),
                    "str" => ("RegKind::Str", 1),
                    "u32_le" | "i32_le" => fail(
                        file,
                        format!(
                            "metric `{}` is {} — the panel table combines 32-bit \
                             values high word first and cannot represent \
                             little-endian; exclude it from the panel table \
                             or add a RegKind for it deliberately",
                            m.field, m.data_type
                        ),
                    ),
                    other => fail(file, format!("unknown data_type `{other}`")),
                };
                let count = m.count.unwrap_or(default_count);
                match kind {
                    "RegKind::U16" | "RegKind::I16" if count != 1 => fail(
                        file,
                        format!("metric `{}` is 16-bit but count is {count}", m.field),
                    ),
                    "RegKind::U32" | "RegKind::I32" if count != 2 => fail(
                        file,
                        format!("metric `{}` is 32-bit but count is {count}", m.field),
                    ),
                    _ => {}
                }
                if m.scale <= 0.0 {
                    fail(
                        file,
                        format!("metric `{}` has non-positive scale {}", m.field, m.scale),
                    );
                }
                let name = m
                    .panel_label
                    .as_deref()
                    .or(m.label.as_deref())
                    .unwrap_or(&m.field);
                let unit = m.unit.as_deref().unwrap_or("");
                let _ = writeln!(
                    out,
                    "        Register {{ addr: {}, count: {count}, kind: {kind}, name: {}, unit: {}, scale: {}, offset: {}, invert: {} }},",
                    m.address,
                    rust_str(name),
                    rust_str(unit),
                    rust_f32(m.scale),
                    rust_f32(m.offset),
                    m.invert_sign,
                );
            }
            out.push_str("    ]");
            (out, addrs)
        }
        other => fail(file, format!("unknown panel_registers `{other}`")),
    }
}

fn charge_tables(file: &str, fw: &Firmware, out: &mut String) -> Option<String> {
    if fw.charge_tables.is_empty() {
        return None;
    }
    let primaries: Vec<&ChargeTable> = fw.charge_tables.iter().filter(|t| t.primary).collect();
    if primaries.len() != 1 {
        fail(
            file,
            format!(
                "charge_tables needs exactly one primary table, found {}",
                primaries.len()
            ),
        );
    }
    for t in &fw.charge_tables {
        let const_name = format!("{}_TABLE", t.name.to_uppercase());
        let _ = writeln!(
            out,
            "    pub const {const_name}: ChargeTable = ChargeTable {{"
        );
        let _ = writeln!(out, "        chemistry: {},", rust_str(&t.chemistry));
        let _ = writeln!(
            out,
            "        temp_comp_mv_per_c_per_cell: {},",
            rust_f32(t.temp_comp_mv_per_c_per_cell as f64)
        );
        out.push_str("        sets: &[\n");
        for s in &t.sets {
            let eq = match s.equalize_v {
                Some((lo, hi)) => {
                    format!("Some(({}, {}))", rust_f32(lo as f64), rust_f32(hi as f64))
                }
                None => "None".into(),
            };
            let _ = writeln!(
                out,
                "            ChargeSetpoint {{ bank_v: {}, bulk_v: {}, absorb_v: {}, float_v: {}, equalize_v: {eq} }},",
                rust_f32(s.bank_v as f64),
                rust_f32(s.bulk_v as f64),
                rust_f32(s.absorb_v as f64),
                rust_f32(s.float_v as f64),
            );
        }
        out.push_str("        ],\n    };\n");
    }
    Some(format!("{}_TABLE", primaries[0].name.to_uppercase()))
}

fn check_headline(file: &str, addrs: &BTreeSet<u16>, what: &str, addr: Option<u16>) {
    if let Some(a) = addr {
        if !addrs.is_empty() && !addrs.contains(&a) {
            fail(
                file,
                format!("{what} address {a} is not in the generated register table"),
            );
        }
    }
}

fn generate_module(loaded: &Loaded, out: &mut String) {
    let p = &loaded.profile;
    let file = &loaded.file;
    let fw = p.firmware.as_ref().unwrap();
    let brand = fw.brand_key.as_deref().unwrap_or(&p.id);
    let is_inverter = p.kind == "inverter";
    let support_str = fw
        .panel_support
        .as_deref()
        .or(fw.support.as_deref())
        .unwrap_or("stub");
    let name = fw
        .panel_name
        .clone()
        .unwrap_or_else(|| format!("{} {}", p.vendor, p.model));
    let note = fw
        .panel_support_note
        .clone()
        .or_else(|| fw.support_note.clone())
        .unwrap_or_else(|| format!("generated from {file}; unverified by live scan"));

    let _ = writeln!(out, "    pub mod {brand} {{");
    out.push_str("        use super::super::*;\n");
    let _ = writeln!(out, "        pub const NAME: &str = {};", rust_str(&name));
    if is_inverter {
        let _ = writeln!(
            out,
            "        pub const SUPPORT: InverterSupport = {};",
            inverter_support(file, support_str)
        );
    } else {
        let _ = writeln!(
            out,
            "        pub const SUPPORT: Support = {};",
            battery_support(file, support_str)
        );
    }
    let _ = writeln!(
        out,
        "        pub const SUPPORT_NOTE: &str = {};",
        rust_str(&note)
    );

    let (regs_src, addrs) = registers(file, fw, &p.metrics);
    // Indent the multi-line table literal into the module.
    let regs_src = regs_src.replace('\n', "\n    ");
    let _ = writeln!(
        out,
        "        pub const REGISTERS: &[Register] = {regs_src};"
    );

    let primary_table = charge_tables(file, fw, out);
    // Charge-table consts were emitted at module indent already.

    if let Some(inv) = &fw.inverter_addrs {
        for (what, a) in [
            ("solar_power", inv.solar_power),
            ("solar_today", inv.solar_today),
            ("load_power", inv.load_power),
            ("load_today", inv.load_today),
            ("ac_voltage", inv.ac_voltage),
            ("ac_freq", inv.ac_freq),
            ("inverter_temp", inv.inverter_temp),
            ("grid_power", inv.grid_power),
            ("gen_power", inv.gen_power),
        ] {
            check_headline(file, &addrs, what, a);
        }
        for s in &inv.pv_strings {
            check_headline(file, &addrs, "pv_string volts", Some(s.volts));
            check_headline(file, &addrs, "pv_string amps", Some(s.amps));
            check_headline(file, &addrs, "pv_string power", Some(s.power));
        }
        let _ = writeln!(
            out,
            "        pub const INVERTER_ADDRS: InverterAddrs = InverterAddrs {{"
        );
        let _ = writeln!(
            out,
            "            solar_power: {},",
            opt_u16(inv.solar_power)
        );
        let _ = writeln!(
            out,
            "            solar_today: {},",
            opt_u16(inv.solar_today)
        );
        let _ = writeln!(out, "            load_power: {},", opt_u16(inv.load_power));
        let _ = writeln!(out, "            load_today: {},", opt_u16(inv.load_today));
        let _ = writeln!(out, "            ac_voltage: {},", opt_u16(inv.ac_voltage));
        let _ = writeln!(out, "            ac_freq: {},", opt_u16(inv.ac_freq));
        let _ = writeln!(
            out,
            "            inverter_temp: {},",
            opt_u16(inv.inverter_temp)
        );
        let _ = writeln!(out, "            grid_power: {},", opt_u16(inv.grid_power));
        let _ = writeln!(out, "            gen_power: {},", opt_u16(inv.gen_power));
        if inv.pv_strings.is_empty() {
            out.push_str("            pv_strings: &[],\n");
        } else {
            out.push_str("            pv_strings: &[\n");
            for s in &inv.pv_strings {
                let _ = writeln!(
                    out,
                    "                PvStringAddrs {{ volts: {}, amps: {}, power: {} }},",
                    s.volts, s.amps, s.power
                );
            }
            out.push_str("            ],\n");
        }
        out.push_str("        };\n");
    }

    let headline = fw.headline.as_ref();
    let h = |get: fn(&Headline) -> Option<u16>| headline.and_then(get);
    for (what, a) in [
        ("soc", h(|x| x.soc)),
        ("voltage", h(|x| x.voltage)),
        ("current", h(|x| x.current)),
        ("power", h(|x| x.power)),
        ("pack_count", h(|x| x.pack_count)),
        ("temp", h(|x| x.temp)),
        ("cycles", h(|x| x.cycles)),
    ] {
        check_headline(file, &addrs, what, a);
    }

    // One PROFILE per charge table (Rolls flooded/AGM/gel siblings),
    // plus PROFILE for the primary (or the only) profile.
    let profile_src = |charge: &str| -> String {
        format!(
            "Profile {{\n            brand: {},\n            name: NAME,\n            support: {},\n            registers: REGISTERS,\n            poll_fc: {},\n            pack_access: {},\n            rtu: {},\n            charge: {charge},\n            soc_addr: {},\n            voltage_addr: {},\n            current_addr: {},\n            power_addr: {},\n            pack_count_addr: {},\n            temp_addr: {},\n            cycles_addr: {},\n            inverter: {},\n        }}",
            rust_str(brand),
            battery_support(file, support_str),
            poll_fc(file, fw, &p.metrics),
            pack_access(file, fw),
            rtu(file, fw),
            opt_u16(h(|x| x.soc)),
            opt_u16(h(|x| x.voltage)),
            opt_u16(h(|x| x.current)),
            opt_u16(h(|x| x.power)),
            opt_u16(h(|x| x.pack_count)),
            opt_u16(h(|x| x.temp)),
            opt_u16(h(|x| x.cycles)),
            if fw.inverter_addrs.is_some() {
                "Some(&INVERTER_ADDRS)"
            } else {
                "None"
            },
        )
    };
    if fw.charge_tables.len() > 1 {
        for t in &fw.charge_tables {
            let const_name = format!("PROFILE_{}", t.name.to_uppercase());
            let table = format!("{}_TABLE", t.name.to_uppercase());
            let _ = writeln!(
                out,
                "        pub const {const_name}: Profile = {};",
                profile_src(&format!("Some(&{table})"))
            );
        }
    }
    let charge = match &primary_table {
        Some(t) => format!("Some(&{t})"),
        None => "None".into(),
    };
    let _ = writeln!(
        out,
        "        pub const PROFILE: Profile = {};",
        profile_src(&charge)
    );
    out.push_str("    }\n");
}

fn load_profiles(profiles_dir: &Path) -> Vec<Loaded> {
    let mut loaded = Vec::new();
    for sub in ["batteries", "inverters", "meters"] {
        let dir = profiles_dir.join(sub);
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("profiles codegen: cannot read {}: {e}", dir.display()))
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
            .collect();
        paths.sort();
        for path in paths {
            println!("cargo:rerun-if-changed={}", path.display());
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                panic!("profiles codegen: cannot read {}: {e}", path.display())
            });
            let profile: YamlProfile = serde_yaml_ng::from_str(&text).unwrap_or_else(|e| {
                panic!("profiles codegen: {} does not parse: {e}", path.display())
            });
            loaded.push(Loaded {
                file: format!(
                    "edge/profiles/{sub}/{}",
                    path.file_name().unwrap().to_string_lossy()
                ),
                profile,
            });
        }
    }
    loaded
}

/// Heliograph-style validation over every loaded profile, adopted or
/// not. The panel generator below is stricter still for the adopted
/// set; this is the floor no profile may fall below.
fn validate_all(loaded: &[Loaded]) {
    const KINDS: [&str; 3] = ["inverter", "battery_bms", "smart_meter"];
    const GRADES: [&str; 6] = [
        "documented",
        "unverified_map",
        "via_inverter",
        "charge_table",
        "stub",
        "verified",
    ];
    let mut ids: BTreeMap<&str, &str> = BTreeMap::new();
    for l in loaded {
        let p = &l.profile;
        if p.id.trim().is_empty() || p.vendor.trim().is_empty() || p.model.trim().is_empty() {
            fail(&l.file, "id/vendor/model must be non-empty".into());
        }
        if let Some(prev) = ids.insert(p.id.as_str(), l.file.as_str()) {
            fail(
                &l.file,
                format!("duplicate profile id `{}` (also in {prev})", p.id),
            );
        }
        if !KINDS.contains(&p.kind.as_str()) {
            fail(&l.file, format!("unknown kind `{}`", p.kind));
        }
        // Support grade: present and from the known set. A map with no
        // grade reads as trusted by default, which is how unverified
        // addresses end up written to hardware.
        let grade = p
            .firmware
            .as_ref()
            .and_then(|fw| fw.support.as_deref())
            .unwrap_or_else(|| {
                fail(&l.file, "missing firmware.support grade".into());
            });
        if !GRADES.contains(&grade) {
            fail(&l.file, format!("unknown support grade `{grade}`"));
        }
        // Source citation: present and non-empty. "Provenance not
        // vendor-cited, unverified by live scan" is an honest citation
        // status; silence is not.
        match p.source_reference.as_deref() {
            Some(src) if !src.trim().is_empty() => {}
            _ => fail(
                &l.file,
                "missing source_reference — cite the document the map came                  from, or state plainly that provenance is not vendor-cited"
                    .into(),
            ),
        }
        // Metrics: unique fields, unique (space, address), sane scale.
        let mut fields: BTreeSet<&str> = BTreeSet::new();
        let mut addrs: BTreeSet<(&str, u16)> = BTreeSet::new();
        for m in &p.metrics {
            if !fields.insert(m.field.as_str()) {
                fail(&l.file, format!("duplicate metric field `{}`", m.field));
            }
            if !matches!(m.space.as_str(), "holding" | "input") {
                fail(
                    &l.file,
                    format!("metric `{}` has unknown space `{}`", m.field, m.space),
                );
            }
            if !addrs.insert((m.space.as_str(), m.address)) {
                fail(
                    &l.file,
                    format!("duplicate metric address {}:{}", m.space, m.address),
                );
            }
            if !m.scale.is_finite() || m.scale <= 0.0 || !(1e-6..=1e4).contains(&m.scale) {
                fail(
                    &l.file,
                    format!("metric `{}` has insane scale {}", m.field, m.scale),
                );
            }
            if !m.offset.is_finite() {
                fail(
                    &l.file,
                    format!("metric `{}` has non-finite offset", m.field),
                );
            }
        }
        // Read blocks: unique names, Modbus-legal size, no overlap
        // within a register space (overlap = double-polling at best,
        // contradictory decode at worst).
        let mut names: BTreeSet<&str> = BTreeSet::new();
        for b in &p.read_blocks {
            if !names.insert(b.name.as_str()) {
                fail(&l.file, format!("duplicate read_block name `{}`", b.name));
            }
            if !matches!(b.space.as_str(), "holding" | "input") {
                fail(
                    &l.file,
                    format!("read_block `{}` has unknown space `{}`", b.name, b.space),
                );
            }
            if b.count == 0 || b.count > 125 {
                fail(
                    &l.file,
                    format!(
                        "read_block `{}` count {} outside 1..=125 (Modbus max)",
                        b.name, b.count
                    ),
                );
            }
            if b.start + b.count > 65536 {
                fail(
                    &l.file,
                    format!("read_block `{}` runs past register 65535", b.name),
                );
            }
        }
        for (i, a) in p.read_blocks.iter().enumerate() {
            for b in &p.read_blocks[i + 1..] {
                if a.space == b.space && a.start < b.start + b.count && b.start < a.start + a.count
                {
                    fail(
                        &l.file,
                        format!(
                            "read_blocks `{}` and `{}` overlap in {} space",
                            a.name, b.name, a.space
                        ),
                    );
                }
            }
        }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    // firmware/esp32/profiles -> repo root is three levels up.
    let profiles_dir = manifest.join("../../../edge/profiles");
    let loaded = load_profiles(&profiles_dir);
    validate_all(&loaded);

    // Generated set: brand-key profiles (panel-adopted) + sunspec_common.
    let mut batteries: Vec<&Loaded> = Vec::new();
    let mut inverters: Vec<&Loaded> = Vec::new();
    let mut seen_keys: BTreeSet<(String, String)> = BTreeSet::new();
    for l in &loaded {
        let Some(fw) = &l.profile.firmware else {
            continue;
        };
        let adopted = fw.brand_key.is_some() || l.profile.id == "sunspec_common";
        if !adopted {
            continue;
        }
        let brand = fw.brand_key.clone().unwrap_or_else(|| l.profile.id.clone());
        if !seen_keys.insert((l.profile.kind.clone(), brand.clone())) {
            fail(
                &l.file,
                format!("duplicate brand_key `{brand}` for kind {}", l.profile.kind),
            );
        }
        match l.profile.kind.as_str() {
            "battery_bms" => batteries.push(l),
            "inverter" => inverters.push(l),
            other => fail(
                &l.file,
                format!("kind `{other}` cannot carry a panel brand_key"),
            ),
        }
    }
    batteries.sort_by_key(|l| l.profile.firmware.as_ref().unwrap().brand_key.clone());
    inverters.sort_by_key(|l| {
        l.profile
            .firmware
            .as_ref()
            .unwrap()
            .brand_key
            .clone()
            .unwrap_or_else(|| l.profile.id.clone())
    });

    let mut out =
        String::from("// @generated from edge/profiles/*.yaml by build.rs — do not edit.\n\n");

    // Batteries + registry (panel_battery_order).
    out.push_str("pub mod batteries {\n");
    for l in &batteries {
        generate_module(l, &mut out);
    }
    let mut registry: Vec<(u16, &Loaded)> = batteries
        .iter()
        .filter_map(|l| {
            l.profile
                .firmware
                .as_ref()
                .unwrap()
                .panel_battery_order
                .map(|o| (o, *l))
        })
        .collect();
    registry.sort_by_key(|(o, _)| *o);
    for w in registry.windows(2) {
        if w[0].0 == w[1].0 {
            fail(
                &w[1].1.file,
                format!("duplicate panel_battery_order {}", w[0].0),
            );
        }
    }
    out.push_str("    /// Registry keys, one per panel battery brand, in registry order.\n");
    out.push_str("    pub const BRANDS: &[&str] = &[\n");
    for (_, l) in &registry {
        let brand = l
            .profile
            .firmware
            .as_ref()
            .unwrap()
            .brand_key
            .as_ref()
            .unwrap();
        let _ = writeln!(out, "        {},", rust_str(brand));
    }
    out.push_str("    ];\n");
    out.push_str("    /// Every panel battery profile, in registry order.\n");
    out.push_str("    pub const PROFILES: &[&super::Profile] = &[\n");
    for (_, l) in &registry {
        let brand = l
            .profile
            .firmware
            .as_ref()
            .unwrap()
            .brand_key
            .as_ref()
            .unwrap();
        let _ = writeln!(out, "        &{brand}::PROFILE,");
    }
    out.push_str("    ];\n");
    out.push_str(
        "    /// Look a battery brand profile up by registry key. `None` for an\n    /// unknown brand (including the closed ones — Tesla and FranklinWH\n    /// have no profile by design).\n    pub fn profile(brand: &str) -> Option<&'static super::Profile> {\n        PROFILES.iter().find(|p| p.brand == brand).copied()\n    }\n",
    );
    out.push_str("}\n\n");

    // Inverters + registry (panel_inverter_order) + lookup. The
    // registry is the brand picker's list: every brand_key inverter
    // that declares an order, designed-for first. Lookup resolves
    // the registry first, then falls back to the battery registry
    // (Sigenergy/SolarEdge plant registers live there). A stub or
    // no-RTU inverter resolves to its own honest profile — never to
    // a same-keyed battery table.
    out.push_str("pub mod inverters {\n");
    for l in &inverters {
        generate_module(l, &mut out);
    }
    let mut inv_registry: Vec<(u16, &Loaded)> = inverters
        .iter()
        .filter_map(|l| {
            l.profile
                .firmware
                .as_ref()
                .unwrap()
                .panel_inverter_order
                .map(|o| (o, *l))
        })
        .collect();
    inv_registry.sort_by_key(|(o, _)| *o);
    for w in inv_registry.windows(2) {
        if w[0].0 == w[1].0 {
            fail(
                &w[1].1.file,
                format!("duplicate panel_inverter_order {}", w[0].0),
            );
        }
    }
    out.push_str("    /// Registry keys, one per panel inverter brand, in registry order.\n");
    out.push_str("    pub const BRANDS: &[&str] = &[\n");
    for (_, l) in &inv_registry {
        let brand = l
            .profile
            .firmware
            .as_ref()
            .unwrap()
            .brand_key
            .as_ref()
            .unwrap_or_else(|| fail(&l.file, "panel_inverter_order needs a brand_key".into()));
        let _ = writeln!(out, "        {},", rust_str(brand));
    }
    out.push_str("    ];\n");
    out.push_str("    /// Every panel inverter profile, in registry order.\n");
    out.push_str("    pub const PROFILES: &[&super::Profile] = &[\n");
    for (_, l) in &inv_registry {
        let brand = l
            .profile
            .firmware
            .as_ref()
            .unwrap()
            .brand_key
            .as_ref()
            .unwrap();
        let _ = writeln!(out, "        &{brand}::PROFILE,");
    }
    out.push_str("    ];\n");
    out.push_str(
        "    /// Look an inverter brand up by registry key: the inverter\n    /// registry first, then the battery registry (Sigenergy/SolarEdge\n    /// plant registers live there).\n    pub fn profile(brand: &str) -> Option<&'static super::Profile> {\n        PROFILES\n            .iter()\n            .find(|p| p.brand == brand)\n            .copied()\n            .or_else(|| super::batteries::profile(brand))\n    }\n",
    );
    out.push_str("}\n");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out_dir.join("generated.rs"), out).unwrap();
}
