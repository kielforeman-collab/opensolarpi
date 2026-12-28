use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Declarative YAML device profile — lets community contributors add new
/// Modbus inverters or BMS models without writing Rust code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub id: String,
    pub vendor: String,
    pub model: String,
    pub kind: DeviceKind,
    #[serde(default)]
    pub phase_config: PhaseConfig,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub wiring_notes: String,
    /// Must be explicitly `true` only when register addresses have been bench-verified against
    /// target inverter firmware. Unverified community maps are blocked from writes unless the
    /// operator explicitly enables `control.allow_unverified_register_writes`.
    #[serde(default)]
    pub register_map_verified: bool,
    /// Optional vendor manual / firmware reference or community map citation.
    #[serde(default)]
    pub source_reference: String,
    pub transport_defaults: TransportDefaults,
    pub read_blocks: Vec<RegisterBlock>,
    /// Holding register ranges covering writable `settings` (not polled in the 2s telemetry loop).
    #[serde(default)]
    pub settings_blocks: Vec<RegisterBlock>,
    pub metrics: Vec<MetricBinding>,
    #[serde(default)]
    pub settings: Vec<SettingBinding>,
    /// Firmware-side metadata for the shared-profile system: the ESP32
    /// light monitor generates its Rust register tables from this same
    /// YAML (see `firmware/esp32/profiles/`). Absent means
    /// "derive": support from `source_reference` / metric presence,
    /// poll function code from the metric spaces, pack access and RTU
    /// from the transport defaults. The daemon ignores this block.
    #[serde(default)]
    pub firmware: Option<FirmwareMeta>,
    /// Cached `content_hash`, primed at load (registry validation).
    /// Not serialized, so it never feeds its own hash. Profiles are
    /// immutable after load; mutating one after priming would stale it.
    #[serde(skip)]
    pub cached_content_hash: std::sync::OnceLock<String>,
}

/// How far a profile's register map has actually been verified, in the
/// firmware's terms. Shared by the daemon schema (for validation) and
/// the firmware codegen (which turns it into the generated `Support`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareSupport {
    /// Vendor-published Modbus register map transcribed into the YAML.
    /// Unverified by live scan.
    Documented,
    /// Register map present in the YAML, but its provenance is not a
    /// cited vendor document and no live scan has verified it.
    UnverifiedMap,
    /// No battery-direct map: read through a paired inverter's
    /// closed-loop CAN/RS485 link.
    ViaInverter,
    /// No bus at all: the published charge-voltage table is the
    /// integration surface.
    ChargeTable,
    /// Named placeholder: no map, no table — interface or protocol
    /// status unverified.
    #[default]
    Stub,
    /// Register map confirmed by a live scan on real hardware.
    Verified,
}

/// How the ESP32 reaches the packs on the pack bus (battery profiles).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwarePackAccess {
    /// The Pack 1 BMS master aggregates all packs — poll the master.
    #[default]
    ViaMaster,
    /// Each pack is its own Modbus slave — sweep slaves `0..max_packs`.
    PerPackSlave,
    /// No pack-bus access: read via the inverter, or no bus at all.
    NotOnPackBus,
}

/// Modbus function code to poll with (firmware side).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwarePollFc {
    /// FC03, holding registers.
    #[default]
    Holding,
    /// FC04, input registers.
    Input,
}

/// Parity for a Modbus RTU bus (firmware side).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareParity {
    /// No parity (8N1 etc.).
    None,
    /// Even parity.
    Even,
    /// Odd parity.
    Odd,
    /// The vendor doc does not state the parity — not assumed.
    #[default]
    Unknown,
}

/// RS485 RTU settings for a bus, when the vendor publishes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareRtu {
    /// Baud rate.
    pub baud: u32,
    /// Parity.
    #[serde(default)]
    pub parity: FirmwareParity,
    /// Stop bits (1 or 2); `None` when the doc does not state it.
    #[serde(default)]
    pub stop_bits: Option<u8>,
}

/// One published charge-voltage setpoint set for a bank voltage
/// (firmware side — mirrors the firmware `ChargeSetpoint`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FirmwareChargeSetpoint {
    /// Bank voltage this setpoint is for (12.0, 24.0, 48.0, 51.2).
    pub bank_v: f32,
    /// Bulk voltage, V.
    pub bulk_v: f32,
    /// Absorption voltage, V.
    pub absorb_v: f32,
    /// Float voltage, V.
    pub float_v: f32,
    /// Equalization voltage range, V — `None` if the vendor publishes none.
    #[serde(default)]
    pub equalize_v: Option<(f32, f32)>,
}

/// A published charge-voltage table: one chemistry, one temperature
/// compensation, one setpoint set per bank voltage (firmware side).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirmwareChargeTable {
    /// Table name within the profile (`flooded`, `agm`, ...).
    pub name: String,
    /// This is the profile's primary table (exactly one per profile).
    #[serde(default)]
    pub primary: bool,
    /// Chemistry this table is for ("flooded lead-acid", ...).
    pub chemistry: String,
    /// Temperature compensation, mV/°C/cell.
    pub temp_comp_mv_per_c_per_cell: f32,
    /// Setpoint sets, one per bank voltage.
    pub sets: Vec<FirmwareChargeSetpoint>,
}

/// Which register table the ESP32 panel compiles for a profile.
/// The daemon always polls `metrics`; the panel sometimes must not
/// (a battery read through its paired inverter, an inverter whose
/// map the panel does not implement yet), and the SunSpec brands
/// share the common-model probe block instead of owning a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwarePanelRegisters {
    /// Generate the table from `metrics` (minus `panel_exclude_fields`).
    Metrics,
    /// Empty table on the panel, whatever `metrics` holds.
    None,
    /// The SunSpec Common Model block (`sunspec_common.yaml`).
    SunspecCommon,
}

/// Headline register addresses the panel gateway decodes into its
/// single read-only view. Absent/`None` = the map does not report
/// that value (the reading stays "—", never synthesized).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareHeadline {
    #[serde(default)]
    pub soc: Option<u16>,
    #[serde(default)]
    pub voltage: Option<u16>,
    #[serde(default)]
    pub current: Option<u16>,
    #[serde(default)]
    pub power: Option<u16>,
    #[serde(default)]
    pub pack_count: Option<u16>,
    #[serde(default)]
    pub temp: Option<u16>,
    #[serde(default)]
    pub cycles: Option<u16>,
}

/// (voltage, current, power) register addresses for one PV string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwarePvString {
    pub volts: u16,
    pub amps: u16,
    pub power: u16,
}

/// Inverter-domain headline addresses for the panel gateway
/// (solar / load / AC), for profiles that are an inverter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareInverterAddrs {
    #[serde(default)]
    pub solar_power: Option<u16>,
    #[serde(default)]
    pub solar_today: Option<u16>,
    #[serde(default)]
    pub load_power: Option<u16>,
    #[serde(default)]
    pub load_today: Option<u16>,
    #[serde(default)]
    pub ac_voltage: Option<u16>,
    #[serde(default)]
    pub ac_freq: Option<u16>,
    #[serde(default)]
    pub inverter_temp: Option<u16>,
    #[serde(default)]
    pub grid_power: Option<u16>,
    #[serde(default)]
    pub gen_power: Option<u16>,
    #[serde(default)]
    pub pv_strings: Vec<FirmwarePvString>,
}

/// Firmware-side metadata for one YAML profile. Everything here is
/// optional: the firmware codegen derives what is missing from the
/// rest of the YAML (see the profiles crate docs for the rules).
///
/// The `panel_*` fields are the panel's view where it honestly
/// differs from the daemon's: the daemon may poll a battery BMS
/// directly (`support: unverified_map`, metrics present) while the
/// panel reads that battery through its paired inverter
/// (`panel_support: via_inverter`, `panel_registers: none`). Both
/// statements live here, in the one canonical YAML; neither side
/// hand-maintains a second copy.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FirmwareMeta {
    /// Honest support level. Absent = derived (see codegen rules).
    #[serde(default)]
    pub support: Option<FirmwareSupport>,
    /// What is still missing, in the firmware's words. Absent = a
    /// generated note naming the YAML file and its verification state.
    #[serde(default)]
    pub support_note: Option<String>,
    /// Firmware brand-registry key this profile serves. At most one
    /// YAML per brand key within each kind (battery/inverter).
    #[serde(default)]
    pub brand_key: Option<String>,
    /// Display name on the panel. Absent = `"{vendor} {model}"`.
    #[serde(default)]
    pub panel_name: Option<String>,
    /// Panel support level where it differs from `support` (see the
    /// struct docs). Absent = `support`.
    #[serde(default)]
    pub panel_support: Option<FirmwareSupport>,
    /// Panel support note where it differs from `support_note`.
    #[serde(default)]
    pub panel_support_note: Option<String>,
    /// Which register table the panel compiles. Absent = `metrics`
    /// when metrics exist, else `none`.
    #[serde(default)]
    pub panel_registers: Option<FirmwarePanelRegisters>,
    /// Metric fields the panel table excludes (e.g. a device-info
    /// block the daemon reads once during detection; the panel's
    /// table is the realtime block only). Each name must match a
    /// metric field — the codegen fails the build otherwise.
    #[serde(default)]
    pub panel_exclude_fields: Vec<String>,
    /// Panel pack-bus access where it differs from `pack_access`.
    #[serde(default)]
    pub panel_pack_access: Option<FirmwarePackAccess>,
    /// Position in the panel's battery registry. Presence puts the
    /// brand in the registry; orders must be unique.
    #[serde(default)]
    pub panel_battery_order: Option<u16>,
    /// The panel's inverter lookup (`inverters::profile`) resolves
    /// this profile by brand key. Only the designed-for inverters
    /// set this; other inverter brands resolve through the battery
    /// registry fallback or not at all.
    #[serde(default)]
    pub panel_profile_lookup: bool,
    /// Position in the panel's inverter registry (the brand-picker
    /// order). Presence puts the brand in the registry; orders must
    /// be unique. Mirrors `panel_battery_order`.
    #[serde(default)]
    pub panel_inverter_order: Option<u16>,
    /// No RTU bus on the panel (Modbus TCP gateway brands, charge
    /// tables): the generated profile carries `rtu: None` even
    /// though `transport_defaults` names a baud rate.
    #[serde(default)]
    pub no_rtu: bool,
    /// Headline addresses the panel gateway decodes.
    #[serde(default)]
    pub headline: Option<FirmwareHeadline>,
    /// Inverter-domain headline addresses (inverter profiles).
    #[serde(default)]
    pub inverter_addrs: Option<FirmwareInverterAddrs>,
    /// Modbus function code to poll with. Absent = derived from the
    /// metric spaces (all holding → FC03, all input → FC04).
    #[serde(default)]
    pub poll_fc: Option<FirmwarePollFc>,
    /// How the packs are reached on the pack bus (battery profiles).
    /// Absent = `via_master` for battery BMS, `not_on_pack_bus` else.
    #[serde(default)]
    pub pack_access: Option<FirmwarePackAccess>,
    /// How many pack slaves to sweep (`per_pack_slave` only).
    #[serde(default)]
    pub pack_max_slaves: Option<u8>,
    /// RTU settings when the vendor publishes them. Absent (or
    /// `no_rtu`) = the generated panel profile carries `rtu: None`;
    /// the codegen never invents bus settings from
    /// `transport_defaults`.
    #[serde(default)]
    pub rtu: Option<FirmwareRtu>,
    /// Nominal DC bus voltage, V (e.g. 51.2 for a 16S LFP pack).
    #[serde(default)]
    pub nominal_v: Option<f32>,
    /// Capacity, kWh.
    #[serde(default)]
    pub capacity_kwh: Option<f32>,
    /// Capacity, Ah.
    #[serde(default)]
    pub capacity_ah: Option<u16>,
    /// Continuous AC rating, kW (inverters).
    #[serde(default)]
    pub rating_kw: Option<f32>,
    /// Published charge-voltage tables (battery profiles only).
    #[serde(default)]
    pub charge_tables: Vec<FirmwareChargeTable>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Inverter,
    BatteryBms,
    SmartMeter,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseConfig {
    #[default]
    SplitPhase120_240,
    SinglePhase230,
    ThreePhase,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransportDefaults {
    #[serde(default = "default_baud")]
    pub baud_rate: u32,
    #[serde(default = "default_unit_id")]
    pub unit_id: u8,
    #[serde(default = "default_quiet_ms")]
    pub inter_frame_delay_ms: u64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
}

fn default_baud() -> u32 {
    9600
}
fn default_unit_id() -> u8 {
    1
}
fn default_quiet_ms() -> u64 {
    60
}
fn default_timeout_ms() -> u64 {
    1500
}
fn default_poll_ms() -> u64 {
    2000
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegisterSpace {
    Input,   // Modbus FC 0x04
    Holding, // Modbus FC 0x03
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterBlock {
    pub name: String,
    pub space: RegisterSpace,
    pub start: u16,
    pub count: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    #[default]
    U16,
    I16,
    U32Be,
    I32Be,
    U32Le,
    I32Le,
    /// Packed ASCII string, `count` registers, two chars each.
    Str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricBinding {
    /// Canonical field name (e.g. `pv_power_1`, `grid_voltage_l1`, `cell_voltage_1`).
    pub field: String,
    pub space: RegisterSpace,
    pub address: u16,
    #[serde(default)]
    pub data_type: DataType,
    #[serde(default = "default_scale")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub invert_sign: bool,
    /// Optional enum lookup for status/mode registers.
    #[serde(default)]
    pub enum_map: BTreeMap<u16, String>,
    /// Display unit for the decoded value ("V", "A", "W", "%", "°C",
    /// "kWh", "" for unitless). The daemon does not need it — it maps
    /// fields to typed metrics — but the firmware's generated register
    /// tables carry it, and the gateway's power decode keys off it
    /// ("kW" vs "W"). Absent = derived from the field name by the
    /// firmware codegen; always explicit in the canonical YAML.
    #[serde(default)]
    pub unit: Option<String>,
    /// Human-readable register name for the firmware's generated
    /// tables (e.g. "Charging cycles count"). Absent = the field name.
    /// The daemon ignores it.
    #[serde(default)]
    pub label: Option<String>,
    /// Shorter register name for the panel's generated table, where
    /// `label` carries a caveat too long for the panel table. Absent
    /// = `label`. The daemon ignores it.
    #[serde(default)]
    pub panel_label: Option<String>,
    /// Registers to read, for `str` (and 32-bit) values. Absent = 1
    /// for 16-bit kinds, 2 for 32-bit kinds. The daemon reads whole
    /// blocks and ignores it.
    #[serde(default)]
    pub count: Option<u8>,
}

fn default_scale() -> f64 {
    1.0
}

/// Phase 2 writable setting definition with EEPROM wear guard metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingBinding {
    pub key: String,
    pub label: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub address: u16,
    #[serde(default)]
    pub data_type: DataType,
    #[serde(default = "default_scale")]
    pub scale: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    #[serde(default)]
    pub enum_values: BTreeMap<u16, String>,
    #[serde(default = "default_cooldown")]
    pub eeprom_cooldown_s: u64,
    #[serde(default = "default_verify_ms")]
    pub verify_delay_ms: u64,
    #[serde(default = "default_daily_write_limit")]
    pub daily_write_limit: u32,
}

fn default_category() -> String {
    "general".into()
}
fn default_cooldown() -> u64 {
    30
}
fn default_verify_ms() -> u64 {
    400
}
fn default_daily_write_limit() -> u32 {
    24
}

impl DeviceProfile {
    /// Stable content hash, computed once and cached (primed at load
    /// by the profile registry). Enum maps are `BTreeMap`s, so the
    /// serialized form — and therefore the hash — is identical across
    /// processes and restarts for the same profile content.
    ///
    /// Migration note (Phase 0.2): hashes stored by older builds were
    /// computed over `HashMap` iteration order and were not stable
    /// across restarts, so a stored verification hash will mismatch
    /// once after upgrading. That fails safe (the unverified-map
    /// write gate stays on) and a fresh live scan re-records it.
    pub fn content_hash(&self) -> &str {
        self.cached_content_hash.get_or_init(|| {
            use sha2::{Digest, Sha256};
            let raw = serde_json::to_vec(self).unwrap_or_default();
            Sha256::digest(&raw)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile_yaml(enum_order: &str) -> String {
        format!(
            r#"
id: hash_test
vendor: V
model: M
kind: inverter
transport_defaults: {{}}
read_blocks:
  - name: main
    space: holding
    start: 0
    count: 10
metrics:
  - field: mode
    space: holding
    address: 0
    enum_map:
{enum_order}
settings:
  - key: work_mode
    label: Work Mode
    address: 1
    min: 0.0
    max: 3.0
    enum_values:
{enum_order}
"#
        )
    }

    #[test]
    fn content_hash_stable_across_parses_and_enum_order() {
        // Two independent parses (as across restarts/processes), with
        // enum entries written in opposite YAML order, must hash the
        // same: BTreeMap serialization is order-deterministic where
        // HashMap iteration was randomized per process.
        let a: DeviceProfile = serde_yaml_ng::from_str(&profile_yaml(
            "      0: Off
      1: On
      2: Auto
",
        ))
        .unwrap();
        let b: DeviceProfile = serde_yaml_ng::from_str(&profile_yaml(
            "      2: Auto
      0: Off
      1: On
",
        ))
        .unwrap();
        assert_eq!(a.content_hash(), b.content_hash());
        // Cached: repeated calls return the same value.
        assert_eq!(a.content_hash(), a.content_hash());
        assert_eq!(a.content_hash().len(), 64);
        // Golden pin: catches any future serialization change that
        // would silently invalidate stored verification hashes.
        assert_eq!(
            a.content_hash(),
            "f02e95f1abbd8f7c5622c01d7f2ee8284c2a3b8d15eefcb0a655060b0fb155eb"
        );
    }
}
